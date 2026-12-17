use super::*;
#[derive(Clone)]
pub(in crate::ui::recaps) struct Data {
    pub(super) period: Period,
    pub(super) user: String,
    pub(super) phone: f32,
    values: HashMap<String, String>,
}
impl Data {
    pub(in crate::ui::recaps) fn new(entry: &Entry, tops: &Tops, user: &str) -> Self {
        use crate::stats::{DeviceBucket, device_bucket};
        let w = &entry.window;
        let p = w.period;
        let s = &entry.summary;
        let split = share(s);
        let mins = s.total_ms / 60000;
        let days = i64::from(
            w.last_day
                .since(w.from.parse::<jiff::civil::Date>().unwrap())
                .unwrap()
                .get_days(),
        ) + 1;
        let device = |bucket| {
            s.by_device
                .iter()
                .filter(|(key, _)| device_bucket(key) == Some(bucket))
                .map(|(_, v)| v)
                .sum::<i64>()
                / 60000
        };
        let (phone, laptop) = (device(DeviceBucket::Phone), device(DeviceBucket::Laptop));
        let song = tops.songs.first();
        let artist = tops.artists.first();
        let title = song.map(name).unwrap_or("—");
        let who = artist.map(name).unwrap_or("—");
        let mut values = HashMap::new();
        let mut set = |id: &str, v: String| {
            values.insert(id.to_string(), v);
        };
        let head = strval(&period(p)["head"]).split('·').next().unwrap().trim();
        let date = match p {
            Period::Year => w.from[..4].to_string(),
            Period::Half => format!(
                "{}.º semestre {}",
                if w.from.ends_with("01-01") { 1 } else { 2 },
                &w.from[..4]
            ),
            Period::Month => w.from[..7].to_string(),
            Period::Week => format!("{} – {}", w.from, w.last_day),
        };
        set("header_period", format!("{head} · {date}"));
        set("seal_numeral", strval(&period(p)["numeral"]).into());
        set(
            "note_days",
            format!("{} h {} min de música", mins / 60, mins % 60),
        );
        set("stat_total", mins.to_string());
        set("stat_hours", (mins / 60).to_string());
        set("stat_perday", format!("{} min", mins / days.max(1)));
        set("stat_plays", s.plays.to_string());
        set("2:kicker", "ii · tu canción del periodo".into());
        set("song_title", title.into());
        set(
            "song_artist",
            song.map(|t| t.subtitle.clone()).unwrap_or_default(),
        );
        set(
            "row_plays_value",
            song.map(|t| t.plays.to_string()).unwrap_or_default(),
        );
        set(
            "row_minutes_value",
            song.map(|t| (t.play_ms / 60000).to_string())
                .unwrap_or_default(),
        );
        set("row_first_label", "Periodo".into());
        set("row_first_value", date.clone());
        set("artist_name", who.into());
        set(
            "artist_stats",
            artist
                .map(|t| format!("{} minutos · {} reproducciones", t.play_ms / 60000, t.plays))
                .unwrap_or_default(),
        );
        set(
            "streak_note",
            format!("{} artistas distintos", s.unique_artists),
        );
        set("top_song_label", "tu canción más escuchada".into());
        set("top_song_title", title.into());
        set(
            "top_song_plays",
            song.map(|t| t.plays.to_string()).unwrap_or_default(),
        );
        for i in 1..=5 {
            let item = tops.songs.get(i - 1);
            for (key, val) in [
                ("title", item.map(name).unwrap_or("").to_string()),
                (
                    "artist",
                    item.map(|t| t.subtitle.clone()).unwrap_or_default(),
                ),
                (
                    "plays",
                    item.map(|t| t.plays.to_string()).unwrap_or_default(),
                ),
            ] {
                set(&format!("top5_{key}_{i}"), val);
            }
            if item.is_none() {
                for key in ["rank", "plays_label"] {
                    set(&format!("top5_{key}_{i}"), String::new());
                }
            }
        }
        set("cassette_title", "mimusic · cinta".into());
        set("5:kicker", "v · dos cintas".into());
        for (key, pct, m) in [
            ("cel", split.phone_pct, phone),
            ("laptop", split.laptop_pct, laptop),
        ] {
            set(&format!("cassette_pct_{key}"), format!("{pct} %"));
            set(&format!("{key}_pct"), pct.to_string());
            set(&format!("{key}_minutes"), format!("{m} minutos"));
        }
        set("bar_note", format!("TV · {} %", split.tv_pct));
        set("6:fig_note", "fig. 6 — el monocordio".into());
        set("profile_name", format!("{}\ncanciones", s.unique_songs));
        set(
            "profile_desc",
            format!(
                "Escuchaste {} artistas y {} álbumes.",
                s.unique_artists, s.unique_albums
            ),
        );
        set("row_peak_label", "Artistas".into());
        set("row_peak_value", s.unique_artists.to_string());
        set("row_repeat_label", "Álbumes".into());
        set("row_repeat_value", s.unique_albums.to_string());
        set("intro", "Tu canción favorita sumó".into());
        set(
            "stat_minutes",
            song.map(|t| (t.play_ms / 60000).to_string())
                .unwrap_or_else(|| "—".into()),
        );
        set("slip_date", title.into());
        set(
            "slip_desc",
            song.map(|t| t.subtitle.clone()).unwrap_or_default(),
        );
        set("slip_time", date.clone());
        set(
            "margin_note",
            song.map(|t| format!("{} reproducciones", t.plays))
                .unwrap_or_default(),
        );
        set("footer_note", String::new());
        set("delta", format!("{:+} min", phone - laptop));
        set("8:sheet_label", "cel frente a laptop".into());
        for (key, label, m) in [
            ("2025", "Laptop", laptop),
            ("2026", "Cel", phone),
            ("diff", "Diferencia", phone - laptop),
        ] {
            set(&format!("row_{key}_label"), label.into());
            set(&format!("row_{key}_value"), format!("{m} min"));
        }
        set("note_2025", "Laptop".into());
        set("8:footer_note", date.clone());
        set("9:title", "Tus\nartistas".into());
        set("9:kicker", "ix · artistas".into());
        set("9:fig_note", "fig. 9 — tus artistas más escuchados".into());
        for i in 1..=3 {
            let item = tops.artists.get(i - 1);
            for key in ["name", "cassette_title"] {
                set(
                    &format!("playlist_{i}_{key}"),
                    item.map(name).unwrap_or("").into(),
                );
            }
            set(
                &format!("playlist_{i}_meta"),
                item.map(|t| format!("{} repr. · {} min", t.plays, t.play_ms / 60000))
                    .unwrap_or_default(),
            );
            set(
                &format!("playlist_{i}_kicker"),
                item.map(|_| format!("artista {i}")).unwrap_or_default(),
            );
        }
        set("thanks", format!("Gracias por escuchar, {user}."));
        set("row_total_value", format!("{mins} min"));
        set("row_song_value", title.into());
        set("row_artist_value", who.into());
        set(
            "row_devices_value",
            format!("{} / {} %", split.phone_pct, split.laptop_pct),
        );
        set("row_profile_label", "Canciones".into());
        set("row_profile_value", s.unique_songs.to_string());
        set(
            "colophon",
            format!(
                "Aquí termina el lado B\nde {user}.\n{mins} minutos de música,\n{} canciones,\n{} artistas.\n{date}",
                s.unique_songs, s.unique_artists
            ),
        );
        set("user_profile_name", user.into());
        Self {
            period: p,
            user: user.into(),
            phone: split.phone_pct as f32 / 100.,
            values,
        }
    }
    pub(super) fn text(&self, slide: usize, e: &Value) -> String {
        let id = strval(&e["id"]);
        let raw = if e["binding"] == "period.rpm" {
            strval(&period(self.period)["rpm"]).to_string()
        } else {
            self.values
                .get(&format!("{}:{id}", slide + 1))
                .or_else(|| self.values.get(id))
                .map(String::as_str)
                .unwrap_or_else(|| strval(&e["text"]))
                .to_string()
        };
        let f = &e["font"];
        if f["case"] == "lowercase_smallcaps" {
            raw.to_lowercase()
        } else if f["family"] == "SourceSans3" && is_all_caps_template(strval(&e["text"])) {
            raw.to_uppercase()
        } else {
            raw
        }
    }
}
fn is_all_caps_template(s: &str) -> bool {
    let mut has_alpha = false;
    for c in s.chars() {
        if c.is_alphabetic() {
            has_alpha = true;
            if c.is_lowercase() {
                return false;
            }
        }
    }
    has_alpha
}
