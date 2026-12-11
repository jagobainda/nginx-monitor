use ratatui::{
    Frame,
    layout::Constraint::Length,
    style::Style,
    text::{Line, Span},
    widgets::{Clear, Padding, Paragraph},
};

use crate::{
    args::{Config, Section, format_source},
    palette::Palette,
    ui::{bold, hint_line, identity, is_too_small, label, panel},
};

const ITEMS: [Item; 4] = [
    Item::Section(Section::Requests),
    Item::Section(Section::Connections),
    Item::Section(Section::NewConnections),
    Item::Source,
];
const FULL: (u16, u16) = (34, 11);
const SMALL: (u16, u16) = (26, 6);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Section(Section),
    Source,
}

#[derive(Default)]
pub struct Menu {
    selected: usize,
}

impl Menu {
    pub fn selected(&self) -> Item {
        ITEMS[self.selected]
    }

    pub fn up(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    pub fn down(&mut self) {
        self.selected = (self.selected + 1).min(ITEMS.len() - 1);
    }

    pub fn draw(&self, frame: &mut Frame, config: &Config, palette: &Palette, is_saved: bool) {
        let window = frame.area();
        if is_too_small(window) {
            return;
        }
        let is_full = window.width >= FULL.0 && window.height >= FULL.1;
        let (width, height) = if is_full { FULL } else { SMALL };
        let area = window.centered(Length(width), Length(height));

        let accent = palette.settings;
        let mut block = panel("settings", accent, accent).padding(Padding::ZERO);
        if !is_saved {
            let problem = Line::styled(" settings not saved ", palette.error);
            block = block.title_bottom(problem.centered());
        }
        let source = if is_full { "" } else { "source " };
        let items = ITEMS.map(|item| self.row(item, source, config, palette));
        let lines = if is_full {
            let [requests, connections, new_connections, source] = items;
            let hints = [("↑↓", "move"), ("space", "change"), ("m", "close")];
            vec![
                Line::from(label(" sections", palette)),
                requests,
                connections,
                new_connections,
                Line::default(),
                Line::from(label(" source", palette)),
                source,
                Line::default(),
                hint_line(&hints, "", palette),
            ]
        } else {
            items.to_vec()
        };
        frame.render_widget(Clear, area);
        frame.render_widget(Paragraph::new(lines).block(block), area);
    }

    fn row(
        &self,
        item: Item,
        source: &'static str,
        config: &Config,
        palette: &Palette,
    ) -> Line<'static> {
        let (before, name, color) = match item {
            Item::Section(section) => {
                let (name, accent) = identity(section, config.source, palette);
                if config.sections.shows(section) {
                    (Span::styled("● ", accent), name, palette.text)
                } else {
                    (label("○ ", palette), name, palette.muted)
                }
            }
            Item::Source => (
                label(source, palette),
                format_source(config.source),
                palette.text,
            ),
        };
        let (marker, name) = if item == self.selected() {
            (" › ", bold(name, palette.settings))
        } else {
            ("   ", Span::styled(name, Style::new().fg(color)))
        };
        Line::from(vec![bold(marker, palette.settings), before, name])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_over_every_item_and_stops_at_the_ends() {
        let mut menu = Menu::default();

        menu.up();
        assert_eq!(menu.selected(), Item::Section(Section::Requests));
        for item in [
            Item::Section(Section::Connections),
            Item::Section(Section::NewConnections),
            Item::Source,
            Item::Source,
        ] {
            menu.down();
            assert_eq!(menu.selected(), item);
        }
        menu.up();
        assert_eq!(menu.selected(), Item::Section(Section::NewConnections));
    }
}
