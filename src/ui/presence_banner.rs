//! Floating dock-minimal capsule for MIMUSIC live/recent presence on another device.
//!
//! Pure 2D egui drawing (no blur, no glow, no soft shadows) floating centred above the
//! playback bar so it never collides with regular toasts.

use std::time::Duration;

use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{Align2, Color32, CornerRadius, Id, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use super::widgets::{self, named};
use super::{App, pace};
use crate::mimusic_cloud::DevicePresence;
use crate::model::Thumb;
use crate::preset::Weight;
use crate::theme::{self, icon};

const CAPSULE_H: f32 = 52.0;
const CAPSULE_R: f32 = CAPSULE_H / 2.0;
const PAD_LEFT: f32 = 16.0;
const PAD_RIGHT: f32 = 6.0;
const GAP: f32 = 10.0;

const DEVICE_BOX: f32 = 24.0;
const DEVICE_ICON: f32 = 18.0;
const BADGE_SIZE: f32 = 15.0;
const BADGE_OFFSET_X: f32 = 6.0;
const BADGE_OFFSET_Y: f32 = 4.0;
const BADGE_BORDER: f32 = 1.5;

const SEP_W: f32 = 1.0;
const SEP_H: f32 = 22.0;

const COVER_SIZE: f32 = 32.0;
const COVER_GAP: f32 = 8.0;
const TRACK_TEXT_MAX_W: f32 = 280.0;
const TRACK_TEXT_MIN_W: f32 = 64.0;

const BTN_H: f32 = 32.0;
const BTN_PAD_X: f32 = 12.0;
const BTN_R: f32 = 16.0;

const CLOSE_ICON: f32 = 15.0;
const CLOSE_HIT: f32 = 30.0;
const CLOSE_GAP: f32 = 4.0;

const BAR_GAP: f32 = 14.0;
const SCREEN_MARGIN_X: f32 = 16.0;
const SLIDE_PX: f32 = 10.0;
const FADE_SECS: f32 = 0.22;

const BG: Color32 = Color32::from_rgb(0x1C, 0x1C, 0x21);
const BORDER: Color32 = Color32::from_rgb(0x30, 0x30, 0x36);
const SEPARATOR: Color32 = Color32::from_rgb(0x34, 0x34, 0x3B);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xF5, 0xF5, 0xF7);
const TEXT_STATUS: Color32 = Color32::from_rgb(0xD4, 0xD4, 0xD8);
const TEXT_MUTED: Color32 = Color32::from_rgb(0xA1, 0xA1, 0xAA);
const BADGE_LIVE_BG: Color32 = Color32::from_rgb(0x2A, 0x21, 0x18);
const BADGE_LIVE_EQ: Color32 = Color32::from_rgb(0xE0, 0x8A, 0x1E);
const BADGE_RECENT_BG: Color32 = Color32::from_rgb(0x2A, 0x2A, 0x30);
const BTN_BORDER: Color32 = Color32::from_rgb(0x4A, 0x4A, 0x52);
const BTN_HOVER_BG: Color32 = Color32::from_rgb(0x2A, 0x2A, 0x32);
const BTN_HOVER_BORDER: Color32 = Color32::from_rgb(0x63, 0x63, 0x6E);
const COVER_FALLBACK_BG: Color32 = Color32::from_rgb(0x28, 0x28, 0x30);
const SHORT_SHADOW: Color32 = Color32::from_black_alpha(96);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeviceKind {
    Phone,
    Laptop,
}

fn device_kind(label: &str) -> DeviceKind {
    match label {
        "Cel" | "phone" | "tv" => DeviceKind::Phone,
        _ => DeviceKind::Laptop,
    }
}

fn cached_card_id() -> Id {
    Id::unique("mimusic-presence-capsule-card")
}

fn allowed(page: &super::Page, recap: bool, fullscreen: bool, now_playing: bool, settings: bool, hidden: bool) -> bool {
    use super::Page;
    !recap && !fullscreen && !now_playing && !settings && !hidden &&
        matches!(page, Page::Home | Page::Explore | Page::Mood(_) | Page::Library(_) | Page::Search(_) |
            Page::Album(_) | Page::Artist(_) | Page::Playlist(_) | Page::Stats)
}

fn visible(app: &App) -> bool {
    allowed(&app.page, app.recaps.active && matches!(app.page, super::Page::Stats),
        app.fullscreen, app.np_open, app.settings_open, app.window_hidden)
}

pub(super) fn clear(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        d.remove_temp::<Option<DevicePresence>>(cached_card_id());
        d.remove_temp::<f32>(Id::unique("mimusic-presence-capsule-last-t"));
    });
}

/// Height reserved above the player bar while the capsule is visible (for lifting regular toasts).
pub(super) fn occupied_height(app: &App, ctx: &egui::Context) -> f32 {
    if !visible(app) { return 0.0; }
    let want = app.mimusic_presence_active && app.mimusic_presence_card.is_some();
    let vis = if theme::anim_off() {
        if want { 1.0 } else { 0.0 }
    } else {
        ctx.memory(|m| {
            m.data
                .get_temp::<f32>(Id::unique("mimusic-presence-capsule-last-t"))
                .unwrap_or(if want { 1.0 } else { 0.0 })
        })
    };
    if vis > 0.01 {
        (CAPSULE_H + 10.0) * vis
    } else {
        0.0
    }
}

/// Draw the floating presence capsule above the playback bar, if active or fading out.
pub(super) fn show(app: &mut App, ctx: &egui::Context, now: f64) {
    if !visible(app) { return; }
    let active = app.mimusic_presence_active && app.mimusic_presence_card.is_some();
    if let Some(card) = app.mimusic_presence_card.clone() {
        ctx.data_mut(|d| d.insert_temp(cached_card_id(), Some(card)));
    }

    let anim_off = theme::anim_off();
    let t = if anim_off {
        if active { 1.0 } else { 0.0 }
    } else {
        theme::anim_bool_soft(ctx, "mimusic-presence-capsule-vis", active, FADE_SECS)
            .clamp(0.0, 1.0)
    };
    ctx.data_mut(|d| d.insert_temp(Id::unique("mimusic-presence-capsule-last-t"), t));

    if t <= 0.001 {
        if !active {
            ctx.data_mut(|d| d.remove_temp::<Option<DevicePresence>>(cached_card_id()));
        }
        return;
    }

    let Some(card) = app.mimusic_presence_card.clone().or_else(|| {
        ctx.data(|d| d.get_temp::<Option<DevicePresence>>(cached_card_id()))
            .flatten()
    }) else {
        return;
    };

    let remaining = App::mimusic_presence_remaining(&card);
    let live = remaining.is_some();
    let kind = device_kind(&card.device_label);
    let device_name = match kind {
        DeviceKind::Phone => crate::tr!("mimusic-device-phone"),
        DeviceKind::Laptop => crate::tr!("mimusic-device-laptop"),
    };
    let status = if live {
        crate::tr!("mimusic-presence-live", device = device_name)
    } else {
        crate::tr!("mimusic-presence-paused", device = device_name)
    };
    let title = card
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("—");
    let artist = card
        .artist
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let listen_label = crate::tr!("mimusic-presence-listen");
    let dismiss_label = crate::tr!("mimusic-presence-dismiss");

    let thumb = resolve_cover_thumb(app, card.video_id.as_deref());

    let screen = ctx.content_rect();
    let bar_h = app.bar_height();
    let slide = if anim_off { 0.0 } else { SLIDE_PX * (1.0 - t) };
    let anchor = pos2(screen.center().x, screen.bottom() - bar_h - BAR_GAP + slide);
    let max_capsule_w = (screen.width() - SCREEN_MARGIN_X * 2.0).max(240.0);

    let mut listen_clicked = false;
    let mut dismiss_clicked = false;

    egui::Area::new(Id::unique("mimusic-presence-capsule"))
        .order(egui::Order::Middle)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(anchor)
        .interactable(active)
        .show(ctx, |ui| {
            ui.set_opacity(t);

            let status_galley = ui.painter().layout_no_wrap(
                status.clone(),
                theme::weighted(Weight::Medium, 12.5),
                TEXT_STATUS,
            );
            let btn_galley = ui.painter().layout_no_wrap(
                listen_label.to_owned(),
                theme::semibold(12.5),
                TEXT_PRIMARY,
            );
            let btn_w = (btn_galley.size().x + BTN_PAD_X * 2.0).ceil();

            let layout = compute_layout(max_capsule_w, status_galley.size().x, btn_w);
            let track_galley = layout_track_line(ui, title, artist, layout.track_text_max_w);
            let actual_track_w = track_galley.size().x.min(layout.track_text_max_w);
            let capsule_w = (layout.fixed_w + actual_track_w).min(max_capsule_w);

            let (capsule_rect, _) =
                ui.allocate_exact_size(vec2(capsule_w, CAPSULE_H), Sense::hover());
            let painter = ui.painter();

            // Short, crisp offset drop-rect (2px down, zero blur, zero glow).
            painter.rect_filled(
                capsule_rect.translate(vec2(0.0, 2.0)),
                CornerRadius::same(CAPSULE_R as u8),
                SHORT_SHADOW,
            );
            painter.rect(
                capsule_rect,
                CornerRadius::same(CAPSULE_R as u8),
                BG,
                Stroke::new(1.0, BORDER),
                StrokeKind::Inside,
            );

            let cy = capsule_rect.center().y;
            let mut x = capsule_rect.left() + PAD_LEFT;

            // 1. Device block (24x24) + status badge (15x15 bottom-right, offset -6/-4 px).
            let device_rect = Rect::from_center_size(
                pos2(x + DEVICE_BOX / 2.0, cy),
                vec2(DEVICE_BOX, DEVICE_BOX),
            );
            let icon_color = if live { TEXT_PRIMARY } else { TEXT_MUTED };
            let icon_rect =
                Rect::from_center_size(device_rect.center(), vec2(DEVICE_ICON, DEVICE_ICON));
            match kind {
                DeviceKind::Phone => paint_phone_icon(painter, icon_rect, icon_color),
                DeviceKind::Laptop => paint_laptop_icon(painter, icon_rect, icon_color),
            }
            let badge_max = pos2(
                device_rect.right() + BADGE_OFFSET_X,
                device_rect.bottom() + BADGE_OFFSET_Y,
            );
            let badge_rect =
                Rect::from_min_max(badge_max - vec2(BADGE_SIZE, BADGE_SIZE), badge_max);
            paint_status_badge(painter, badge_rect, live, now, anim_off);
            x += DEVICE_BOX + GAP;

            // 2. Status text (12.5px medium #D4D4D8).
            let status_pos = pos2(x, cy - status_galley.size().y / 2.0);
            painter.galley(status_pos, status_galley, TEXT_STATUS);
            x += layout.status_w + GAP;

            // 3. Vertical separator 1 (1x22 #34343B).
            paint_separator(painter, x, cy);
            x += SEP_W + GAP;

            // 4. Track: circular 32x32 cover + truncated "Title · Artist".
            let cover_rect = Rect::from_center_size(
                pos2(x + COVER_SIZE / 2.0, cy),
                vec2(COVER_SIZE, COVER_SIZE),
            );
            paint_circular_cover(ui, cover_rect, thumb.as_ref());
            x += COVER_SIZE + COVER_GAP;

            let track_pos = pos2(x, cy - track_galley.size().y / 2.0);
            painter.galley(track_pos, track_galley, TEXT_PRIMARY);
            x += actual_track_w + GAP;

            // 5. Vertical separator 2 (1x22 #34343B).
            paint_separator(painter, x, cy);
            x += SEP_W + GAP;

            // 6. Primary pill button: "Escuchar aquí" (height 32, pad_x 12, r 16, border 1px #4A4A52).
            let btn_rect = Rect::from_center_size(pos2(x + btn_w / 2.0, cy), vec2(btn_w, BTN_H));
            let btn_resp = ui.interact(
                btn_rect,
                Id::unique("mimusic-presence-listen-btn"),
                Sense::click(),
            );
            let btn_resp =
                named(btn_resp, listen_label).on_hover_cursor(egui::CursorIcon::PointingHand);
            let btn_hover = if anim_off {
                if btn_resp.hovered() { 1.0 } else { 0.0 }
            } else {
                theme::anim_bool_linear(
                    ctx,
                    "mimusic-presence-listen-hover",
                    btn_resp.hovered(),
                    0.12,
                )
            };
            if btn_hover > 0.0 {
                painter.rect_filled(
                    btn_rect,
                    CornerRadius::same(BTN_R as u8),
                    BTN_HOVER_BG.gamma_multiply(btn_hover),
                );
            }
            let btn_stroke_color = lerp_color(BTN_BORDER, BTN_HOVER_BORDER, btn_hover);
            painter.rect_stroke(
                btn_rect,
                CornerRadius::same(BTN_R as u8),
                Stroke::new(1.0, btn_stroke_color),
                StrokeKind::Inside,
            );
            widgets::focus_ring(ui, &btn_resp, btn_rect.expand(2.0), BTN_R + 2.0);
            let btn_text_pos = pos2(
                btn_rect.center().x - btn_galley.size().x / 2.0,
                btn_rect.center().y - btn_galley.size().y / 2.0,
            );
            painter.galley(btn_text_pos, btn_galley, TEXT_PRIMARY);
            if btn_resp.clicked() && active {
                listen_clicked = true;
            }
            x += btn_w + CLOSE_GAP;

            // 7. Close button (×) 15px in #A1A1AA.
            let close_rect =
                Rect::from_center_size(pos2(x + CLOSE_HIT / 2.0, cy), vec2(CLOSE_HIT, CLOSE_HIT));
            let close_resp = ui.interact(
                close_rect,
                Id::unique("mimusic-presence-close-btn"),
                Sense::click(),
            );
            let close_resp = named(close_resp, dismiss_label)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(dismiss_label);
            let close_hover = if anim_off {
                if close_resp.hovered() { 1.0 } else { 0.0 }
            } else {
                theme::anim_bool_linear(
                    ctx,
                    "mimusic-presence-close-hover",
                    close_resp.hovered(),
                    0.12,
                )
            };
            if close_hover > 0.0 {
                painter.circle_filled(
                    close_rect.center(),
                    CLOSE_HIT / 2.0,
                    BTN_HOVER_BG.gamma_multiply(close_hover),
                );
            }
            widgets::focus_ring(ui, &close_resp, close_rect.expand(1.0), CLOSE_HIT / 2.0);
            let close_color = lerp_color(TEXT_MUTED, TEXT_PRIMARY, close_hover);
            widgets::icon_at(ui, close_rect.center(), icon::X, CLOSE_ICON, close_color);
            if close_resp.clicked() && active {
                dismiss_clicked = true;
            }
        });

    if listen_clicked {
        app.mimusic_listen_here();
    } else if dismiss_clicked {
        app.mimusic_dismiss_presence();
    } else if active && live && !anim_off {
        // Keep the 3 subtle equalizer bars animating smoothly (~30 fps) while live.
        pace::repaint_after(ctx, Duration::from_millis(33));
    } else if active && let Some(delay) = remaining {
        ctx.request_repaint_after(delay);
    }
}

struct CapsuleLayout {
    status_w: f32,
    fixed_w: f32,
    track_text_max_w: f32,
}

fn compute_layout(max_capsule_w: f32, status_w: f32, btn_w: f32) -> CapsuleLayout {
    let fixed_w = PAD_LEFT
        + DEVICE_BOX
        + GAP
        + status_w
        + GAP
        + SEP_W
        + GAP
        + COVER_SIZE
        + COVER_GAP
        + GAP
        + SEP_W
        + GAP
        + btn_w
        + CLOSE_GAP
        + CLOSE_HIT
        + PAD_RIGHT;
    let avail = (max_capsule_w - fixed_w).clamp(TRACK_TEXT_MIN_W, TRACK_TEXT_MAX_W);
    CapsuleLayout {
        status_w,
        fixed_w,
        track_text_max_w: avail,
    }
}

fn layout_track_line(
    ui: &Ui,
    title: &str,
    artist: Option<&str>,
    max_w: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = LayoutJob::default();
    job.append(
        title,
        0.0,
        TextFormat {
            font_id: theme::semibold(13.5),
            color: TEXT_PRIMARY,
            ..Default::default()
        },
    );
    if let Some(artist) = artist {
        job.append(
            &format!(" · {artist}"),
            0.0,
            TextFormat {
                font_id: theme::regular(13.0),
                color: TEXT_MUTED,
                ..Default::default()
            },
        );
    }
    job.wrap = TextWrapping {
        max_width: max_w,
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    ui.painter().layout_job(job)
}

fn resolve_cover_thumb(app: &App, video_id: Option<&str>) -> Option<Thumb> {
    let id = video_id.map(str::trim).filter(|s| !s.is_empty())?;
    if let Some(current) = app.current().filter(|t| t.id == id && !t.thumbs.is_empty())
        && let Some(best) = current.thumbs.first()
    {
        return Some(best.clone());
    }
    Some(ytimg_thumb(id))
}

fn ytimg_thumb(video_id: &str) -> Thumb {
    Thumb {
        url: format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg"),
        width: 480,
        height: 360,
    }
}

fn paint_circular_cover(ui: &Ui, rect: Rect, thumb: Option<&Thumb>) {
    let radius = rect.width() / 2.0;
    ui.painter()
        .circle_filled(rect.center(), radius, COVER_FALLBACK_BG);
    widgets::icon_at(ui, rect.center(), icon::MUSIC, 13.0, TEXT_MUTED);
    if let Some(t) = thumb {
        widgets::paint_when_ready(ui, &t.url, rect, radius, t.square_uv());
    }
}

fn paint_separator(painter: &egui::Painter, x: f32, cy: f32) {
    let rect = Rect::from_min_size(pos2(x, cy - SEP_H / 2.0), vec2(SEP_W, SEP_H));
    painter.rect_filled(rect, 0.0, SEPARATOR);
}

fn paint_phone_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let body = Rect::from_center_size(rect.center(), vec2(11.0, 16.5));
    painter.rect_stroke(
        body,
        CornerRadius::same(2),
        Stroke::new(1.5, color),
        StrokeKind::Middle,
    );
    // Subtle home indicator near bottom of screen.
    let dot_y = body.bottom() - 2.6;
    painter.line_segment(
        [
            pos2(body.center().x - 1.2, dot_y),
            pos2(body.center().x + 1.2, dot_y),
        ],
        Stroke::new(1.4, color),
    );
}

fn paint_laptop_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let screen = Rect::from_center_size(
        pos2(rect.center().x, rect.center().y - 1.5),
        vec2(13.5, 9.5),
    );
    painter.rect_stroke(
        screen,
        CornerRadius::same(2),
        Stroke::new(1.5, color),
        StrokeKind::Middle,
    );
    let base_y = screen.bottom() + 2.5;
    painter.line_segment(
        [
            pos2(rect.left() + 1.0, base_y),
            pos2(rect.right() - 1.0, base_y),
        ],
        Stroke::new(1.6, color),
    );
}

fn equalizer_heights(time: f64, anim_off: bool) -> [f32; 3] {
    if anim_off {
        return [0.48, 0.88, 0.62];
    }
    let t = time as f32;
    const WAVES: [(f32, f32, f32); 3] = [(4.0, 2.2, 0.0), (3.4, 5.0, 1.8), (4.6, 2.8, 3.6)];
    let mut out = [0.0f32; 3];
    for (i, (a, b, off)) in WAVES.into_iter().enumerate() {
        let wave = 0.5 + 0.3 * (t * a + off).sin() + 0.2 * (t * b + off * 1.6).sin();
        out[i] = (0.28 + 0.72 * wave.clamp(0.0, 1.0)).clamp(0.28, 1.0);
    }
    out
}

fn paint_status_badge(painter: &egui::Painter, rect: Rect, live: bool, now: f64, anim_off: bool) {
    let radius = rect.width() / 2.0;
    let bg = if live { BADGE_LIVE_BG } else { BADGE_RECENT_BG };
    painter.circle(rect.center(), radius, bg, Stroke::new(BADGE_BORDER, BG));

    if live {
        let amps = equalizer_heights(now, anim_off);
        let bar_w = 1.8;
        let bar_gap = 1.3;
        let max_h = 7.4;
        let total_w = bar_w * 3.0 + bar_gap * 2.0;
        let left = rect.center().x - total_w / 2.0;
        let bottom = rect.center().y + max_h / 2.0;
        for (i, amp) in amps.into_iter().enumerate() {
            let h = (max_h * amp).max(bar_w);
            let bx = left + i as f32 * (bar_w + bar_gap);
            let bar = Rect::from_min_max(pos2(bx, bottom - h), pos2(bx + bar_w, bottom));
            painter.add(
                egui::epaint::RectShape::filled(bar, bar_w / 2.0, BADGE_LIVE_EQ)
                    .with_round_to_pixels(false),
            );
        }
    } else {
        // 9px pause glyph (two crisp rounded bars centred inside the 15px badge).
        let bar_w = 2.0;
        let bar_h = 7.2;
        let gap = 2.0;
        let cx = rect.center().x;
        let cy = rect.center().y;
        let left_bar =
            Rect::from_center_size(pos2(cx - (bar_w + gap) / 2.0, cy), vec2(bar_w, bar_h));
        let right_bar =
            Rect::from_center_size(pos2(cx + (bar_w + gap) / 2.0, cy), vec2(bar_w, bar_h));
        painter.rect_filled(left_bar, 0.8, TEXT_MUTED);
        painter.rect_filled(right_bar, 0.8, TEXT_MUTED);
    }
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgba_unmultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_visible_on_main_pages_with_player() {
        use crate::ui::Page;
        assert!(allowed(&Page::Home, false, false, false, false, false));
        assert!(!allowed(&Page::Stats, true, false, false, false, false));
        assert!(!allowed(&Page::Settings, false, false, false, false, false));
        assert!(!allowed(&Page::Home, false, true, false, false, false));
        assert!(!allowed(&Page::Home, false, false, true, false, false));
        assert!(!allowed(&Page::Home, false, false, false, true, false));
        assert!(!allowed(&Page::Home, false, false, false, false, true));
    }

    #[test]
    fn device_kind_maps_phone_and_laptop_labels() {
        assert_eq!(device_kind("Cel"), DeviceKind::Phone);
        assert_eq!(device_kind("phone"), DeviceKind::Phone);
        assert_eq!(device_kind("tv"), DeviceKind::Phone);
        assert_eq!(device_kind("Laptop"), DeviceKind::Laptop);
        assert_eq!(device_kind("desktop"), DeviceKind::Laptop);
    }

    #[test]
    fn layout_clamps_track_width_for_narrow_and_wide_windows() {
        let wide = compute_layout(1280.0, 175.0, 110.0);
        assert_eq!(wide.track_text_max_w, TRACK_TEXT_MAX_W);

        let tight = compute_layout(540.0, 175.0, 110.0);
        assert!(tight.track_text_max_w >= TRACK_TEXT_MIN_W);
        assert!(tight.track_text_max_w < TRACK_TEXT_MAX_W);
    }

    #[test]
    fn equalizer_is_static_under_reduced_motion_and_bounded_when_live() {
        assert_eq!(equalizer_heights(0.0, true), equalizer_heights(42.5, true));
        for step in 0..20 {
            let h = equalizer_heights(step as f64 * 0.37, false);
            for v in h {
                assert!((0.28..=1.0).contains(&v), "bar height out of bounds: {v}");
            }
        }
    }

    #[test]
    fn ytimg_thumb_builds_square_croppable_url() {
        let t = ytimg_thumb("dQw4w9WgXcQ");
        assert_eq!(t.url, "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg");
        assert_eq!(t.width, 480);
        assert_eq!(t.height, 360);
    }
}
