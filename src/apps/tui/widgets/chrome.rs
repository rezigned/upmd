use ratatui::{
    style::{Color, Style},
    text::{Line, Span, Text},
    widgets::{Block, Borders, Padding, Paragraph},
};

use crate::apps::theme::Theme;

impl Theme {
    /// Returns a styled badge `Line` for the given mode label.
    ///
    /// Each primary mode gets a distinct background drawn from theme colors
    /// so the badge feels native to the active theme.
    pub(crate) fn mode_badge(&self, label: &'static str, color: Color) -> Line<'static> {
        Line::from(format!(" {label} ")).style(self.badge_style(color))
    }

    pub(crate) fn shortcuts(&self, keys: &[(String, String)]) -> Line<'static> {
        let mut spans: Vec<Span<'static>> = Vec::with_capacity(keys.len() * 3);
        for (i, (key, desc)) in keys.iter().enumerate() {
            if i > 0 {
                spans.push(Span::styled("  ", self.inactive_style()));
            }
            spans.push(Span::styled(key.clone(), self.active_fg_style()));
            spans.push(Span::raw(format!(" {}", desc)).style(self.muted_style()));
        }
        Line::from(spans)
    }

    pub(crate) fn keymap_shortcuts<T, F>(
        &self,
        items: &[(T, keymap::Item)],
        mut predicate: F,
    ) -> Line<'static>
    where
        F: FnMut(&T) -> bool,
    {
        let shortcuts: Vec<(String, String)> = items
            .iter()
            .filter(|(action, _)| predicate(action))
            .filter_map(|(_, item)| {
                let symbol = item.symbol.as_deref().unwrap_or_default();
                let help = item.help.as_deref().unwrap_or_default();
                if symbol.is_empty() || help.is_empty() {
                    None
                } else {
                    Some((symbol.to_string(), help.to_string()))
                }
            })
            .collect();
        self.shortcuts(&shortcuts)
    }

    pub(crate) fn footer<'a, T>(&self, text: T) -> Paragraph<'a>
    where
        T: Into<Text<'a>>,
    {
        Paragraph::new(text).block(
            Block::default()
                .padding(Padding::horizontal(1))
                .style(Style::default().bg(self.background)),
        )
    }

    pub(crate) fn block(&self) -> Block<'_> {
        Block::default().style(Style::default().fg(self.foreground).bg(self.background))
    }

    pub(crate) fn popup_block<'a>(&self, title: &'a str) -> Block<'a> {
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(self.active))
            .style(self.global_style())
            .title(format!(" {} ", title))
            .title_alignment(ratatui::layout::Alignment::Center)
            .padding(Padding::horizontal(1))
    }
}
