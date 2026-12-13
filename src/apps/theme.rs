use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap},
    ops::Deref,
    path::Path,
    str::FromStr,
    sync::{Arc, LazyLock, OnceLock},
};
use syntect::{
    easy::HighlightLines,
    highlighting::{self as syn, ThemeSet},
    parsing::{ScopeStack, SyntaxReference, SyntaxSet},
    util::LinesWithEndings,
};

use crate::apps::config::{UserConfig, DEFAULT_SYNTAX, DEFAULT_THEME};

include!(concat!(env!("OUT_DIR"), "/themes.rs"));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HexColor(u8, u8, u8);

impl HexColor {
    fn from_color(color: Color) -> Option<Self> {
        match color {
            Color::Rgb(r, g, b) => Some(Self(r, g, b)),
            _ => None,
        }
    }

    fn to_color(self) -> Color {
        Color::Rgb(self.0, self.1, self.2)
    }

    fn to_syn(self) -> syn::Color {
        syn::Color {
            r: self.0,
            g: self.1,
            b: self.2,
            a: 255,
        }
    }
}

impl FromStr for HexColor {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let trimmed = s.trim();
        let hex = trimmed
            .strip_prefix('#')
            .or_else(|| trimmed.strip_prefix("0x"))
            .or_else(|| trimmed.strip_prefix("0X"))
            .unwrap_or(trimmed);
        let byte = |i: usize| {
            u8::from_str_radix(&hex[i..i + 2], 16)
                .map_err(|e| format!("invalid hex color '{s}': {e}"))
        };
        let nibble = |i: usize| {
            u8::from_str_radix(&hex[i..i + 1], 16)
                .map(|v| v * 17)
                .map_err(|e| format!("invalid hex color '{s}': {e}"))
        };
        match hex.len() {
            3 if hex.is_char_boundary(1) && hex.is_char_boundary(2) => {
                Ok(Self(nibble(0)?, nibble(1)?, nibble(2)?))
            }
            6 | 8 if hex.is_ascii() => Ok(Self(byte(0)?, byte(2)?, byte(4)?)),
            _ => Err(format!(
                "expected #RGB, #RRGGBB, #RRGGBBAA, or 0xRRGGBB, got '{s}'"
            )),
        }
    }
}

impl<'de> Deserialize<'de> for HexColor {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// Theme specification following Alacritty's `[colors.*]` TOML format, with optional `[ui]` overrides.
#[derive(Debug, Deserialize)]
struct ThemeSpec {
    colors: ThemeColors,
    #[serde(default)]
    ui: UiColors,
}

#[derive(Debug, Deserialize)]
struct ThemeColors {
    primary: PrimaryColors,
    normal: NormalColors,
    #[serde(default)]
    bright: BrightColors,
}

#[derive(Debug, Deserialize)]
struct PrimaryColors {
    background: HexColor,
    foreground: HexColor,
}

#[derive(Debug, Deserialize)]
struct NormalColors {
    black: HexColor,
    red: HexColor,
    green: HexColor,
    yellow: HexColor,
    blue: HexColor,
    magenta: HexColor,
    cyan: HexColor,
}

#[derive(Debug, Default, Deserialize)]
struct BrightColors {
    black: Option<HexColor>,
    red: Option<HexColor>,
    green: Option<HexColor>,
    yellow: Option<HexColor>,
    blue: Option<HexColor>,
    magenta: Option<HexColor>,
    cyan: Option<HexColor>,
}

#[derive(Debug, Default, Deserialize)]
struct UiColors {
    accent: Option<HexColor>,
    active: Option<HexColor>,
    muted: Option<HexColor>,
    success: Option<HexColor>,
    warning: Option<HexColor>,
    error: Option<HexColor>,
    code_background: Option<HexColor>,
    output_background: Option<HexColor>,
    info_background: Option<HexColor>,
    info_foreground: Option<HexColor>,
}

impl ThemeSpec {
    fn accent(&self) -> HexColor {
        self.ui.accent.unwrap_or(self.colors.normal.blue)
    }

    fn active(&self) -> HexColor {
        self.ui.active.unwrap_or(self.colors.normal.magenta)
    }

    fn muted(&self) -> HexColor {
        self.ui
            .muted
            .or(self.colors.bright.black)
            .unwrap_or(self.colors.normal.black)
    }

    fn success(&self) -> HexColor {
        self.ui
            .success
            .or(self.colors.bright.green)
            .unwrap_or(self.colors.normal.green)
    }

    fn warning(&self) -> HexColor {
        self.ui
            .warning
            .or(self.colors.bright.yellow)
            .unwrap_or(self.colors.normal.yellow)
    }

    fn error(&self) -> HexColor {
        self.ui
            .error
            .or(self.colors.bright.red)
            .unwrap_or(self.colors.normal.red)
    }
}

#[derive(Debug, Default)]
struct LoadedTheme {
    syntax: syn::Theme,
    palette: ThemePalette,
    background: Color,
    foreground: Color,
}

impl LoadedTheme {
    fn from_spec(name: &str, spec: &ThemeSpec) -> Self {
        // Use syntect's bundled highlighter directly when the theme name matches one.
        let syntax = BUILTIN_SYNTAX
            .get(name)
            .cloned()
            .unwrap_or_else(|| derive_syntect_theme(name, spec));
        let palette = ThemePalette::from_spec(spec, &syntax);
        Self {
            syntax,
            palette,
            background: spec.colors.primary.background.to_color(),
            foreground: spec.colors.primary.foreground.to_color(),
        }
    }
}

static BUILTIN_SYNTAX: LazyLock<BTreeMap<String, syn::Theme>> =
    LazyLock::new(|| ThemeSet::load_defaults().themes);

fn bundled(name: &str) -> Option<Arc<LoadedTheme>> {
    type Entry = (&'static str, OnceLock<Option<Arc<LoadedTheme>>>);

    static BUNDLED: LazyLock<HashMap<&'static str, Entry>> = LazyLock::new(|| {
        bundled_theme_entries()
            .iter()
            .map(|&(name, source)| (name, (source, OnceLock::new())))
            .collect()
    });

    let (source, loaded) = BUNDLED.get(name)?;
    loaded
        .get_or_init(|| match toml::from_str::<ThemeSpec>(source) {
            Ok(spec) => Some(Arc::new(LoadedTheme::from_spec(name, &spec))),
            Err(err) => {
                tracing::warn!("Failed to parse bundled theme '{name}': {err}");
                None
            }
        })
        .clone()
}

fn load_user_theme(name: &str, dir: &Path) -> Option<Arc<LoadedTheme>> {
    let path = dir.join(format!("{name}.toml"));
    let source = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            tracing::warn!("Failed to read user theme {:?}: {e}", path);
            return None;
        }
    };
    match toml::from_str::<ThemeSpec>(&source) {
        Ok(spec) => Some(Arc::new(LoadedTheme::from_spec(name, &spec))),
        Err(e) => {
            tracing::warn!("Failed to parse user theme {:?}: {e}", path);
            None
        }
    }
}

fn user_theme_names(dir: &Path) -> impl Iterator<Item = String> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "toml") {
                path.file_stem().and_then(|s| s.to_str()).map(str::to_owned)
            } else {
                None
            }
        })
}

pub fn available_themes() -> Vec<String> {
    available_themes_with_dir(UserConfig::themes_dir().as_deref())
}

fn available_themes_with_dir(user_dir: Option<&Path>) -> Vec<String> {
    let mut names: Vec<_> = bundled_theme_entries()
        .iter()
        .map(|(name, _)| (*name).to_owned())
        .chain(user_dir.into_iter().flat_map(user_theme_names))
        .collect();
    names.sort();
    names.dedup();
    names
}

fn load_theme(name: &str) -> Arc<LoadedTheme> {
    load_theme_with_dir(name, UserConfig::themes_dir().as_deref())
}

fn load_theme_with_dir(name: &str, user_dir: Option<&Path>) -> Arc<LoadedTheme> {
    static EMPTY: LazyLock<Arc<LoadedTheme>> = LazyLock::new(|| Arc::new(LoadedTheme::default()));

    user_dir
        .and_then(|dir| load_user_theme(name, dir))
        .or_else(|| bundled(name))
        .or_else(|| bundled(DEFAULT_THEME))
        .unwrap_or_else(|| Arc::clone(&EMPTY))
}

pub static SYNTAX: LazyLock<SyntaxSet> = LazyLock::new(SyntaxSet::load_defaults_newlines);

/// Brand accent for the "up" portion of the logo #00B8D4.
pub const LOGO_ACCENT: Color = Color::Rgb(0x00, 0xB8, 0xD4);

#[derive(Debug, Clone, Copy, Default)]
struct MarkdownStyles {
    text: Style,
    heading_marker: Style,
    heading: Style,
}

/// The current theme.
#[derive(Debug, Clone)]
pub struct Theme {
    name: Arc<str>,
    loaded: Arc<LoadedTheme>,
    pub background: Color,
    pub foreground: Color,
}

/// Colors and highlighting styles derived from a resolved theme.
#[derive(Debug, Default)]
pub struct ThemePalette {
    pub accent: Color,
    pub code_background: Color,
    pub output_background: Color,
    pub info_background: Color,
    pub info_foreground: Color,
    pub active: Color,
    pub success: Color,
    pub error: Color,
    pub logo: Color,
    pub muted: Color,
    pub warning: Color,
    markdown: Option<MarkdownStyles>,
}

impl ThemePalette {
    fn from_spec(spec: &ThemeSpec, syntax: &syn::Theme) -> Self {
        let code_background = spec
            .ui
            .code_background
            .map(HexColor::to_color)
            .unwrap_or_else(|| adjust_contrast(&spec.colors.primary.background.to_color(), 15));
        let output_background = spec
            .ui
            .output_background
            .map(HexColor::to_color)
            .unwrap_or_else(|| adjust_contrast(&code_background, -7));
        let info_background = spec
            .ui
            .info_background
            .map(HexColor::to_color)
            .unwrap_or_else(|| adjust_contrast(&code_background, 15));
        let info_foreground = spec
            .ui
            .info_foreground
            .map(HexColor::to_color)
            .unwrap_or_else(|| adjust_contrast(&info_background, 70));

        Self {
            accent: spec.accent().to_color(),
            active: spec.active().to_color(),
            code_background,
            output_background,
            info_background,
            info_foreground,
            logo: LOGO_ACCENT,
            success: spec.success().to_color(),
            error: spec.error().to_color(),
            muted: spec.muted().to_color(),
            warning: spec.warning().to_color(),
            markdown: syntect_markdown_styles(syntax),
        }
    }
}

impl Deref for Theme {
    type Target = ThemePalette;

    fn deref(&self) -> &Self::Target {
        &self.loaded.palette
    }
}

impl Default for Theme {
    fn default() -> Self {
        static DEFAULT_LOADED: LazyLock<Arc<LoadedTheme>> = LazyLock::new(|| {
            Arc::new(LoadedTheme {
                syntax: load_theme(DEFAULT_THEME).syntax.clone(),
                palette: ThemePalette {
                    markdown: Some(MarkdownStyles::default()),
                    ..ThemePalette::default()
                },
                background: Color::Reset,
                foreground: Color::Reset,
            })
        });
        Self {
            name: DEFAULT_THEME.into(),
            loaded: Arc::clone(&DEFAULT_LOADED),
            background: Color::Reset,
            foreground: Color::Reset,
        }
    }
}

impl Theme {
    pub fn new(name: &str, transparent: bool) -> Self {
        Self::new_with_dir(name, transparent, UserConfig::themes_dir().as_deref())
    }

    fn new_with_dir(name: &str, transparent: bool, user_dir: Option<&Path>) -> Self {
        let loaded = load_theme_with_dir(name, user_dir);
        let (background, foreground) = if transparent {
            (Color::Reset, Color::Reset)
        } else {
            (loaded.background, loaded.foreground)
        };
        Self {
            name: name.into(),
            loaded,
            background,
            foreground,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn style(&self) -> Style {
        Style::default().fg(self.foreground)
    }

    /// Style Syntect assigns to ordinary Markdown text in this theme.
    pub fn markdown_text_style(&self) -> Style {
        self.markdown
            .map_or_else(|| self.style(), |styles| styles.text)
    }

    /// Style Syntect assigns to the `#` marker of a Markdown heading.
    pub fn markdown_heading_marker_style(&self) -> Style {
        self.markdown
            .map_or_else(|| self.style(), |styles| styles.heading_marker)
    }

    /// Style Syntect assigns to Markdown heading text in this theme.
    pub fn markdown_heading_style(&self) -> Style {
        self.markdown
            .map_or_else(|| self.style(), |styles| styles.heading)
    }

    /// The base style for the entire application, including the background color.
    pub fn global_style(&self) -> Style {
        Style::default().bg(self.background).fg(self.foreground)
    }

    pub fn active_style(&self) -> Style {
        Style::default()
            .bg(self.active)
            .fg(adjust_contrast(&self.active, 100))
    }

    pub fn inactive_style(&self) -> Style {
        Style::default().fg(self.info_background)
    }

    pub fn table_header_style(&self) -> Style {
        self.code_info_style()
    }

    pub fn rule_style(&self) -> Style {
        Style::default()
            .fg(self.info_background)
            .add_modifier(Modifier::DIM)
    }

    pub fn code_style(&self) -> Style {
        Style::default().bg(self.code_background)
    }

    pub fn code_info_style(&self) -> Style {
        Style::default()
            .bg(self.info_background)
            .fg(self.info_foreground)
    }

    pub fn success_style(&self) -> Style {
        Style::default().fg(self.success)
    }

    pub fn success_badge_style(&self) -> Style {
        Style::default()
            .bg(self.success)
            .fg(adjust_contrast(&self.success, 100))
    }

    pub fn error_style(&self) -> Style {
        Style::default().fg(self.error)
    }

    pub fn error_badge_style(&self) -> Style {
        Style::default()
            .bg(self.error)
            .fg(adjust_contrast(&self.error, 100))
    }

    pub fn muted_style(&self) -> Style {
        Style::default().fg(self.muted)
    }

    pub fn info_badge_style(&self) -> Style {
        Style::default()
            .bg(self.active)
            .fg(adjust_contrast(&self.active, 100))
    }

    pub fn active_fg_style(&self) -> Style {
        Style::default().fg(self.active)
    }

    pub fn warning_fg_style(&self) -> Style {
        Style::default().fg(self.warning)
    }

    /// Style for inline code runs inside markdown text.
    pub fn inline_code_style(&self) -> Style {
        Style::default().fg(self.active).bg(self.code_background)
    }

    /// Style for inline links in markdown text.
    pub fn link_style(&self) -> Style {
        Style::default()
            .fg(self.accent)
            .add_modifier(Modifier::UNDERLINED)
    }

    /// Style for inline images (rendered as their alt text) in markdown text.
    pub fn image_style(&self) -> Style {
        Style::default()
            .fg(self.muted)
            .add_modifier(Modifier::ITALIC)
    }

    /// Alias for task-running color.
    pub fn running_style(&self) -> Style {
        self.warning_fg_style()
    }

    pub fn selection_style(&self) -> Style {
        Style::default()
            .bg(self.accent)
            .fg(adjust_contrast(&self.accent, 100))
    }

    pub fn search_highlight_style(&self) -> Style {
        Style::default()
            .bg(self.accent)
            .fg(adjust_contrast(&self.accent, 100))
    }

    pub fn logo_style(&self) -> Style {
        Style::default().fg(self.logo)
    }

    pub(crate) fn badge_style(&self, color: Color) -> Style {
        Style::default().bg(color).fg(adjust_contrast(&color, 100))
    }

    /// Highlights code using the current theme's syntax highlighting.
    /// Returns ratatui [`Text`] with styled spans, or plain text on failure.
    #[tracing::instrument(
        level = "debug",
        name = "syntax_highlight",
        skip_all,
        fields(language = ext, bytes = code.len())
    )]
    pub fn highlight(&self, code: &str, ext: &str) -> Text<'static> {
        let syntax = find_syntax_or_default(ext, code);
        let mut h = HighlightLines::new(syntax, &self.loaded.syntax);

        let mut lines: Vec<Line<'static>> = Vec::new();
        for line in LinesWithEndings::from(code) {
            let Ok(ranges) = h.highlight_line(line, &SYNTAX) else {
                return Text::raw(code.to_owned());
            };

            let spans: Vec<Span<'static>> = ranges
                .into_iter()
                .map(|(style, text)| {
                    Span::styled(
                        strip_line_ending(text).to_owned(),
                        syntect_style_to_ratatui(style),
                    )
                })
                .collect();
            lines.push(Line::from(spans));
        }
        Text::from(lines)
    }
}

fn derive_syntect_theme(name: &str, spec: &ThemeSpec) -> syn::Theme {
    let p = &spec.colors.normal;
    let b = &spec.colors.bright;
    let primary = &spec.colors.primary;
    let accent = spec.accent();
    let active = spec.active();
    let muted = spec.muted();
    let bright_blue = b.blue.unwrap_or(p.blue);
    let bright_cyan = b.cyan.unwrap_or(p.cyan);
    let bright_magenta = b.magenta.unwrap_or(p.magenta);

    let rules: &[(&str, HexColor, Option<syn::FontStyle>)] = &[
        (
            "comment, punctuation.definition.comment",
            muted,
            Some(syn::FontStyle::ITALIC),
        ),
        (
            "string, punctuation.definition.string, markup.raw, markup.inline.raw",
            p.green,
            None,
        ),
        ("constant.character.escape", bright_magenta, None),
        (
            "constant.numeric, constant.language, constant.character, constant.other, entity.other.attribute-name, markup.changed",
            p.yellow,
            None,
        ),
        (
            "keyword, storage.type, storage.modifier, punctuation.definition.keyword",
            p.magenta,
            None,
        ),
        (
            "keyword.operator, punctuation.accessor, punctuation.separator",
            bright_cyan,
            None,
        ),
        (
            "entity.name.function, support.function, variable.function",
            bright_blue,
            None,
        ),
        (
            "entity.name.type, entity.name.class, entity.name.struct, support.type, support.class",
            p.cyan,
            None,
        ),
        ("entity.name.tag, markup.deleted, invalid", p.red, None),
        ("markup.inserted", p.green, None),
        (
            "variable.parameter",
            p.red,
            Some(syn::FontStyle::ITALIC),
        ),
        (
            "markup.heading, entity.name.section",
            active,
            Some(syn::FontStyle::BOLD),
        ),
        (
            "punctuation.definition.heading",
            muted,
            Some(syn::FontStyle::BOLD),
        ),
        ("markup.bold", primary.foreground, Some(syn::FontStyle::BOLD)),
        (
            "markup.italic",
            primary.foreground,
            Some(syn::FontStyle::ITALIC),
        ),
        (
            "markup.underline.link",
            accent,
            Some(syn::FontStyle::UNDERLINE),
        ),
    ];

    let scopes = rules
        .iter()
        .filter_map(|&(selector, color, font_style)| {
            Some(syn::ThemeItem {
                scope: syn::ScopeSelectors::from_str(selector).ok()?,
                style: syn::StyleModifier {
                    foreground: Some(color.to_syn()),
                    background: None,
                    font_style,
                },
            })
        })
        .collect();

    let selection = HexColor::from_color(adjust_contrast(&primary.background.to_color(), 15))
        .unwrap_or(p.black);

    syn::Theme {
        name: Some(name.to_owned()),
        author: None,
        settings: syn::ThemeSettings {
            foreground: Some(primary.foreground.to_syn()),
            background: Some(primary.background.to_syn()),
            caret: Some(primary.foreground.to_syn()),
            accent: Some(accent.to_syn()),
            active_guide: Some(active.to_syn()),
            selection: Some(selection.to_syn()),
            line_highlight: Some(selection.to_syn()),
            ..Default::default()
        },
        scopes,
    }
}

fn strip_line_ending(text: &str) -> &str {
    text.strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .or_else(|| text.strip_suffix('\r'))
        .unwrap_or(text)
}

fn syntect_style_to_ratatui(style: syn::Style) -> Style {
    let mut out = Style::default();
    let fg = style.foreground;
    if fg.a > 0 {
        out = out.fg(Color::Rgb(fg.r, fg.g, fg.b));
    }

    // Syntax-scope backgrounds are applied by the render pipeline instead.
    if style.font_style.contains(syn::FontStyle::BOLD) {
        out = out.add_modifier(Modifier::BOLD);
    }
    if style.font_style.contains(syn::FontStyle::ITALIC) {
        out = out.add_modifier(Modifier::ITALIC);
    }
    if style.font_style.contains(syn::FontStyle::UNDERLINE) {
        out = out.add_modifier(Modifier::UNDERLINED);
    }
    out
}

/// Resolves Markdown styles directly from the theme's scope rules.
fn syntect_markdown_styles(theme: &syn::Theme) -> Option<MarkdownStyles> {
    const HEADING: &str = "text.html.markdown markup.heading.markdown markup.heading.1.markdown entity.name.section.markdown";
    const HEADING_MARKER: &str = "text.html.markdown markup.heading.markdown markup.heading.1.markdown punctuation.definition.heading.markdown";

    let highlighter = syn::Highlighter::new(theme);
    let style = |scope: &str| {
        let stack = ScopeStack::from_str(scope).ok()?;
        Some(syntect_style_to_ratatui(
            highlighter.style_for_stack(stack.as_slice()),
        ))
    };

    Some(MarkdownStyles {
        text: syntect_style_to_ratatui(highlighter.get_default()),
        heading_marker: style(HEADING_MARKER)?,
        heading: style(HEADING)?,
    })
}

/// Finds syntax by name or its content.
fn find_syntax(name: &str, code: &str) -> Option<&'static SyntaxReference> {
    SYNTAX
        .find_syntax_by_token(name)
        .or_else(|| SYNTAX.find_syntax_by_first_line(code))
}

/// Finds syntax by name or returns the default syntax.
pub(crate) fn find_syntax_or_default(name: &str, code: &str) -> &'static SyntaxReference {
    find_syntax(name, code).unwrap_or_else(|| {
        SYNTAX
            .find_syntax_by_extension(DEFAULT_SYNTAX)
            .unwrap_or_else(|| {
                tracing::warn!("Default syntax not found, falling back to first available");
                SYNTAX.syntaxes().first().expect("No syntaxes loaded")
            })
    })
}

/// Determines if a color is light based on its luminance.
fn is_light(r: f32, g: f32, b: f32) -> bool {
    0.299 * r + 0.587 * g + 0.114 * b >= 128.0
}

/// Adjusts color lightness towards the opposite of the current contrast.
/// If color is dark, lightens it. If light, darkens it.
fn adjust_contrast(color: &Color, amount: i16) -> Color {
    let dir = if let Color::Rgb(r, g, b) = color {
        if is_light(*r as f32, *g as f32, *b as f32) {
            -1
        } else {
            1
        }
    } else {
        0
    };
    adjust_lightness(color, amount * dir)
}

/// Adjusts color lightness by the given amount (positive = lighter, negative = darker).
fn adjust_lightness(color: &Color, amount: i16) -> Color {
    let Color::Rgb(r, g, b) = color else {
        return *color;
    };
    let r = (*r as i16 + amount).clamp(0, 255) as u8;
    let g = (*g as i16 + amount).clamp(0, 255) as u8;
    let b = (*b as i16 + amount).clamp(0, 255) as u8;
    Color::Rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::{
        available_themes_with_dir, bundled_theme_entries, find_syntax_or_default, Color, Theme,
        BUILTIN_SYNTAX, DEFAULT_THEME,
    };
    use std::sync::Arc;

    #[test]
    fn test_theme_loading() {
        let theme = Theme::new("base16-ocean.dark", false);
        assert_ne!(theme.background, Color::Reset);
        assert_ne!(theme.foreground, Color::Reset);
        // Base16 Ocean Dark background is #2b303b (43, 48, 59)
        assert_eq!(theme.background, Color::Rgb(43, 48, 59));

        let theme_transparent = Theme::new("base16-ocean.dark", true);
        assert_eq!(theme_transparent.background, Color::Reset);
        assert_eq!(theme_transparent.foreground, Color::Reset);
        assert!(Arc::ptr_eq(&theme.loaded, &theme_transparent.loaded));
    }

    #[test]
    fn unknown_names_share_the_default_palette_without_losing_their_name() {
        let fallback = Theme::new("unknown", false);
        assert_eq!(fallback.name(), "unknown");
        assert!(Arc::ptr_eq(
            &fallback.loaded,
            &Theme::new(DEFAULT_THEME, false).loaded
        ));
    }

    #[test]
    fn test_highlight_splits_lines_without_embedded_line_endings() {
        let theme = Theme::new("base16-ocean.dark", false);
        let highlighted = theme.highlight("one\ntwo\r\nthree", "txt");

        let rendered: Vec<String> = highlighted
            .lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
            })
            .collect();

        assert_eq!(rendered, ["one", "two", "three"]);
        assert!(
            highlighted
                .lines
                .iter()
                .flat_map(|line| line.spans.iter())
                .all(|span| !span.content.contains(['\r', '\n'])),
            "highlighted ratatui spans must not contain line endings"
        );
    }

    #[test]
    fn test_find_language() {
        [
            ("sh", "", "sh"),
            ("rb", "", "rb"),
            ("php", "", "php"),
            ("", "", "txt"),
            ("", "#!/usr/bin/sh", "sh"),
        ]
        .iter()
        .for_each(|(name, code, expected)| {
            let result = find_syntax_or_default(name, code);
            assert_eq!(result.file_extensions.first().unwrap(), *expected);
        })
    }

    #[test]
    fn bundled_themes_load_and_highlight() {
        for &(name, _) in bundled_theme_entries() {
            let theme = Theme::new_with_dir(name, false, None);
            assert_ne!(theme.background, Color::Reset, "{name}");
            assert_ne!(theme.foreground, Color::Reset, "{name}");
            assert_ne!(theme.accent, Color::Reset, "{name}");
            assert_ne!(theme.active, Color::Reset, "{name}");
            assert_ne!(theme.success, Color::Reset, "{name}");
            assert_ne!(theme.warning, Color::Reset, "{name}");
            assert_ne!(theme.error, Color::Reset, "{name}");
            assert_ne!(theme.muted, Color::Reset, "{name}");

            let highlighted = theme.highlight("fn main() { let x = \"hi\"; }", "rs");
            assert!(!highlighted.lines.is_empty(), "{name}");
            assert!(
                highlighted.lines[0].spans.len() > 1,
                "{name} should produce distinct syntax spans"
            );
        }
    }

    #[test]
    fn user_themes_override_and_preserve_builtin_syntax() {
        let dir = tempfile::tempdir().unwrap();
        let custom = r##"
[colors.primary]
background = "0x111111"
foreground = "#eeeeee"

[colors.normal]
black = "#222222"
red = "#ff0000"
green = "#00ff00"
yellow = "#ffff00"
blue = "#0000ff"
magenta = "#ff00ff"
cyan = "#00ffff"

[ui]
accent = "#abcdef"
"##;
        std::fs::write(dir.path().join("custom.toml"), custom).unwrap();
        std::fs::write(dir.path().join("base16-ocean.dark.toml"), custom).unwrap();

        let names = available_themes_with_dir(Some(dir.path()));
        assert!(names.contains(&"custom".to_string()));
        assert!(names.contains(&"base16-ocean.dark".to_string()));

        let custom_theme = Theme::new_with_dir("custom", false, Some(dir.path()));
        assert_eq!(custom_theme.background, Color::Rgb(0x11, 0x11, 0x11));
        assert_eq!(custom_theme.accent, Color::Rgb(0xab, 0xcd, 0xef));
        assert!(
            custom_theme.highlight("let x = 1;", "rs").lines[0]
                .spans
                .len()
                > 1
        );

        // Matching a syntect built-in name uses TOML UI colors + syntect's bundled highlighter.
        let hybrid = Theme::new_with_dir("base16-ocean.dark", false, Some(dir.path()));
        assert_eq!(hybrid.accent, Color::Rgb(0xab, 0xcd, 0xef));
        assert_eq!(hybrid.loaded.syntax, BUILTIN_SYNTAX["base16-ocean.dark"]);
    }
}
