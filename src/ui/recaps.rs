use super::{
    App, Page, dev_var,
    widgets::{chip, loader, pill},
};
use crate::{
    mimusic_cloud::StatsLoadError,
    recaps::{Card, Entry, Tops, demo},
    stats::{Period, TopItem, share},
    theme,
};
use egui::{Color32, Key, RichText, Ui, vec2};
use std::sync::mpsc::{self, Receiver};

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
    cards: Vec<Card>,
    auto: bool,
    since: f64,
    started: f64,
    entering: bool,
}

impl Story {
    fn new(index: usize, tops: Tops, period: Period) -> Self {
        Self {
            index,
            cards: tops.cards(period),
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
    let preview = cfg!(debug_assertions) && dev_var("YTM_RECAP_DEMO") == Some("1");
    app.recaps = Hub {
        active: true,
        account: account(app),
        preview,
        ..Default::default()
    };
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
    if app.recaps.preview {
        app.recaps.story = Some(Story::new(index, demo().1, app.recaps.entries[index].window.period));
        return;
    }
    let Some(cloud) = app.mimusic.clone() else { return };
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
                Ok(tops) => self.story = Some(Story::new(*index, tops, self.entries[*index].window.period)),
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
                ui.heading(if wrapped { tr!("recaps-wrapped") } else { tr!("recaps-hub") });
                ui.add_space(6.0);
                header = true;
            }
            egui::Frame::new()
                .fill(theme::surface_fill())
                .inner_margin(14)
                .corner_radius(14)
                .show(ui, |ui| {
                    let width = ui.available_width();
                    let label_width = (width - super::widgets::pill_width(ui, tr!("recaps-open"), None) - 20.0).max(140.0);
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
    if item.title.is_empty() { &item.key } else { &item.title }
}

fn content(entry: &Entry, story: &Story) -> (&'static str, Vec<String>) {
    let s = &entry.summary;
    let tops = &story.tops;
    let top = |items: &[TopItem]| {
        items
            .first()
            .map(|t| vec![name(t).to_owned()])
            .unwrap_or_else(|| vec![tr!("stats-top-empty").into()])
    };
    match story.cards[story.slide] {
        Card::Welcome => (tr!("recaps-welcome"), vec![period(entry)]),
        Card::Minutes => (
            tr!("recaps-time"),
            vec![tr!("stats-minutes", n = (s.total_ms / 60_000).to_string().as_str())],
        ),
        Card::Song => (tr!("recaps-song"), top(&tops.songs)),
        Card::Artist => (tr!("recaps-artist"), top(&tops.artists)),
        card @ (Card::Songs | Card::Artists) => {
            let (heading, items) = if card == Card::Artists {
                (tr!("recaps-five-artists"), &tops.artists)
            } else {
                (tr!("recaps-five"), &tops.songs)
            };
            let mut lines: Vec<_> = items
                .iter()
                .take(5)
                .enumerate()
                .map(|(i, t)| format!("{:02}   {}", i + 1, name(t)))
                .collect();
            if lines.is_empty() {
                lines.push(tr!("stats-top-empty").into());
            }
            (heading, lines)
        }
        Card::Devices => {
            let split = share(s);
            let mut lines = vec![
                format!("{}   {}%", tr!("stats-phone"), split.phone_pct),
                format!("{}   {}%", tr!("stats-laptop"), split.laptop_pct),
            ];
            if split.tv_pct > 0 {
                lines.push(format!("{}   {}%", tr!("stats-tv"), split.tv_pct));
            }
            (tr!("recaps-devices"), lines)
        }
        Card::Closing => (tr!("recaps-end"), vec![totals(entry)]),
    }
}

pub(super) fn overlay(app: &mut App, ui: &mut Ui) -> bool {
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
    let Some(story) = &mut hub.story else { return false };
    let entry = &hub.entries[story.index];
    let now = ui.input(|i| i.time);
    if story.entering {
        story.entering = false;
        story.since = now;
        story.started = now;
    }
    let elapsed = (now - story.started) as f32;
    let progress = (elapsed / (0.32 * theme::speed()).max(0.001)).clamp(0.0, 1.0);
    let fade = egui::emath::easing::quadratic_out(progress);
    if progress < 1.0 {
        ui.ctx().request_repaint();
    }
    let mut close = ui.input(|i| i.key_pressed(Key::Escape));
    let mut back = ui.input(|i| i.key_pressed(Key::ArrowLeft));
    let mut next = ui.input(|i| i.key_pressed(Key::ArrowRight));
    let rect = ui.max_rect();
    let ink = if theme::light() {
        Color32::from_rgb(255, 246, 236)
    } else {
        Color32::from_rgb(22, 17, 30)
    };
    let accent = if theme::light() {
        Color32::from_rgb(153, 56, 22)
    } else {
        [
            Color32::from_rgb(255, 137, 70),
            Color32::from_rgb(255, 185, 106),
            Color32::from_rgb(254, 129, 158),
        ][story.slide % 3]
    };
    let p = ui.painter();
    p.rect_filled(rect, 0, ink);
    let radius = rect.width().min(rect.height()) * 0.42;
    for center in [rect.left_bottom(), rect.right_top()] {
        for n in 1..=10 {
            p.circle_stroke(center, radius * n as f32 / 10.0, egui::Stroke::new(2.0, accent.gamma_multiply(0.22)));
        }
    }
    let pad = rect.width() * 0.055;
    for i in 0..story.cards.len() {
        let step = (rect.width() - 2.0 * pad) / story.cards.len() as f32;
        p.rect_filled(
            egui::Rect::from_min_size(rect.min + vec2(pad + step * i as f32, 18.0), vec2(step - 4.0, 4.0)),
            2,
            if i <= story.slide { accent } else { Color32::from_gray(70) },
        );
    }
    ui.add_space(36.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(period(entry)).color(theme::text()).font(theme::semibold(16.0)));
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.add_space(pad);
            back |= pill(ui, tr!("recaps-back"), None, false).clicked();
            next |= pill(ui, tr!("recaps-next"), None, true).clicked();
            if chip(ui, tr!("recaps-auto"), story.auto).clicked() {
                story.auto = !story.auto;
                story.since = now;
            }
            close |= pill(ui, tr!("recaps-close"), None, false).clicked();
        });
        let area = ui.available_rect_before_wrap();
        let (heading, lines) = content(entry, story);
        let featured = match story.cards[story.slide] {
            Card::Song => story.tops.songs.first(),
            Card::Artist => story.tops.artists.first(),
            _ => None,
        };
        let cover = featured.and_then(|item| item.thumbnail_url.as_ref()).filter(|_| area.height() > 320.0);
        let side = if cover.is_some() { (area.height() * 0.32).min(210.0) } else { 0.0 };
        let size = ((area.height() - side) / (lines.len() as f32 + 3.0) * 0.55)
            .clamp(16.0, if lines.len() == 1 { 74.0 } else { 38.0 })
            .min((area.width() / 13.0).max(16.0));
        ui.set_opacity(0.35 + fade * 0.65);
        ui.add_space(((area.height() - side - size * 1.5 * lines.len() as f32 - 85.0) * 0.45).max(0.0) + 22.0 * (1.0 - fade));
        ui.label(RichText::new(heading).font(theme::bold(24.0)).color(accent));
        ui.add_space(16.0);
        if let Some(url) = cover {
            let thumb = crate::model::Thumb {
                url: url.clone(),
                width: 0,
                height: 0,
            };
            let (bounds, _) = ui.allocate_exact_size(vec2(side, side), egui::Sense::hover());
            super::widgets::paint_cover(ui, bounds, &[thumb], 18.0, 1.0);
            ui.add_space(12.0);
        }
        for line in lines {
            let width = ui.painter().layout_no_wrap(line.clone(), theme::bold(size), theme::text()).size().x;
            let fitted = (size * (area.width() * 0.86 / width.max(1.0)).min(1.0)).max(15.0);
            ui.add(egui::Label::new(RichText::new(line).font(theme::bold(fitted)).color(theme::text())).truncate());
        }
        if let Some(item) = featured {
            let mins = (item.play_ms / 60_000).to_string();
            let detail = tr!("stats-minutes", n = mins.as_str());
            let text = if story.cards[story.slide] == Card::Song && !item.subtitle.is_empty() {
                format!("{}  ·  {}", item.subtitle, detail)
            } else {
                detail
            };
            ui.label(RichText::new(text).font(theme::semibold(17.0)).color(theme::text_dim()));
        }
        if let Some(pos) = ui.input(|i| i.pointer.interact_pos().filter(|_| i.pointer.primary_clicked()))
            && area.contains(pos)
        {
            back |= pos.x < area.center().x;
            next |= pos.x >= area.center().x;
        }
    });
    if story.auto {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        next |= now - story.since >= 7.0;
    }
    if back && story.slide > 0 {
        story.slide -= 1;
        story.entering = true;
    } else if next {
        if story.slide + 1 == story.cards.len() {
            close = true;
        } else {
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
