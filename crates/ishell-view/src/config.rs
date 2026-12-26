// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The mode of the config: the file, key by key, as the board of ishell-android. The daemon says
//! what is in it, and nothing here is changed without it.

use ishell_proto::event::{ConfigEntry, ConfigState, LyricsLine, LyricsState, LyricsWord};

use crate::glyphs::Glyphs;
use crate::home::Area;
use crate::list::scroll_bar;
use crate::lyrics::{LyricsStyle, typed};
use crate::pane::Pane;
use crate::text::{Line, Look, Placed, span};
use crate::theme::{SAMPLE, Theme, Token};
use crate::viz::{self, Place, Style};
use crate::wallpaper::{self, Wallpaper};

/// As wide as a line of the file needs: what is behind shows beside it.
const WIDEST: usize = 100;

/// What the borders take from a pane.
const FRAME: usize = 4;

/// The pane with the path.
const HEADER: usize = 3;

#[derive(Debug, Clone, Default)]
pub struct Config {
    state: ConfigState,
    /// Among the rows that can be selected.
    selected: usize,
}

/// What the keys act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item<'a> {
    Key(&'a ConfigEntry),
    ClearHistory,
    Reset,
}

enum Row<'a> {
    Blank,
    Section(String),
    /// Something to read, and not to select.
    Text(String),
    Item(Item<'a>),
}

impl Config {
    pub fn state(&self) -> &ConfigState {
        &self.state
    }

    /// The same key stays selected, even if there are others now.
    pub fn set(&mut self, state: ConfigState) {
        let name = |item: Option<Item>| match item {
            Some(Item::Key(entry)) => Some((entry.section.clone(), entry.key.clone())),
            _ => None,
        };
        let before = name(self.selected());
        // What isn't a key is counted from the end.
        let left = self.items().len().saturating_sub(self.selected);
        let is_first = self.state.entries.is_empty();
        self.state = state;
        if is_first {
            self.selected = 0;
            return;
        }
        let items = self.items();
        let same = match before {
            Some(_) => items.iter().position(|item| name(Some(*item)) == before),
            None => items.len().checked_sub(left),
        };
        let last = items.len().saturating_sub(1);
        self.selected = same.unwrap_or(self.selected).min(last);
    }

    /// Down or, when negative, up. It stops at the ends.
    pub fn step(&mut self, rows: isize) {
        let last = self.items().len().saturating_sub(1);
        self.selected = self.selected.saturating_add_signed(rows).min(last);
    }

    pub fn selected(&self) -> Option<Item<'_>> {
        self.items().get(self.selected).copied()
    }

    fn items(&self) -> Vec<Item<'_>> {
        let rows = self.rows().into_iter();
        let items = rows.filter_map(|row| match row {
            Row::Item(item) => Some(item),
            _ => None,
        });
        items.collect()
    }

    fn rows(&self) -> Vec<Row<'_>> {
        let mut rows = Vec::new();
        let sections = self.state.entries.chunk_by(|a, b| a.section == b.section);
        for entries in sections {
            let name = &entries[0].section;
            rows.push(Row::Section(if name.is_empty() {
                "fora de seção".to_owned()
            } else {
                format!("[{name}]")
            }));
            rows.extend(entries.iter().map(|entry| Row::Item(Item::Key(entry))));
            if name == "history" {
                rows.push(Row::Item(Item::ClearHistory));
            }
            rows.push(Row::Blank);
        }
        rows.push(Row::Section("[sobre]".to_owned()));
        let version = env!("CARGO_PKG_VERSION");
        rows.push(Row::Text(format!(
            "ishell {version} · {}",
            env!("CARGO_PKG_LICENSE")
        )));
        rows.push(Row::Item(Item::Reset));
        rows
    }

    /// `path` is where the file is, ready to show.
    pub fn draw(&self, path: &str, theme: &'static Theme, area: Area, look: &Look) -> Vec<Placed> {
        let width = area.width.min(WIDEST);
        let inside = width.saturating_sub(FRAME);
        let mut placed = Vec::new();
        let mut y = area.y;
        let mut place = |lines: Vec<Line>| {
            for line in lines {
                placed.push(Placed { x: area.x, y, line });
                y += 1;
            }
        };
        let rows = self.rows();
        // On a short screen the keys come first.
        let has_header = area.height > HEADER + 5;
        if has_header {
            let header = Pane {
                lines: vec![self.header(path, inside, look)],
                ..Pane::default()
            };
            place(header.draw(width, HEADER, look));
        }
        let height = area.height - if has_header { HEADER } else { 0 };
        let room = height.saturating_sub(2);
        let scrolls = rows.len() > room;
        let columns = inside.saturating_sub(if scrolls { 2 } else { 0 });
        let mut items = 0;
        let at = rows.iter().position(|row| {
            items += usize::from(matches!(row, Row::Item(_)));
            items > self.selected
        });
        // The selected one is always in view, near the middle.
        let last = rows.len().saturating_sub(room);
        let start = at.unwrap_or_default().saturating_sub(room / 2).min(last);
        let keys = self.state.entries.iter();
        let longest = keys.map(|entry| (look.measure)(&entry.key)).max();
        let longest = longest.unwrap_or_default().min(columns / 2);
        let shown = rows.iter().enumerate().skip(start).take(room);
        let lines = shown.map(|(row, what)| {
            let line = match what {
                Row::Blank => Line::new(),
                Row::Section(name) => vec![span(name, Token::Faint)],
                Row::Text(text) => vec![span(text, Token::Dim)],
                Row::Item(item) => {
                    let selected = at == Some(row);
                    let line = item_line(*item, selected, longest, theme, columns, look);
                    let under = if selected {
                        Token::Selection
                    } else {
                        Token::Panel
                    };
                    look.fill(line, columns, under)
                }
            };
            let mut line = look.fill(line, columns, Token::Panel);
            if scrolls {
                line.extend(scroll_bar(row - start, room, rows.len(), start, look));
            }
            line
        });
        let pane = Pane {
            lines: lines.collect(),
            focused: true,
            ..Pane::default()
        };
        place(pane.draw(width, height, look));
        placed
    }

    /// The path and, on the right, whether what is on the screen is what is in the file.
    fn header(&self, path: &str, width: usize, look: &Look) -> Line {
        // What is about a key is said beside it.
        let is_whole = !self.state.entries.iter().any(|key| key.warning.is_some());
        let warning = self.state.warning.as_deref().filter(|_| is_whole);
        let (state, color) = match warning {
            Some(warning) => {
                let text = warning.strip_prefix("config.toml: ").unwrap_or(warning);
                (text, Token::Err)
            }
            None => ("salvo", Token::Ok),
        };
        let state = [span(look.fit(state, width), color)];
        let room = width.saturating_sub(look.width(&state) + 2);
        let path = [span(look.tail(path, room), Token::Dim)];
        look.ends(&path, &state, width, 0)
            .unwrap_or_else(|| state.to_vec())
    }
}

/// `theme = nord`, what is wrong with it or a sample, and `›`.
fn item_line(
    item: Item,
    selected: bool,
    longest: usize,
    theme: &'static Theme,
    width: usize,
    look: &Look,
) -> Line {
    let color = |token| {
        if selected {
            Token::SelectionText
        } else {
            token
        }
    };
    let entry = match item {
        Item::Key(entry) => entry,
        Item::ClearHistory | Item::Reset => {
            let does = if item == Item::Reset {
                "restaurar padrões"
            } else {
                "apagar histórico"
            };
            let text = format!("{} {does}", look.glyphs.close());
            return vec![span(text, color(Token::Err))];
        }
    };
    let (name, value) = match (entry.used, entry.line) {
        (false, _) => (Token::Faint, Token::Faint),
        // The default, which the file doesn't have.
        (true, None) => (Token::Accent, Token::Dim),
        (true, Some(_)) => (Token::Accent, Token::Fg),
    };
    let key = look.fit(&entry.key, longest);
    let padding = " ".repeat(longest - (look.measure)(&key));
    let mut left = vec![
        span(format!("{key}{padding}"), color(name)),
        span(" = ", color(Token::Faint)),
    ];
    let mut right = Line::new();
    if let Some(warning) = &entry.warning {
        // The place is on the line already.
        let place = format!("{}.{} ", entry.section, entry.key);
        let text = warning.strip_prefix(&place).unwrap_or(warning);
        right.push(span(text, color(Token::Warn)));
    } else if !entry.used {
        right.push(span("só no Android", color(Token::Faint)));
    } else if entry.key == "theme" {
        right.extend(SAMPLE.map(|token| crate::text::Span {
            theme: Some(theme),
            ..span(" ", token).on(token)
        }));
    }
    if entry.used {
        right.push(span(
            format!(" {}", look.glyphs.prompt()),
            color(Token::Faint),
        ));
    }
    let taken = look.width(&left);
    // The value gives way to what is wrong with it, down to a few characters.
    let least = (look.measure)(&entry.value).min(8);
    let most = width.saturating_sub(taken + least + 2);
    if look.width(&right) > most {
        let text = right.remove(0);
        let rest = look.width(&right);
        let text = crate::text::Span {
            text: look.fit(&text.text, most.saturating_sub(rest)),
            ..text
        };
        right.insert(0, text);
    }
    let room = width.saturating_sub(taken + look.width(&right) + 1);
    left.push(span(look.fit(&entry.value, room), color(value)));
    look.ends(&left, &right, width, 0).unwrap_or(left)
}

/// What an option of a key looks like, under the list of a picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preview {
    Viz(Style),
    Wallpaper(Wallpaper, Style),
    Lyrics(LyricsStyle),
    Glyphs(Glyphs),
}

impl Preview {
    /// `viz` is the style in use. `None` for a key that has nothing to see.
    pub fn of(key: &str, option: &str, viz: Style) -> Option<Self> {
        Some(match key {
            "viz" => Self::Viz(Style::named(option)),
            "wallpaper" | "player_wallpaper" => Self::Wallpaper(Wallpaper::of(key, option), viz),
            "lyrics_style" => Self::Lyrics(LyricsStyle::named(option)),
            "glyphs" => Self::Glyphs(Glyphs::named(option)),
            _ => return None,
        })
    }

    /// The same for every option of a key.
    pub fn rows(self) -> usize {
        match self {
            Self::Viz(_) | Self::Wallpaper(..) => 4,
            Self::Lyrics(_) | Self::Glyphs(_) => 1,
        }
    }

    pub fn draw(self, area: Area, look: &Look) -> Vec<Placed> {
        let bars = || viz::still(viz::count(area.width));
        let lines = match self {
            Self::Viz(style) => {
                viz::draw(&bars(), style, Place::Pane, area.width, area.height, look)
            }
            Self::Wallpaper(wallpaper, style) => {
                return match wallpaper.with(style) {
                    Wallpaper::None => Vec::new(),
                    Wallpaper::Cava => {
                        wallpaper::cava(&bars(), style, Place::Wallpaper, area, look)
                    }
                    Wallpaper::Mountains => wallpaper::mountains(area, look),
                };
            }
            Self::Lyrics(style) => vec![lyrics_sample(style)],
            Self::Glyphs(glyphs) => {
                let symbols = [
                    glyphs.arrow_right(),
                    glyphs.play(),
                    glyphs.pause(),
                    glyphs.next(),
                    glyphs.shuffle(),
                    glyphs.branch(),
                    glyphs.volume(70),
                    glyphs.close(),
                ];
                vec![vec![span(symbols.join("  "), Token::Accent)]]
            }
        };
        let lines = lines.into_iter().zip(area.y..);
        let placed = lines.map(|(line, y)| Placed {
            x: area.x,
            y,
            line: look.fill(line, area.width, Token::PanelOpaque),
        });
        placed.collect()
    }
}

/// Half sung, or with the cursor at its end.
fn lyrics_sample(style: LyricsStyle) -> Line {
    const TEXT: &str = "a maré sobe devagar";
    let word = LyricsWord {
        at_ms: 0,
        text: TEXT.to_owned(),
        end_ms: Some(1_000),
    };
    let state = LyricsState {
        lines: vec![LyricsLine {
            at_ms: Some(0),
            text: TEXT.to_owned(),
            words: vec![word],
        }],
        ..LyricsState::default()
    };
    let sung = style.sung(&state, 0, 500);
    let sung = sung.unwrap_or_else(|| TEXT.chars().count());
    let mut line = vec![span("> ", Token::Accent).bold()];
    line.extend(typed(vec![TEXT.to_owned()], TEXT, sung).concat());
    line
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::text::tests::{LOOK, plain};

    fn entry(section: &str, key: &str, value: &str) -> ConfigEntry {
        ConfigEntry {
            section: section.to_owned(),
            key: key.to_owned(),
            value: value.to_owned(),
            line: Some(3),
            used: true,
            warning: None,
        }
    }

    pub(crate) fn state() -> ConfigState {
        ConfigState {
            entries: vec![
                entry("look", "theme", "nord"),
                entry("look", "viz", "bars"),
                entry("history", "history", "on"),
            ],
            ..ConfigState::default()
        }
    }

    fn config() -> Config {
        let mut config = Config::default();
        config.set(state());
        config
    }

    fn rows(config: &Config, width: usize, height: usize) -> Vec<String> {
        let area = Area {
            x: 0,
            y: 0,
            width,
            height,
        };
        let theme = &Theme::all()[0];
        let drawn = config.draw("~/config.toml", theme, area, &LOOK);
        drawn.iter().map(|placed| plain(&placed.line)).collect()
    }

    #[test]
    fn the_same_key_stays_selected() {
        let mut config = config();
        config.step(1);
        let key = |config: &Config| match config.selected() {
            Some(Item::Key(entry)) => entry.key.clone(),
            other => format!("{other:?}"),
        };
        assert_eq!(key(&config), "viz");
        let mut state = config.state().clone();
        state.entries.insert(0, entry("look", "font", "14"));
        config.set(state.clone());
        assert_eq!(key(&config), "viz");
        config.step(isize::MAX);
        assert_eq!(config.selected(), Some(Item::Reset));
        state.entries.remove(0);
        config.set(state.clone());
        assert_eq!(config.selected(), Some(Item::Reset));
        config.step(-1);
        assert_eq!(config.selected(), Some(Item::ClearHistory));
        // The one that was selected is gone.
        config.step(-1);
        state.entries.truncate(1);
        config.set(state);
        assert!(config.selected().is_some());
    }

    #[test]
    fn what_is_wrong_is_beside_the_key() {
        let mut config = config();
        let mut state = config.state().clone();
        state.warning = Some("config.toml: look.viz inválido, usando bars".to_owned());
        state.entries[1].warning = Some("look.viz inválido, usando bars".to_owned());
        config.set(state.clone());
        let shown = rows(&config, 60, 20);
        assert!(shown[1].ends_with("salvo │"), "{shown:?}");
        let row = shown.iter().find(|row| row.contains("viz")).unwrap();
        assert!(row.contains("viz     = bars"), "{row}");
        assert!(row.ends_with("inválido, usando bars › │"), "{row}");
        // The one that no key has is of the whole file.
        state.entries[1].warning = None;
        state.warning = Some("config.toml: não deu para ler (linha 2)".to_owned());
        config.set(state);
        let shown = rows(&config, 60, 20);
        assert!(shown[1].ends_with("não deu para ler (linha 2) │"));
    }

    #[test]
    fn the_selected_key_is_in_view_on_a_short_screen() {
        let mut config = config();
        for _ in 0..5 {
            let shown = rows(&config, 40, 6).concat();
            let name = match config.selected().unwrap() {
                Item::Key(entry) => entry.key.clone(),
                Item::ClearHistory => "apagar".to_owned(),
                Item::Reset => "restaurar".to_owned(),
            };
            assert!(shown.contains(&name), "{name}: {shown}");
            config.step(1);
        }
    }
}
