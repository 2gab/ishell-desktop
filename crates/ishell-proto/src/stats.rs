// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What was heard in each period, by the listening history. A *time* has everything that was
//! heard, skips included, and a number of *plays* only the ones that count.

use std::fmt;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::command::parser::StatsPeriod;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const MINUTE_MS: i64 = 60 * 1000;

/// A day of the calendar, in no time zone: how many there are since 1970. It is written
/// `2026-12-24`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day(i64);

impl Day {
    /// The day that it is at this instant, in Unix milliseconds, so many minutes from UTC.
    pub fn at(ms: i64, utc_offset_minutes: i32) -> Self {
        let local = ms.saturating_add(i64::from(utc_offset_minutes) * MINUTE_MS);
        Self(local.div_euclid(DAY_MS))
    }

    /// When it starts, in Unix milliseconds.
    pub fn start_ms(self, utc_offset_minutes: i32) -> i64 {
        self.0 * DAY_MS - i64::from(utc_offset_minutes) * MINUTE_MS
    }

    /// The month is from 1 to 12.
    pub fn new(year: i64, month: u32, day: u32) -> Self {
        // The year starts in March, so that the day that may not be there is the last one.
        let year = if month > 2 { year } else { year - 1 };
        let month = i64::from((month + 9) % 12);
        let day_of_year = (153 * month + 2) / 5 + i64::from(day) - 1;
        let (era, year) = (year.div_euclid(400), year.rem_euclid(400));
        Self(era * 146_097 + year * 365 + year / 4 - year / 100 + day_of_year - 719_468)
    }

    /// The year, the month and the day.
    pub fn date(self) -> (i64, u32, u32) {
        let days = self.0 + 719_468;
        let (era, day) = (days.div_euclid(146_097), days.rem_euclid(146_097));
        let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
        let day_of_year = day - (365 * year + year / 4 - year / 100);
        let month = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * month + 2) / 5 + 1;
        let month = (month + 2) % 12 + 1;
        let year = era * 400 + year + i64::from(month <= 2);
        (year, month as u32, day as u32)
    }

    /// From 0, which is Monday, to 6.
    pub fn weekday(self) -> usize {
        (self.0 + 3).rem_euclid(7) as usize
    }

    #[must_use]
    pub fn plus(self, days: i64) -> Self {
        Self(self.0 + days)
    }

    /// How many days it is after the other.
    pub fn since(self, other: Self) -> i64 {
        self.0 - other.0
    }

    /// The months since the year 0, which tell how far one is from another.
    pub fn month_number(self) -> i64 {
        let (year, month, _) = self.date();
        year * 12 + i64::from(month) - 1
    }

    /// The first day of the month that is so many after the one of this day.
    #[must_use]
    pub fn first_of_month(self, months: i64) -> Self {
        let number = self.month_number() + months;
        Self::new(number.div_euclid(12), number.rem_euclid(12) as u32 + 1, 1)
    }

    /// From `2026-12-24`. Only a day that exists.
    pub fn parse(text: &str) -> Option<Self> {
        let (rest, day) = text.rsplit_once('-')?;
        let (year, month) = rest.rsplit_once('-')?;
        let date = (year.parse().ok()?, month.parse().ok()?, day.parse().ok()?);
        let is_near = (0..=9999).contains(&date.0) && (1..=12).contains(&date.1) && date.2 <= 31;
        let day = is_near.then(|| Self::new(date.0, date.1, date.2))?;
        (day.date() == date).then_some(day)
    }
}

impl fmt::Display for Day {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (year, month, day) = self.date();
        write!(f, "{year:04}-{month:02}-{day:02}")
    }
}

impl Serialize for Day {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Day {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| D::Error::custom(format!("not a day: {text}")))
    }
}

/// What was heard until now, by period. It changes with the history, and at midnight.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatsState {
    /// The day that the periods end in, where the daemon is.
    pub today: Day,
    /// The last 7 days, today included.
    pub week: PeriodStats,
    /// The last 30.
    pub month: PeriodStats,
    /// The year of `today`, since January.
    pub year: PeriodStats,
    /// The whole history.
    pub all: PeriodStats,
}

impl StatsState {
    pub fn of(&self, period: StatsPeriod) -> &PeriodStats {
        match period {
            StatsPeriod::Week => &self.week,
            StatsPeriod::Month => &self.month,
            StatsPeriod::Year => &self.year,
            StatsPeriod::All => &self.all,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeriodStats {
    pub listening_ms: u64,
    pub plays: u32,
    /// How many different tracks have a play.
    pub tracks: u32,
    /// Missing when nothing was heard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline: Option<Timeline>,
    // The most played, at most `PeriodStats::MOST` of each. The ones with as many plays come by
    // the time that they were heard, and then by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub top_tracks: Vec<TopTrack>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub top_artists: Vec<TopArtist>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub top_albums: Vec<TopAlbum>,
}

impl PeriodStats {
    pub const MOST: u32 = 20;

    /// Nothing was heard, not even a part of a track.
    pub fn is_empty(&self) -> bool {
        self.listening_ms == 0 && self.plays == 0
    }
}

/// How much was heard along the period. It has no holes: where nothing was heard there is a 0.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timeline {
    pub by: TimeUnit,
    /// The first day, or the first of the first month.
    pub from: Day,
    /// The time of each day or month, one after the other. The last one is not over.
    pub listening_ms: Vec<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TimeUnit {
    Day,
    Month,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopTrack {
    /// Missing when the track has left the library. The rest is as it was then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording_id: Option<String>,
    pub title: String,
    /// The album artist or, without one, the artist.
    pub artist: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    pub plays: u32,
    pub listening_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopArtist {
    /// As in `library/artists`, where it may no longer be.
    pub name: String,
    pub plays: u32,
    pub listening_ms: u64,
}

/// Tracks without an album are in none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopAlbum {
    pub title: String,
    pub artist: String,
    pub plays: u32,
    pub listening_ms: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// UTC-3, all year.
    const SAO_PAULO: i32 = -180;

    #[test]
    fn a_day_is_the_one_of_the_calendar() {
        for (text, days, weekday) in [
            ("1970-01-01", 0, 3),
            ("1969-12-31", -1, 2),
            ("2000-02-29", 11_016, 1),
            ("2026-12-24", 20_811, 3),
            ("2100-03-01", 47_541, 0),
        ] {
            let day = Day::parse(text).unwrap();
            assert_eq!((day, day.weekday()), (Day(days), weekday), "{text}");
            assert_eq!(day.to_string(), text);
        }
        for days in -200_000..200_000 {
            let (year, month, day) = Day(days).date();
            assert_eq!(Day::new(year, month, day), Day(days));
        }
        for text in [
            "2026-02-29",
            "2026-13-01",
            "2026-00-01",
            "2026-1",
            "ontem",
            "2026-01-00",
        ] {
            assert_eq!(Day::parse(text), None, "{text}");
        }
    }

    #[test]
    fn a_day_starts_at_the_midnight_of_the_place() {
        let day = Day::new(2026, 12, 24);
        let midnight = day.start_ms(SAO_PAULO);
        assert_eq!(midnight, day.start_ms(0) + 3 * 60 * MINUTE_MS);
        assert_eq!(Day::at(midnight, SAO_PAULO), day);
        assert_eq!(Day::at(midnight - 1, SAO_PAULO), day.plus(-1));
        // It was already the 24th in Greenwich.
        assert_eq!(Day::at(midnight - 1, 0), day);
    }

    #[test]
    fn the_months_go_over_the_year() {
        let day = Day::new(2026, 11, 30);
        let first = |months| day.first_of_month(months).to_string();
        assert_eq!(first(0), "2026-11-01");
        assert_eq!(first(2), "2027-01-01");
        assert_eq!(first(-11), "2025-12-01");
    }
}
