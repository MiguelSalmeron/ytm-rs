use super::{
    App, Page,
    widgets::{chip, loader, pill},
};
use crate::{
    mimusic_cloud::StatsLoadError,
    recaps::{Entry, Tops},
    stats::{Period, TopItem, share},
    theme,
};
use egui::{Color32, Key, RichText, Ui, vec2};
use std::sync::mpsc::{self, Receiver};

pub(crate) mod codex;
#[cfg(debug_assertions)]
use crate::recaps::demo;

type ResultMsg<T> = Result<T, StatsLoadError>;

#[derive(Default)]
pub(super) struct Hub {
    pub active: bool,
    account: Option<String>,
    entries: Vec<Entry>,
    archive: Option<Receiver<ResultMsg<Option<Entry>>>>,
    opening: Option<(usize, Receiver<ResultMsg<Tops>>)>,
    story: Option<Story>,
    error: Option<StatsLoadError>,
    preview: bool,
}

struct Story {
    index: usize,
    tops: Tops,
    slide: usize,
    previous: Option<usize>,
    photos: codex::Photos,
    data: Option<codex::Data>,
    auto: bool,
    since: f64,
    started: f64,
    entering: bool,
}

impl Story {
    fn new(index: usize, tops: Tops) -> Self {
        Self {
            index,
            previous: None,
            photos: Default::default(),
            data: None,
            tops,
            slide: 0,
            auto: false,
            since: 0.0,
            started: 0.0,
            entering: true,
        }
    }
}

fn account(app: &App) -> Option<String> {
    app.mimusic.as_ref()?.recap_account()
}

pub(super) fn load(app: &mut App) {
    #[cfg(not(debug_assertions))]
    let preview = false;
    #[cfg(debug_assertions)]
    let preview = super::dev_var("YTM_RECAP_DEMO") == Some("1");
    app.recaps = Hub {
        active: true,
        account: account(app),
        preview,
        ..Default::default()
    };
    #[cfg(debug_assertions)]
    if preview {
        app.recaps.entries = demo().0;
        return;
    }
    let Some(cloud) = app.mimusic.clone().filter(|c| c.signed_in()) else {
        app.recaps.error = Some(StatsLoadError::SignedOut);
        return;
    };
    let (tx, rx) = mpsc::channel();
    app.recaps.archive = Some(rx);
    let backend = app.backend.clone();
    app.backend.spawn(async move {
        let result = cloud
            .recap_archive(|entry| {
                let sent = tx.send(Ok(entry)).is_ok();
                backend.wake();
                sent
            })
            .await;
        if let Err(e) = result {
            let _ = tx.send(Err(e));
        }
        drop(tx);
        backend.wake();
    });
}

fn open(app: &mut App, index: usize) {
    #[cfg(debug_assertions)]
    if app.recaps.preview {
        app.recaps.story = Some(Story::new(index, demo().1));
        return;
    }
    let Some(cloud) = app.mimusic.clone() else {
        return;
    };
    let window = app.recaps.entries[index].window.clone();
    let (tx, rx) = mpsc::channel();
    app.recaps.opening = Some((index, rx));
    let backend = app.backend.clone();
    app.backend.spawn(async move {
        let _ = tx.send(cloud.recap_tops(&window).await);
        backend.wake();
    });
}

impl Hub {
    fn poll(&mut self) {
        while let Some(rx) = &self.archive {
            match rx.try_recv() {
                Ok(Ok(Some(entry))) => self.entries.push(entry),
                Ok(Ok(None)) => (),
                Ok(Err(e)) => self.error = Some(e),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => self.archive = None,
            }
        }
        if let Some((index, rx)) = &self.opening
            && let Ok(result) = rx.try_recv()
        {
            match result {
                Ok(tops) => self.story = Some(Story::new(*index, tops)),
                Err(e) => self.error = Some(e),
            }
            self.opening = None;
        }
    }
}

fn period(entry: &Entry) -> String {
    let w = &entry.window;
    let start = &w.from;
    match w.period {
        Period::Week => format!("{} · {} – {}", tr!("stats-week"), start, w.last_day),
        Period::Month => format!("{} · {}", tr!("stats-month"), &start[..7]),
        Period::Half => format!(
            "{} · {} · {}",
            tr!("recaps-wrapped"),
            &start[..4],
            if start.ends_with("01-01") {
                tr!("recaps-first")
            } else {
                tr!("recaps-second")
            }
        ),
        Period::Year => format!("{} · {}", tr!("recaps-wrapped"), &start[..4]),
    }
}

fn totals(e: &Entry) -> String {
    let mins = (e.summary.total_ms / 60_000).to_string();
    let count = e.summary.unique_songs.to_string();
    format!(
        "{}  ·  {}",
        tr!("stats-minutes", n = mins.as_str()),
        tr!("stats-unique-songs", n = count.as_str())
    )
}

pub(super) fn page(app: &mut App, ui: &mut Ui) {
    if !app.recaps.preview && app.recaps.account != account(app) {
        load(app);
    }
    let hub = &mut app.recaps;
    hub.poll();
    if hub.preview {
        ui.label(tr!("recaps-demo"));
    }
    if let Some(e) = &hub.error {
        match e {
            StatsLoadError::SignedOut => {
                ui.label(tr!("stats-signed-out"));
                return;
            }
            StatsLoadError::Failed(message) => {
                ui.label(tr!("stats-error", error = message.as_str()));
                if pill(ui, tr!("stats-retry"), None, true).clicked() {
                    load(app);
                    return;
                }
            }
        }
    } else if hub.archive.is_some() || hub.opening.is_some() {
        ui.horizontal(|ui| {
            loader(ui);
            ui.label(tr!("stats-loading"));
        });
    } else if hub.entries.is_empty() {
        ui.label(tr!("recaps-empty"));
    }
    let mut selected = None;
    let mut first = None;
    for wrapped in [true, false] {
        let mut header = false;
        for (i, entry) in hub.entries.iter().enumerate() {
            if matches!(entry.window.period, Period::Half | Period::Year) != wrapped {
                continue;
            }
            first.get_or_insert(i);
            if !header {
                ui.add_space(14.0);
                ui.heading(if wrapped {
                    tr!("recaps-wrapped")
                } else {
                    tr!("recaps-hub")
                });
                ui.add_space(6.0);
                header = true;
            }
            egui::Frame::new()
                .fill(theme::surface_fill())
                .inner_margin(14)
                .corner_radius(14)
                .show(ui, |ui| {
                    let width = ui.available_width();
                    let label_width =
                        (width - super::widgets::pill_width(ui, tr!("recaps-open"), None) - 20.0)
                            .max(140.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(label_width);
                            ui.label(RichText::new(period(entry)).font(theme::bold(17.0)));
                            ui.label(RichText::new(totals(entry)).color(theme::text_dim()));
                        });
                        if pill(ui, tr!("recaps-open"), None, wrapped).clicked() {
                            selected = Some(i);
                        }
                    });
                });
            ui.add_space(6.0);
        }
    }
    if selected.is_none() && ui.input(|i| i.key_pressed(Key::Enter)) {
        selected = first;
    }
    if let Some(i) = selected {
        ui.ctx().request_repaint();
        open(app, i);
    }
}

fn name(item: &TopItem) -> &str {
    if item.title.is_empty() {
        &item.key
    } else {
        &item.title
    }
}

pub(super) fn overlay(app: &mut App, ui: &mut Ui) -> bool {
    #[cfg(debug_assertions)]
    if super::dev_var("YTM_RECAP_DEMO") == Some("1") && ui.ctx().cumulative_pass_nr() == 0 {
        app.page = Page::Stats;
        load(app);
        if let Some(index) = app
            .recaps
            .entries
            .iter()
            .position(|e| e.window.period == Period::Year)
        {
            open(app, index);
        }
    }
    if app.recaps.active && !matches!(app.page, Page::Stats) {
        app.recaps = Hub::default();
    }
    if app.recaps.story.is_none() {
        return false;
    }
    if !app.recaps.preview && app.recaps.account != account(app) {
        app.recaps = Hub::default();
        return false;
    }
    let hub = &mut app.recaps;
    let Some(story) = &mut hub.story else {
        return false;
    };
    let entry = &hub.entries[story.index];
    let now = ui.input(|i| i.time);
    if story.entering {
        story.entering = false;
        story.since = now;
        story.started = now;
    }
    let elapsed = if theme::anim_off() {
        f32::INFINITY
    } else {
        (now - story.started) as f32 * 1000. * theme::anim_speed()
    };
    let mut close = ui.input(|i| i.key_pressed(Key::Escape));
    let mut back = ui.input(|i| i.key_pressed(Key::ArrowLeft));
    let mut next = ui.input(|i| i.key_pressed(Key::ArrowRight));
    let mut export = false;
    ui.horizontal_wrapped(|ui| {
        back |= pill(ui, tr!("recaps-back"), None, false).clicked();
        next |= pill(ui, tr!("recaps-next"), None, true).clicked();
        if chip(ui, tr!("recaps-auto"), story.auto).clicked() {
            story.auto = !story.auto;
            story.since = now;
        }
        export |= pill(ui, tr!("recaps-export"), None, false).clicked();
        close |= pill(ui, tr!("recaps-close"), None, false).clicked();
        if let Some(result) = story.photos.status() {
            ui.label(result);
        }
    });
    let area = ui.available_rect_before_wrap();
    let user = app
        .account_name
        .as_deref()
        .filter(|n| !n.is_empty())
        .unwrap_or("MIMUSIC");
    let data = story
        .data
        .get_or_insert_with(|| codex::Data::new(entry, &story.tops, user));
    story.photos.load(
        ui.ctx(),
        &story.tops,
        app.account_avatar.as_deref(),
        story.slide,
    );
    let response = ui.allocate_rect(area, egui::Sense::click());
    let clicked = response
        .interact_pointer_pos()
        .filter(|_| response.clicked());
    let painter = ui.painter_at(area);
    let mut active = false;
    let mut draw = |slide, ms, shift, opacity| {
        let mut p = painter.clone();
        p.multiply_opacity(opacity);
        let mut scene = codex::Scene::new(data, &story.photos, slide, false);
        let share = scene.paint(&p, area.translate(vec2(shift, 0.)), ms);
        active |= scene.active;
        share
    };
    let save = draw(story.slide, elapsed, 0., 1.);
    if let Some(old) = story.previous {
        let t = codex::turn(old, elapsed);
        if t < 1. {
            draw(old, f32::INFINITY, -area.width() * t, 1. - t);
            active = true;
        } else {
            story.previous = None;
        }
    }
    if active {
        ui.ctx().request_repaint();
    }
    if let Some(pos) = clicked {
        if save.expand(5.).contains(pos) {
            export = true;
        } else {
            back |= pos.x < area.center().x;
            next |= pos.x >= area.center().x;
        }
    }
    if export {
        story.photos.export(ui.ctx(), data.clone(), story.slide);
    }
    let step = area.width() / codex::COUNT as f32;
    for i in 0..codex::COUNT {
        let r = egui::Rect::from_min_size(
            area.min + vec2(step * i as f32 + 2., 3.),
            vec2((step - 4.).max(1.), 4.),
        );
        painter.rect_filled(r, 2, Color32::from_black_alpha(45));
        if i <= story.slide {
            let pct = if story.auto && i == story.slide {
                ((now - story.since) / 7.).clamp(0., 1.) as f32
            } else {
                1.
            };
            painter.rect_filled(
                egui::Rect::from_min_size(r.min, r.size() * vec2(pct, 1.)),
                2,
                codex::accent(entry.window.period),
            );
        }
    }
    if story.auto {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(100));
        next |= now - story.since >= 7.0;
    }
    if back && story.slide > 0 {
        story.previous = None;
        story.slide -= 1;
        story.entering = true;
    } else if next {
        if story.slide + 1 == codex::COUNT {
            close = true;
        } else {
            story.previous = Some(story.slide);
            story.slide += 1;
            story.entering = true;
        }
    }
    if close || story.entering {
        ui.ctx().request_repaint();
    }
    if close {
        hub.story = None;
    }
    true
}
