// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What was heard in a period: how much, along the time, and the most played.
//!
//! The numbers come from the daemon, for every period at once, so another period shows with
//! nothing to wait for.

use ishell_proto::command::parser::{StatsPeriod, StatsTop};
use ishell_proto::library::AlbumTitle;
use ishell_proto::stats::{
    Day, PeriodStats, StatsState, TimeUnit, Timeline, TopAlbum, TopArtist, TopTrack,
};

use crate::home::Area;
use crate::library::Place;
use crate::list::{Block, Highlight, Row, stack};
use crate::pane::{Pane, field};
use crate::screen::Stage;
use crate::shelf::{Item, Shelf};
use crate::text::{Line, Look, Placed, span};
use crate::theme::Token;
use crate::words::{join, long_time, without_artist};

/// In the order that the keys go through the lists.
const TOPS: [StatsTop; 3] = [StatsTop::Tracks, StatsTop::Artists, StatsTop::Albums];

const DAYS: [&str; 7] = ["seg", "ter", "qua", "qui", "sex", "sáb", "dom"];
const MONTHS: [&str; 12] = [
    "jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez",
];

/// The rows of the bars, which are taller on a taller screen.
const FEWEST_BARS: usize = 3;
const MOST_BARS: usize = 8;

/// The columns of the totals, beside the bars.
const TOTALS: usize = 22;

/// The columns of the longest title, with the corners of the border.
const TITLE: usize = 24;

/// The columns of the widest bar, with the space after it.
const WIDEST_BAR: usize = 12;

/// The narrowest column of a list where a common title is whole beside its numbers.
const LIST: usize = 48;

/// The shortest list: two items and the borders.
const SHORTEST_LIST: usize = 4;

impl Item for TopTrack {
    fn is(&self, other: &Self) -> bool {
        // The ones that have left the library have no id.
        self.recording_id == other.recording_id
            && (self.recording_id.is_some()
                || (&self.title, &self.artist, &self.album)
                    == (&other.title, &other.artist, &other.album))
    }

    fn text(&self) -> String {
        format!("{} {}", self.title, self.artist)
    }
}

impl Item for TopArtist {
    fn is(&self, other: &Self) -> bool {
        self.name == other.name
    }

    fn text(&self) -> String {
        self.name.clone()
    }
}

impl Item for TopAlbum {
    fn is(&self, other: &Self) -> bool {
        (&self.title, &self.artist) == (&other.title, &other.artist)
    }

    fn text(&self) -> String {
        format!("{} {}", self.title, self.artist)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Stats {
    /// None until the daemon says it.
    state: Option<StatsState>,
    /// The daemon records nothing: `:set history=off`.
    pub is_off: bool,
    period: StatsPeriod,
    focus: StatsTop,
    tracks: Shelf<TopTrack>,
    artists: Shelf<TopArtist>,
    albums: Shelf<TopAlbum>,
}

impl Stats {
    /// The new numbers. What is selected stays so, wherever it is now.
    pub fn set(&mut self, state: StatsState) {
        self.state = Some(state);
        self.fill();
    }

    pub fn state(&self) -> Option<&StatsState> {
        self.state.as_ref()
    }

    /// Without the daemon. The period and the list are of the user, and stay.
    pub fn forget(&mut self) {
        self.state = None;
        self.clear();
    }

    pub fn show(&mut self, period: Option<StatsPeriod>, top: Option<StatsTop>) {
        if let Some(period) = period.filter(|period| *period != self.period) {
            self.period = period;
            // From the first of each list.
            self.clear();
            self.fill();
        }
        self.focus = top.unwrap_or(self.focus);
    }

    fn clear(&mut self) {
        self.tracks.clear();
        self.artists.clear();
        self.albums.clear();
    }

    fn fill(&mut self) {
        let Some(state) = &self.state else {
            return;
        };
        let period = state.of(self.period).clone();
        self.tracks.set(period.top_tracks);
        self.artists.set(period.top_artists);
        self.albums.set(period.top_albums);
    }

    fn has(&self, top: StatsTop) -> bool {
        match top {
            StatsTop::Tracks => !self.tracks.is_empty(),
            StatsTop::Artists => !self.artists.is_empty(),
            StatsTop::Albums => !self.albums.is_empty(),
        }
    }

    /// The list that the keys act on. One with nothing isn't there.
    pub fn focused(&self) -> Option<StatsTop> {
        let first = || TOPS.into_iter().find(|top| self.has(*top));
        Some(self.focus).filter(|top| self.has(*top)).or_else(first)
    }

    pub fn next_pane(&mut self, back: bool) {
        let mut tops: Vec<_> = TOPS.into_iter().filter(|top| self.has(*top)).collect();
        if back {
            tops.reverse();
        }
        let at = tops.iter().position(|top| Some(*top) == self.focused());
        if let Some(at) = at {
            self.focus = tops[(at + 1) % tops.len()];
        }
    }

    pub fn step(&mut self, rows: isize) {
        match self.focused() {
            Some(StatsTop::Tracks) => self.tracks.step(rows),
            Some(StatsTop::Artists) => self.artists.step(rows),
            Some(StatsTop::Albums) => self.albums.step(rows),
            None => {}
        }
    }

    /// Where the selected one is in the library. None if it is a track that has left it.
    pub fn place(&self) -> Option<Place> {
        match self.focused()? {
            StatsTop::Tracks => {
                let track = self.tracks.selected()?;
                Some(Place {
                    artist: track.artist.clone(),
                    album: Some(AlbumTitle {
                        title: track.album.clone(),
                    }),
                    recording_id: Some(track.recording_id.clone()?),
                })
            }
            StatsTop::Artists => Some(Place {
                artist: self.artists.selected()?.name.clone(),
                ..Place::default()
            }),
            StatsTop::Albums => {
                let album = self.albums.selected()?;
                Some(Place {
                    artist: album.artist.clone(),
                    album: Some(AlbumTitle {
                        title: Some(album.title.clone()),
                    }),
                    recording_id: None,
                })
            }
        }
    }

    pub fn draw(&self, area: Area, stage: &Stage) -> Vec<Placed> {
        let look = stage.look;
        let Some(state) = &self.state else {
            return Vec::new();
        };
        if state.all.is_empty() {
            let text = if self.is_off {
                "histórico desligado · :set history=on"
            } else {
                "nada ouvido ainda"
            };
            return phrase("stats", text, area, look);
        }
        let stats = state.of(self.period);
        let label = format!("stats · {}", self.title(state.today));
        if stats.is_empty() {
            let text = match self.period {
                StatsPeriod::Week => "nada ouvido nos últimos 7 dias".to_owned(),
                StatsPeriod::Month => "nada ouvido nos últimos 30 dias".to_owned(),
                _ => format!("nada ouvido em {}", self.title(state.today)),
            };
            return phrase(&label, &text, area, look);
        }

        let columns = self.columns(area.width, stage);
        let tallest = columns.iter().map(Vec::len).max().unwrap_or(0);
        let below = tallest * SHORTEST_LIST;
        let bars = (area.height / 5).clamp(FEWEST_BARS, MOST_BARS);
        let bars = bars.min(area.height.saturating_sub(below + 3));
        let mut top = self.listening(stats, bars, area.width, look);
        top.label = label;
        // The list with the keys stays when there is no room for both.
        let has_room = tallest == 0 || area.height >= top.height() + SHORTEST_LIST - 1;
        let lines = if has_room {
            top.draw(area.width, area.height, look)
        } else {
            Vec::new()
        };
        let y = area.y + lines.len();
        let mut placed: Vec<_> = lines
            .into_iter()
            .zip(area.y..)
            .map(|(line, y)| Placed { x: area.x, y, line })
            .collect();

        let count = columns.len().max(1);
        let room = area.width.saturating_sub(stage.gap * (count - 1));
        let mut x = area.x;
        for (at, tops) in columns.into_iter().enumerate() {
            // What doesn't divide goes to the first ones.
            let width = room / count + usize::from(at < room % count);
            let column = Area {
                x,
                y,
                width,
                height: (area.y + area.height).saturating_sub(y),
            };
            let blocks = tops.into_iter().map(|top| self.list(top, stage));
            placed.extend(stack(blocks.collect(), column, look));
            x += width + stage.gap;
        }
        placed
    }

    /// The year is its number, as on Android.
    fn title(&self, today: Day) -> String {
        match self.period {
            StatsPeriod::Week => "week".to_owned(),
            StatsPeriod::Month => "month".to_owned(),
            StatsPeriod::Year => today.date().0.to_string(),
            StatsPeriod::All => "all".to_owned(),
        }
    }

    /// The lists that have something, side by side when a title is whole in each.
    fn columns(&self, width: usize, stage: &Stage) -> Vec<Vec<StatsTop>> {
        let mut tops: Vec<_> = TOPS.into_iter().filter(|top| self.has(*top)).collect();
        let apart = |count: usize| LIST * count + stage.gap * (count - 1);
        match tops.len() {
            0 => Vec::new(),
            1 => vec![tops],
            _ if stage.columns == 1 => vec![tops],
            3 if width < apart(3) => {
                let rest = tops.split_off(1);
                vec![tops, rest]
            }
            _ => tops.into_iter().map(|top| vec![top]).collect(),
        }
    }

    /// The totals and the bars side by side or, on a narrow screen, one over the other.
    fn listening(&self, stats: &PeriodStats, rows: usize, width: usize, look: &Look) -> Pane {
        let inside = width.saturating_sub(4);
        let number = |count: u32| (count > 0).then(|| count.to_string());
        let totals = [
            ("time", Some(long_time(stats.listening_ms))),
            ("plays", number(stats.plays)),
            ("tracks", number(stats.tracks)),
        ];
        let totals = totals.into_iter();
        let totals = totals.filter_map(|(key, value)| Some((key, value?)));
        let chart = stats.timeline.as_ref().filter(|_| rows >= FEWEST_BARS);
        let is_beside = inside >= TOTALS * 3;
        let chart = chart.and_then(|timeline| {
            let room = if is_beside { inside - TOTALS } else { inside };
            Chart::of(timeline, self.period, room, look)
        });
        let mut corner = chart.as_ref().map_or(String::new(), Chart::peak);
        // Beside the title, which comes first.
        if width < (look.measure)(&corner) + TITLE {
            corner.clear();
        }
        let bars = chart.map_or(Vec::new(), |chart| chart.draw(rows, look));
        let lines = if bars.is_empty() || !is_beside {
            let one = totals.map(|(key, value)| {
                let key = span(format!("{key} "), Token::Dim);
                [key, span(format!("{value}   "), Token::Fg)]
            });
            let one = one.flatten().collect();
            [vec![one], bars].concat()
        } else {
            let mut totals: Vec<Line> = totals
                .map(|(key, value)| field(key, [span(value, Token::Fg)]))
                .collect();
            totals.resize(bars.len(), Line::new());
            let rows = totals.into_iter().zip(bars);
            rows.map(|(mut line, bars)| {
                let space = TOTALS.saturating_sub(look.width(&line));
                line.push(span(" ".repeat(space), Token::Fg));
                line.extend(bars);
                line
            })
            .collect()
        };
        Pane {
            corner,
            lines,
            ..Pane::default()
        }
    }

    fn list<'a>(&'a self, top: StatsTop, stage: &'a Stage) -> Block<'a> {
        match top {
            StatsTop::Tracks => self.ranking("tracks", top, &self.tracks, stage, move |track| {
                let title = without_artist(&track.title, &track.artist).to_owned();
                let artist = Some(track.artist.clone()).filter(|artist| !artist.is_empty());
                let row = Row::new(join([Some(title), artist]), "");
                let Some(id) = &track.recording_id else {
                    return (row.color(Token::Faint), track.plays, track.listening_ms);
                };
                let row = match stage.playing(|item| item.recording_id.as_ref() == Some(id)) {
                    Some(mark) => row.mark(mark, Token::Accent),
                    None => row,
                };
                (row, track.plays, track.listening_ms)
            }),
            StatsTop::Artists => self.ranking("artists", top, &self.artists, stage, |artist| {
                (
                    Row::new(&artist.name, ""),
                    artist.plays,
                    artist.listening_ms,
                )
            }),
            StatsTop::Albums => self.ranking("albums", top, &self.albums, stage, |album| {
                let artist = Some(album.artist.clone()).filter(|artist| !artist.is_empty());
                let text = join([Some(album.title.clone()), artist]);
                (Row::new(text, ""), album.plays, album.listening_ms)
            }),
        }
    }

    /// `1 Farol Aceso    31 · 1h 23min`, with the numbers of all rows aligned.
    fn ranking<'a, T: Item>(
        &self,
        label: &str,
        top: StatsTop,
        shelf: &'a Shelf<T>,
        stage: &'a Stage,
        row: impl Fn(&T) -> (Row, u32, u64) + 'a,
    ) -> Block<'a> {
        let (is_focused, selected) = (self.focused() == Some(top), Some(shelf.at()));
        let highlight = if is_focused {
            Highlight::Selected
        } else {
            Highlight::None
        };
        let numbers = shelf.items().iter().map(|item| {
            let (_, plays, ms) = row(item);
            (plays.to_string().len(), long_time(ms).len())
        });
        let (plays_width, time_width) =
            numbers.fold((0, 0), |most, one| (most.0.max(one.0), most.1.max(one.1)));
        let ranks = shelf.len().to_string().len();
        let of = move |at: usize| {
            let Some(item) = shelf.get(at) else {
                return Row::new("", "");
            };
            let (row, plays, ms) = row(item);
            let time = long_time(ms);
            Row {
                code: format!("{:>ranks$}", at + 1),
                detail: format!("{plays:>plays_width$} · {time:>time_width$}"),
                ..row
            }
        };
        let block = Block::list(label, shelf.len(), selected, highlight, stage.look, of);
        block.corner("plays · time".to_owned())
    }
}

/// The only line there is.
fn phrase(label: &str, text: &str, area: Area, look: &Look) -> Vec<Placed> {
    let width = area.width.min((look.measure)(text).max(28) + 4);
    let inside = width.saturating_sub(4);
    let lines = look.wrap(text, inside).into_iter();
    let lines = lines.map(|line| vec![span(line, Token::Dim)]).collect();
    stack(
        vec![Block::text(label, lines)],
        Area { width, ..area },
        look,
    )
}

/// A bar for each day, month or year.
struct Chart {
    bars: Vec<Bar>,
    /// The columns of each one, with the space after it. A bar of one column has none.
    pitch: usize,
}

struct Bar {
    ms: u64,
    /// Under the bar, if there is room.
    label: String,
    /// Of the best one, in the corner of the pane.
    name: String,
}

impl Chart {
    /// Months that are too many for the width become years, and then the last ones that fit.
    fn of(timeline: &Timeline, period: StatsPeriod, width: usize, look: &Look) -> Option<Self> {
        let times = &timeline.listening_ms;
        let fits = |count: usize| count * 2 <= width + 1;
        let mut bars: Vec<Bar> = match timeline.by {
            TimeUnit::Day => (0..)
                .zip(times)
                .map(|(at, ms)| day(timeline.from.plus(at), *ms, period))
                .collect(),
            TimeUnit::Month if fits(times.len()) => (0..)
                .zip(times)
                .map(|(at, ms)| month(timeline.from.first_of_month(at), *ms, period))
                .collect(),
            TimeUnit::Month => {
                let mut years: Vec<(i64, u64)> = Vec::new();
                for (at, ms) in (0..).zip(times) {
                    let year = timeline.from.first_of_month(at).date().0;
                    match years.last_mut().filter(|(last, _)| *last == year) {
                        Some((_, sum)) => *sum += ms,
                        None => years.push((year, *ms)),
                    }
                }
                let year = |(year, ms): (i64, u64)| Bar {
                    ms,
                    label: year.to_string(),
                    name: year.to_string(),
                };
                years.into_iter().map(year).collect()
            }
        };
        // Without a space between them, if that is what it takes.
        bars.drain(..bars.len().saturating_sub(width));
        let pitch = (width + 1).checked_div(bars.len())?.min(WIDEST_BAR);
        let label = bars.iter().map(|bar| (look.measure)(&bar.label)).max()?;
        // At least a space between the labels.
        let step = (label + 1).div_ceil(pitch).max(1);
        // In a month, one a week.
        let step = if (4..7).contains(&step) { 7 } else { step };
        for (at, bar) in bars.iter_mut().enumerate() {
            let is_whole = at * pitch + (look.measure)(&bar.label) <= width;
            if at % step != 0 || !is_whole {
                bar.label.clear();
            }
        }
        Some(Self { bars, pitch })
    }

    /// `sáb 19/12 · 1h 20min`, which says how much the tallest bar is. With a single bar, it is
    /// the total, which is already there.
    fn peak(&self) -> String {
        let heard = self.bars.iter().filter(|bar| bar.ms > 0);
        let best = heard.clone().rev().max_by_key(|bar| bar.ms);
        let best = best.filter(|_| heard.count() > 1);
        best.map_or(String::new(), |bar| {
            format!("pico {} · {}", bar.name, long_time(bar.ms))
        })
    }

    /// The bars in so many rows, and their labels in one more.
    fn draw(&self, rows: usize, look: &Look) -> Vec<Line> {
        let most = self.bars.iter().map(|bar| bar.ms).max().unwrap_or(0).max(1);
        let full = rows * 8;
        // What is not zero is always seen.
        let height = |bar: &Bar| match bar.ms {
            0 => 0,
            ms => ((u128::from(ms) * full as u128 / u128::from(most)) as usize).max(1),
        };
        let heights: Vec<_> = self.bars.iter().map(height).collect();
        let row = |row: usize| {
            let from = (rows - 1 - row) * 8;
            let color = ((from + 4) * 100 / full) as u8;
            let cells = heights.iter().map(|height| {
                let cell = look.glyphs.eighths(height.saturating_sub(from));
                let space = &" "[..self.pitch.min(2) - 1];
                format!("{}{space}", cell.repeat((self.pitch - 1).max(1)))
            });
            vec![span(
                cells.collect::<String>().trim_end(),
                Token::Level(color),
            )]
        };
        let mut lines: Vec<Line> = (0..rows).map(row).collect();
        let mut labels = String::new();
        for (at, bar) in self.bars.iter().enumerate() {
            let space = (at * self.pitch).saturating_sub((look.measure)(&labels));
            if !bar.label.is_empty() {
                labels += &" ".repeat(space);
                labels += &bar.label;
            }
        }
        lines.push(vec![span(labels, Token::Faint)]);
        lines
    }
}

fn day(day: Day, ms: u64, period: StatsPeriod) -> Bar {
    let (_, month, number) = day.date();
    let (weekday, date) = (DAYS[day.weekday()], format!("{number:02}/{month:02}"));
    Bar {
        ms,
        name: format!("{weekday} {date}"),
        label: if period == StatsPeriod::Week {
            weekday.to_owned()
        } else {
            date
        },
    }
}

/// In a history of years, January has the name of the year.
fn month(first: Day, ms: u64, period: StatsPeriod) -> Bar {
    let (year, number, _) = first.date();
    let month = MONTHS[number as usize - 1];
    let is_all = period == StatsPeriod::All;
    Bar {
        ms,
        name: if is_all {
            format!("{month} {year}")
        } else {
            month.to_owned()
        },
        label: if is_all && number == 1 {
            year.to_string()
        } else {
            month.to_owned()
        },
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::text::tests::{LOOK, plain};

    /// A month with something in every list, and a history of so many months.
    pub fn state() -> StatsState {
        let track = TopTrack {
            recording_id: Some("r1".to_owned()),
            title: "Quando o Vento Vira no Fim da Tarde, 灯台の光".to_owned(),
            artist: "Vela Norte".to_owned(),
            plays: 12,
            listening_ms: 3_000_000,
            ..TopTrack::default()
        };
        let week = PeriodStats {
            listening_ms: 9_000_000,
            plays: 40,
            tracks: 20,
            timeline: Some(timeline(TimeUnit::Day, "2026-12-18", 7)),
            top_tracks: vec![track; 20],
            top_artists: vec![TopArtist::default(); 9],
            top_albums: vec![TopAlbum::default(); 3],
        };
        StatsState {
            today: Day::new(2026, 12, 24),
            all: week.clone(),
            week,
            ..StatsState::default()
        }
    }

    fn timeline(by: TimeUnit, from: &str, count: u64) -> Timeline {
        Timeline {
            by,
            from: Day::parse(from).unwrap(),
            listening_ms: (1..=count).map(|at| at * 60_000).collect(),
        }
    }

    fn labels(timeline: &Timeline, period: StatsPeriod, width: usize) -> String {
        let chart = Chart::of(timeline, period, width, &LOOK).unwrap();
        let lines = chart.draw(3, &LOOK);
        assert!(lines.iter().all(|line| LOOK.width(line) <= width));
        plain(&lines[3])
    }

    #[test]
    fn the_bars_say_when_they_are() {
        let week = timeline(TimeUnit::Day, "2026-12-18", 7);
        let row = labels(&week, StatsPeriod::Week, 41);
        assert_eq!(row, "sex   sáb   dom   seg   ter   qua   qui");
        let month = timeline(TimeUnit::Day, "2026-11-25", 30);
        let row = labels(&month, StatsPeriod::Month, 60);
        assert_eq!(row.split_whitespace().count(), 10);
        assert!(row.starts_with("25/11 28/11 01/12"), "{row}");
        // Where one in five fits, one a week.
        let row = labels(&month, StatsPeriod::Month, 36);
        assert_eq!(row, "25/11  02/12  09/12  16/12  23/12");
        let chart = Chart::of(&month, StatsPeriod::Month, 36, &LOOK).unwrap();
        assert_eq!((chart.bars.len(), chart.pitch), (30, 1));
        // January says the year, and too many months are years.
        let all = timeline(TimeUnit::Month, "2024-11-01", 26);
        let row = labels(&all, StatsPeriod::All, 160);
        assert!(row.starts_with("nov   dez   2025  fev"), "{row}");
        assert_eq!(
            labels(&all, StatsPeriod::All, 40),
            "2024        2025        2026"
        );
        let peak =
            |timeline: &Timeline, period| Chart::of(timeline, period, 60, &LOOK).unwrap().peak();
        assert_eq!(peak(&week, StatsPeriod::Week), "pico qui 24/12 · 7min");
        assert_eq!(peak(&all, StatsPeriod::All), "pico dez 2026 · 26min");
        // It would be the total.
        let one = timeline(TimeUnit::Day, "2026-12-24", 1);
        assert_eq!(peak(&one, StatsPeriod::All), "");
    }

    #[test]
    fn what_is_not_zero_is_seen() {
        let day = Timeline {
            listening_ms: vec![1_000, 0, 36_000_000],
            ..timeline(TimeUnit::Day, "2026-12-22", 0)
        };
        let chart = Chart::of(&day, StatsPeriod::All, 23, &LOOK).unwrap();
        let rows: Vec<_> = chart
            .draw(2, &LOOK)
            .iter()
            .map(|line| plain(line))
            .collect();
        let full = "█".repeat(7);
        assert_eq!(rows[0], format!("{}{full}", " ".repeat(16)));
        assert_eq!(rows[1], format!("{}{}{full}", "▁".repeat(7), " ".repeat(9)));
    }

    #[test]
    fn the_keys_go_through_the_lists_there_are() {
        let mut state = state();
        state.week.top_artists.clear();
        let mut stats = Stats::default();
        assert_eq!(stats.focused(), None);
        stats.show(None, Some(StatsTop::Artists));
        stats.set(state);
        assert_eq!(stats.focused(), Some(StatsTop::Tracks));
        stats.next_pane(false);
        assert_eq!(stats.focused(), Some(StatsTop::Albums));
        stats.next_pane(false);
        assert_eq!(stats.focused(), Some(StatsTop::Tracks));
        stats.next_pane(true);
        assert_eq!(stats.focused(), Some(StatsTop::Albums));
        // Another period starts at the first of each list.
        stats.step(2);
        assert_eq!(stats.albums.at(), 2);
        stats.show(Some(StatsPeriod::All), None);
        assert_eq!(stats.albums.at(), 0);
        stats.show(Some(StatsPeriod::Month), None);
        assert_eq!((stats.focused(), stats.place()), (None, None));
    }
}
