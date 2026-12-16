use crate::stats::{Bounds, Dates, Period, Summary, TopItem, period_window};
use jiff::{Timestamp, civil::Date, tz::TimeZone};

#[derive(Clone, Debug)]
pub struct Window {
    pub period: Period,
    pub from: String,
    pub to: String,
    pub last_day: Date,
    pub tz: String,
}

impl Window {
    pub fn dates(&self) -> Dates<'_> {
        Dates {
            from: &self.from,
            to: &self.to,
            tz: &self.tz,
        }
    }

    pub fn eligible(&self, summary: &Summary) -> bool {
        let (minutes, songs) = match self.period {
            Period::Week => (30, 5),
            Period::Month => (120, 15),
            Period::Half => (300, 25),
            Period::Year => (600, 30),
        };
        summary.total_ms / 60_000 >= minutes && summary.unique_songs >= songs
    }
}

pub fn closed(today: Date, tz: &str, bounds: &Bounds) -> Vec<Window> {
    if bounds.plays <= 0 {
        return Vec::new();
    }
    let zone = TimeZone::get(tz).ok();
    let local = |s: &str| Some(s.parse::<Timestamp>().ok()?.to_zoned(zone.clone()?).date());
    let first = bounds.first_at.as_deref().and_then(local);
    let last = bounds.last_at.as_deref().and_then(local);
    let mut result = Vec::new();
    for (period, count) in [(Period::Year, 3), (Period::Half, 6), (Period::Month, 36), (Period::Week, 8)] {
        let Some((mut to, _)) = period_window(period, today) else { continue };
        for _ in 0..count {
            let Ok(last_day) = to.yesterday() else { break };
            let Some((from, _)) = period_window(period, last_day) else { break };
            if first.as_ref().is_some_and(|f| f >= &to) {
                break;
            }
            if last.as_ref().is_none_or(|l| l >= &from) {
                result.push(Window {
                    period,
                    from: from.to_string(),
                    to: to.to_string(),
                    last_day,
                    tz: tz.to_owned(),
                });
            }
            to = from;
        }
    }
    result.sort_by(|a, b| b.to.cmp(&a.to));
    result
}

#[derive(Clone)]
pub struct Entry {
    pub window: Window,
    pub summary: Summary,
}

#[derive(Default)]
pub struct Tops {
    pub songs: Vec<TopItem>,
    pub artists: Vec<TopItem>,
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Card {
    Welcome,
    Minutes,
    Song,
    Artist,
    Songs,
    Artists,
    Devices,
    Closing,
}

#[cfg(test)]
impl Tops {
    pub fn cards(&self, period: Period) -> Vec<Card> {
        use Card::*;
        if matches!(period, Period::Half | Period::Year) {
            return vec![Minutes, Song, Artist, Songs, Devices, Closing];
        }
        let mut list = vec![Welcome, Minutes];
        if !self.songs.is_empty() {
            list.push(Song);
        }
        if self.artists.len() >= 3 {
            list.push(Artists);
        } else if !self.artists.is_empty() {
            list.push(Artist);
        } else if self.songs.len() >= 3 {
            list.push(Songs);
        }
        list.push(Closing);
        list
    }
}

#[cfg(any(debug_assertions, test))]
pub fn demo() -> (Vec<Entry>, Tops) {
    let (tz, today) = crate::stats::local_today();
    let bounds = Bounds {
        first_at: None,
        last_at: None,
        plays: 500,
    };
    let mut entries = Vec::new();
    for window in closed(today, &tz, &bounds) {
        if entries.iter().any(|e: &Entry| e.window.period == window.period) {
            continue;
        }
        let minutes = match window.period {
            Period::Week => 165,
            Period::Month => 713,
            Period::Half => 3810,
            Period::Year => 8124,
        };
        let summary = Summary {
            total_ms: minutes * 60_000,
            plays: minutes / 3,
            unique_songs: minutes / 5,
            unique_artists: 12,
            unique_albums: 18,
            by_device: vec![("phone".into(), minutes * 39_000), ("desktop".into(), minutes * 21_000)],
        };
        entries.push(Entry { window, summary });
    }
    let item = |title: &str| TopItem {
        title: title.into(),
        key: title.into(),
        subtitle: String::new(),
        thumbnail_url: None,
        play_ms: 900_000,
        plays: 5,
        devices: Default::default(),
    };
    let songs = ["Órbita", "Luz de invierno", "Mar abierto", "Cobalto", "Mirador"]
        .into_iter()
        .map(item)
        .collect();
    (
        entries,
        Tops {
            songs,
            artists: vec![item("Luna Norte")],
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stats::{parse_bounds, parse_summary, parse_top, share};

    #[test]
    fn stories_select_available_rankings() {
        use Card::*;
        let (_, mut tops) = demo();
        assert_eq!(tops.cards(Period::Year), [Minutes, Song, Artist, Songs, Devices, Closing]);
        assert_eq!(tops.cards(Period::Week), [Welcome, Minutes, Song, Artist, Closing]);
        tops.artists.resize(3, tops.artists[0].clone());
        assert_eq!(tops.cards(Period::Month)[3], Artists);
        tops.artists.clear();
        assert_eq!(tops.cards(Period::Week)[3], Songs);
        assert_eq!(Tops::default().cards(Period::Month), [Welcome, Minutes, Closing]);
    }

    #[test]
    fn only_closed_windows_and_both_thresholds() {
        let bounds = parse_bounds(r#"{"plays":1200}"#).unwrap();
        let windows = closed("2024-07-01".parse().unwrap(), "America/Managua", &bounds);
        assert_eq!(windows.len(), 53);
        for (period, start, minutes, songs) in [
            (Period::Week, "2024-06-24", 30, 5),
            (Period::Month, "2024-06-01", 120, 15),
            (Period::Half, "2024-01-01", 300, 25),
            (Period::Year, "2023-01-01", 600, 30),
        ] {
            let w = windows.iter().find(|w| w.period == period).unwrap();
            assert_eq!(w.from, start);
            assert_eq!(w.to, if period == Period::Year { "2024-01-01" } else { "2024-07-01" });
            let mut summary = parse_summary("{}").unwrap();
            summary.total_ms = minutes * 60_000;
            summary.unique_songs = songs;
            assert!(w.eligible(&summary));
            summary.total_ms -= 1;
            assert!(!w.eligible(&summary));
            summary.total_ms += 1;
            summary.unique_songs -= 1;
            assert!(!w.eligible(&summary));
        }
    }

    #[test]
    fn maps_local_bounds_nullable_tops_and_devices() {
        let b = parse_bounds(r#"{"first_at":"2024-07-01T01:00:00Z","last_at":"2024-07-01T01:00:00Z","plays":1}"#).unwrap();
        let w = closed("2024-07-03".parse().unwrap(), "America/Managua", &b);
        assert_eq!(w.len(), 3);
        assert!(w.iter().all(|w| w.to == "2024-07-01"));
        let s =
            parse_summary(r#"{"total_ms":1800000,"unique_songs":5,"by_device":[{"device":"desktop","ms":450000},{"device":"phone","ms":1350000}]}"#)
                .unwrap();
        assert_eq!((share(&s).phone_pct, share(&s).laptop_pct), (75, 25));
        let rows = parse_top(r#"[null,{"key":"id","title":"Echo","thumbnail_url":null}]"#).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "Echo");
        assert!(rows[0].thumbnail_url.is_none());
    }
}
