//! Statistics page: period, device split, and tops from the MIMUSIC cloud.
//! The request runs on the backend runtime. The UI only reads [`Model`].

use std::sync::{Arc, Mutex};

use egui::{Color32, Rect, RichText, Sense, Ui, Vec2, pos2, vec2};

use super::widgets::{self, chip, paint_cover, pill};
use super::{App, Page};
use crate::model::{Link, Thumb, Track};
use crate::mimusic_cloud::StatsLoadError;
use crate::stats::{DeviceFilter, Loaded, Period, Query, TopItem, is_empty, minutes, share};
use crate::theme;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewKind {
    Idle,
    Loading,
    SignedOut,
    Empty,
    Ready,
    Error,
}

enum View {
    Idle,
    Loading,
    SignedOut,
    Empty { account: bool },
    Ready(Loaded),
    Error(String),
}

impl View {
    fn kind(&self) -> ViewKind {
        match self {
            Self::Idle => ViewKind::Idle,
            Self::Loading => ViewKind::Loading,
            Self::SignedOut => ViewKind::SignedOut,
            Self::Empty { .. } => ViewKind::Empty,
            Self::Ready(_) => ViewKind::Ready,
            Self::Error(_) => ViewKind::Error,
        }
    }
}

type OutcomeSlot = Arc<Mutex<Option<(u64, Result<Loaded, StatsLoadError>)>>>;

pub struct Model {
    period: Period,
    device: DeviceFilter,
    generation: u64,
    state: View,
    slot: Option<OutcomeSlot>,
}

impl Default for Model {
    fn default() -> Self {
        Self { period: Period::Week, device: DeviceFilter::All, generation: 0, state: View::Idle, slot: None }
    }
}

impl App {
    pub(super) fn stats_load(&mut self) {
        self.stats.generation = self.stats.generation.wrapping_add(1);
        let generation = self.stats.generation;
        let query = Query { period: self.stats.period, device: self.stats.device, exclude_videos: false };
        let Some(cloud) = self.mimusic.clone().filter(|c| c.signed_in()) else {
            self.stats.state = View::SignedOut;
            self.stats.slot = None;
            return;
        };
        self.stats.state = View::Loading;
        let slot = Arc::new(Mutex::new(None));
        self.stats.slot = Some(Arc::clone(&slot));
        let backend = self.backend.clone();
        self.backend.spawn(async move {
            let outcome = cloud.load_stats(query).await;
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some((generation, outcome));
            backend.wake();
        });
    }

    pub(super) fn stats_poll(&mut self) {
        let Some(slot) = &self.stats.slot else { return };
        let ready = slot.lock().unwrap_or_else(|e| e.into_inner()).take();
        let Some((generation, outcome)) = ready else { return };
        if generation != self.stats.generation {
            return;
        }
        self.stats.slot = None;
        self.stats.state = match outcome {
            Err(StatsLoadError::SignedOut) => View::SignedOut,
            Err(StatsLoadError::Failed(message)) => View::Error(message),
            Ok(loaded) if is_empty(&loaded.summary) && loaded.summary.by_device.is_empty() => View::Empty { account: loaded.account_empty },
            Ok(loaded) => View::Ready(loaded),
        };
    }
}

pub(super) fn page(app: &mut App, ui: &mut Ui) {
    super::pages::page_title(ui, crate::tr!("nav-stats"));
    ui.horizontal(|ui| {
        if chip(ui, crate::tr!("nav-stats"), !app.recaps.active).clicked() && app.recaps.active {
            app.recaps = super::recaps::Hub::default();
            app.stats_load();
        }
        if chip(ui, crate::tr!("recaps-hub"), app.recaps.active).clicked() && !app.recaps.active {
            app.recaps.active = true;
            super::recaps::load(app);
        }
    });
    ui.add_space(12.0);
    if app.recaps.active {
        super::recaps::page(app, ui);
        return;
    }
    app.stats_poll();
    if matches!(app.stats.state.kind(), ViewKind::Idle | ViewKind::SignedOut) && app.mimusic.as_ref().is_some_and(|c| c.signed_in()) {
        app.stats_load();
    }
    ui.add_space(8.0);
    period_row(app, ui);
    ui.add_space(8.0);
    device_row(app, ui);
    ui.add_space(16.0);
    let draw = match &app.stats.state {
        View::Idle | View::Loading => Draw::Loading,
        View::SignedOut => Draw::SignedOut,
        View::Empty { account } => Draw::Empty(*account),
        View::Error(message) => Draw::Error(message.clone()),
        View::Ready(loaded) => Draw::Ready(loaded.clone()),
    };
    match draw {
        Draw::Loading => {
            ui.horizontal(|ui| {
                widgets::loader(ui);
                ui.label(RichText::new(crate::tr!("stats-loading")).color(theme::text_dim()));
            });
        }
        Draw::SignedOut => note(ui, crate::tr!("stats-signed-out")),
        Draw::Empty(account) => note(ui, if account { crate::tr!("stats-empty-account") } else { crate::tr!("stats-empty") }),
        Draw::Error(message) => {
            let line = crate::tr!("stats-error", error = message.as_str());
            note(ui, &line);
            if pill(ui, crate::tr!("stats-retry"), None, true).clicked() {
                app.stats_load();
            }
        }
        Draw::Ready(loaded) => body(app, ui, &loaded),
    }
}

enum Draw {
    Loading,
    SignedOut,
    Empty(bool),
    Error(String),
    Ready(Loaded),
}

fn period_row(app: &mut App, ui: &mut Ui) {
    let current = app.stats.period;
    ui.horizontal_wrapped(|ui| {
        for (period, label) in [
            (Period::Week, crate::tr!("stats-week")),
            (Period::Month, crate::tr!("stats-month")),
            (Period::Half, crate::tr!("stats-half")),
            (Period::Year, crate::tr!("stats-year")),
        ] {
            if chip(ui, label, current == period).clicked() && current != period {
                app.stats.period = period;
                app.stats_load();
            }
        }
    });
}

fn device_row(app: &mut App, ui: &mut Ui) {
    let current = app.stats.device;
    ui.horizontal_wrapped(|ui| {
        for (device, label) in [
            (DeviceFilter::All, crate::tr!("stats-all")),
            (DeviceFilter::Phone, crate::tr!("stats-phone")),
            (DeviceFilter::Laptop, crate::tr!("stats-laptop")),
        ] {
            if chip(ui, label, current == device).clicked() && current != device {
                app.stats.device = device;
                app.stats_load();
            }
        }
    });
}

fn note(ui: &mut Ui, text: &str) {
    widgets::note(ui, text, theme::semibold(15.0), theme::text_dim());
}

fn body(app: &mut App, ui: &mut Ui, loaded: &Loaded) {
    let mins = minutes(loaded.summary.total_ms).to_string();
    let songs = loaded.summary.unique_songs.to_string();
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(crate::tr!("stats-minutes", n = mins.as_str())).font(theme::bold(28.0)).color(theme::text()))
            .on_hover_text(format!("{} ms", loaded.summary.total_ms));
        ui.add_space(18.0);
        ui.label(RichText::new(crate::tr!("stats-unique-songs", n = songs.as_str())).font(theme::semibold(16.0)).color(theme::text_dim()));
    });
    ui.add_space(10.0);
    let split = share(&loaded.summary);
    ui.horizontal_wrapped(|ui| {
        share_bit(ui, crate::tr!("stats-phone"), split.phone_pct);
        ui.add_space(14.0);
        share_bit(ui, crate::tr!("stats-laptop"), split.laptop_pct);
        ui.add_space(14.0);
        share_bit(ui, crate::tr!("stats-tv"), split.tv_pct);
    });
    ui.add_space(18.0);
    if ui.available_width() >= 760.0 {
        ui.columns(2, |cols| {
            ranking(&mut cols[0], app, crate::tr!("stats-top-songs"), &loaded.songs, true);
            ranking(&mut cols[1], app, crate::tr!("stats-top-artists"), &loaded.artists, false);
        });
    } else {
        ranking(ui, app, crate::tr!("stats-top-songs"), &loaded.songs, true);
        ui.add_space(12.0);
        ranking(ui, app, crate::tr!("stats-top-artists"), &loaded.artists, false);
    }
}

fn share_bit(ui: &mut Ui, name: &str, pct: i32) {
    let pct = pct.to_string();
    ui.label(RichText::new(format!("{pct}%")).font(theme::bold(18.0)).color(theme::text()));
    ui.label(RichText::new(name).font(theme::semibold(14.0)).color(theme::text_dim()));
}

fn ranking(ui: &mut Ui, app: &mut App, title: &str, items: &[TopItem], songs: bool) {
    ui.label(RichText::new(title).font(theme::semibold(18.0)).color(theme::text()));
    ui.add_space(6.0);
    if items.is_empty() {
        ui.label(RichText::new(crate::tr!("stats-top-empty")).color(theme::text_dim()));
        return;
    }
    let mut play = None;
    let mut open_artist = None;
    for (i, item) in items.iter().enumerate() {
        ui.push_id(i, |ui| {
            if let Some(action) = row(ui, item, songs) {
                match action {
                    RowAction::Play => play = Some(item.clone()),
                    RowAction::Artist => open_artist = Some(item.key.clone()),
                }
            }
        });
    }
    if let Some(item) = play {
        app.play_linked(track_from(&item));
    }
    if let Some(id) = open_artist {
        app.go(Page::Artist(id));
    }
}

enum RowAction {
    Play,
    Artist,
}

fn row(ui: &mut Ui, item: &TopItem, song: bool) -> Option<RowAction> {
    let artist = !song && item.key.starts_with("UC") && item.key.len() >= 10;
    let sense = if song || artist { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), sense);
    let resp = if song || artist { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
    if h > 0.0 && (song || artist) {
        ui.painter().rect_filled(rect, 8.0, theme::glass(0.06 * h));
    }
    let cover = Rect::from_min_size(pos2(rect.left() + 4.0, rect.center().y - 22.0), Vec2::splat(44.0));
    let thumbs: Vec<Thumb> = item.thumbnail_url.clone().map(|url| vec![Thumb { url, width: 0, height: 0 }]).unwrap_or_default();
    paint_cover(ui, cover, &thumbs, if song { 6.0 } else { 22.0 }, 1.0);
    let mins = minutes(item.play_ms).to_string();
    let right = crate::tr!("stats-minutes", n = mins.as_str());
    let right_galley = ui.painter().layout_no_wrap(right, theme::semibold(13.0), Color32::PLACEHOLDER);
    let text_x = cover.right() + 12.0;
    let text_w = (rect.right() - 8.0 - right_galley.size().x - 12.0 - text_x).max(20.0);
    let title = if item.title.is_empty() { item.key.as_str() } else { item.title.as_str() };
    let title_g = widgets::galley_based(ui, title, theme::semibold(14.5), Color32::PLACEHOLDER, text_w, widgets::ui_base());
    ui.painter().galley(pos2(text_x, rect.center().y - title_g.size().y - 1.0), title_g, theme::text());
    if !item.subtitle.is_empty() {
        let sub = widgets::galley_based(ui, &item.subtitle, theme::semibold(12.5), Color32::PLACEHOLDER, text_w, widgets::ui_base());
        ui.painter().galley(pos2(text_x, rect.center().y + 1.0), sub, theme::text_dim());
    }
    ui.painter().galley(pos2(rect.right() - 8.0 - right_galley.size().x, rect.center().y - right_galley.size().y / 2.0), right_galley, theme::text_dim());
    if resp.clicked() {
        if song { Some(RowAction::Play) } else if artist { Some(RowAction::Artist) } else { None }
    } else {
        None
    }
}

fn track_from(item: &TopItem) -> Track {
    let title = if item.title.is_empty() { item.key.clone() } else { item.title.clone() };
    let artists = if item.subtitle.is_empty() { Vec::new() } else { vec![Link { name: item.subtitle.clone(), id: None }] };
    let thumbs = item.thumbnail_url.clone().map(|url| vec![Thumb { url, width: 0, height: 0 }]).unwrap_or_default();
    Track { id: item.key.clone(), title, artists, thumbs, ..Default::default() }
}
