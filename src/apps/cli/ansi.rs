use ratatui::style::{Color, Modifier, Style};

/// Converts a ratatui [`Color`] to an ANSI foreground color escape sequence.
pub(crate) fn ansi_fg(color: Color) -> String {
    match color {
        Color::Rgb(r, g, b) => format!("\x1b[38;2;{};{};{}m", r, g, b),
        Color::Indexed(i) => format!("\x1b[38;5;{}m", i),
        _ => "\x1b[39m".to_string(),
    }
}

/// Converts a ratatui [`Color`] to an ANSI background color escape sequence.
pub(crate) fn ansi_bg(color: Color) -> String {
    match color {
        Color::Rgb(r, g, b) => format!("\x1b[48;2;{};{};{}m", r, g, b),
        Color::Indexed(i) => format!("\x1b[48;5;{}m", i),
        _ => "\x1b[49m".to_string(),
    }
}

/// Converts a ratatui [`Style`] to an ANSI escape sequence string.
pub(crate) fn ansi_style(style: Style) -> String {
    let mut out = String::new();
    if let Some(fg) = style.fg {
        out.push_str(&ansi_fg(fg));
    }
    if let Some(bg) = style.bg {
        out.push_str(&ansi_bg(bg));
    }
    if style.add_modifier.contains(Modifier::BOLD) {
        out.push_str("\x1b[1m");
    }
    if style.add_modifier.contains(Modifier::DIM) {
        out.push_str("\x1b[2m");
    }
    if style.add_modifier.contains(Modifier::ITALIC) {
        out.push_str("\x1b[3m");
    }
    if style.add_modifier.contains(Modifier::UNDERLINED) {
        out.push_str("\x1b[4m");
    }
    if style.add_modifier.contains(Modifier::SLOW_BLINK) {
        out.push_str("\x1b[5m");
    }
    if style.add_modifier.contains(Modifier::RAPID_BLINK) {
        out.push_str("\x1b[6m");
    }
    if style.add_modifier.contains(Modifier::REVERSED) {
        out.push_str("\x1b[7m");
    }
    if style.add_modifier.contains(Modifier::HIDDEN) {
        out.push_str("\x1b[8m");
    }
    if style.add_modifier.contains(Modifier::CROSSED_OUT) {
        out.push_str("\x1b[9m");
    }
    out
}
