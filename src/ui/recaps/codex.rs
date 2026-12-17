use super::{Entry, Period, Tops, name, share};
use egui::{
    Color32, ColorImage, Context, FontFamily, FontId, Painter, Rect, Shape, Stroke, TextureHandle,
    pos2, vec2,
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, OnceLock},
};
mod data;
mod export;
pub(super) use data::Data;

macro_rules! asset {
    ($file:literal) => {
        include_bytes!(concat!("../../../assets/wrapped/", $file))
    };
}
macro_rules! files {
 ($($path:literal),* $(,)?) => {&[$(($path,asset!($path))),*]};
}
const LAYOUTS: &[(&str, &[u8])] = files![
    "layouts/01-tiempo-total.json",
    "layouts/02-top-cancion.json",
    "layouts/03-top-artista.json",
    "layouts/04-top-5.json",
    "layouts/05-cel-vs-laptop.json",
    "layouts/06-perfil-musical.json",
    "layouts/07-dato-sorpresa.json",
    "layouts/08-comparacion.json",
    "layouts/09-playlists.json",
    "layouts/10-cierre.json",
];
const FONTS: &[(&str, &[u8])] = files![
    "fonts/CormorantGaramond-Italic.ttf",
    "fonts/CormorantGaramond-Medium.ttf",
    "fonts/CormorantGaramond-MediumItalic.ttf",
    "fonts/CormorantGaramond-Regular.ttf",
    "fonts/CormorantGaramond-SemiBold.ttf",
    "fonts/CormorantSC-Regular.ttf",
    "fonts/CormorantSC-SemiBold.ttf",
    "fonts/SourceSans3-Regular.ttf",
    "fonts/SourceSans3-SemiBold.ttf",
];
const LAYERS: &[(&str, &[u8])] = files![
    "layers/anillo_mascara.png",
    "layers/anillo_ocre.png",
    "layers/cassette.png",
    "layers/cassette_accent.png",
    "layers/cassette_mixtape.png",
    "layers/cassette_mixtape_accent.png",
    "layers/cassette_mixtape_sepia.png",
    "layers/filigrana_corno.png",
    "layers/flecha.png",
    "layers/hoja_crema_apaisada.png",
    "layers/hoja_crema_horizontal.png",
    "layers/hoja_crema_vertical.png",
    "layers/hoja_marco_portada_02.png",
    "layers/hoja_pergamino_nota.png",
    "layers/hoja_pergamino_tira.png",
    "layers/lamina_leonardo_anatomia.png",
    "layers/lamina_leonardo_viola_organista.png",
    "layers/lamina_petrucci_pentagrama.png",
    "layers/logo_mimusic.png",
    "layers/mascara_medallon_artista_03.png",
    "layers/mascara_miniatura_top5.png",
    "layers/mascara_perfil.png",
    "layers/mascara_portada_02.png",
    "layers/medallon_artista_03.png",
    "layers/monocordio.png",
    "layers/monocordio_accent.png",
    "layers/ornamento_fleuron_groenland_03.png",
    "layers/ornamento_fleuron_groenland_06.png",
    "layers/ornamento_rosa_vientos.png",
    "layers/papel_base_mosaico.png",
    "layers/pentagrama.png",
    "layers/pentagrama_accent.png",
    "layers/sello_rayos.png",
    "layers/sello_timbre.png",
    "layers/vinyl_2025.png",
    "layers/vinyl_artista.png",
    "layers/vinyl_artista_accent.png",
    "layers/vinyl_ejes.png",
    "layers/vinyl_ejes_accent.png",
    "layers/vinyl_ejes_sepia.png",
    "layers/vinyl_simple.png",
    "layers/vinyl_simple_accent.png",
];
pub(super) const COUNT: usize = LAYOUTS.len();
static TOKENS: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_slice(asset!("tokens.json")).unwrap());
static MOTION: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_slice(asset!("animations.json")).unwrap());
#[derive(Deserialize)]
struct Card {
    slug: String,
    landscape: Layout,
    portrait: Layout,
}
#[derive(Deserialize)]
struct Layout {
    width: f32,
    height: f32,
    elements: Vec<Value>,
}
static CARDS: LazyLock<Vec<Card>> = LazyLock::new(|| {
    LAYOUTS
        .iter()
        .map(|(_, bytes)| {
            let mut card: Card = serde_json::from_slice(bytes).unwrap();
            for layout in [&mut card.landscape, &mut card.portrait] {
                layout.elements.sort_by_key(|e| e["z"].as_i64().unwrap());
            }
            card
        })
        .collect()
});
fn strval(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn n(v: &Value) -> f32 {
    v.as_f64().unwrap_or_default() as f32
}
fn period(p: Period) -> &'static Value {
    &TOKENS["periods"][match p {
        Period::Week => "semana",
        Period::Month => "mes",
        Period::Half => "medio_anio",
        Period::Year => "anio",
    }]
}
fn color(p: Period, key: &str) -> Color32 {
    if key.is_empty() {
        return Color32::WHITE;
    }
    let key = if key == "accent" {
        strval(&period(p)["accent"])
    } else {
        key
    };
    Color32::from_hex(strval(&TOKENS["palette"][key]["hex"])).unwrap()
}
pub(super) fn accent(p: Period) -> Color32 {
    color(p, "accent")
}
pub(crate) fn fonts(defs: &mut egui::FontDefinitions) {
    for &(path, bytes) in FONTS {
        defs.font_data
            .insert(path.into(), Arc::new(egui::FontData::from_static(bytes)));
        let mut family = vec![path.to_owned()];
        if path.contains("Cormorant") {
            family.push("fonts/SourceSans3-Regular.ttf".into());
        }
        family.extend(defs.families[&FontFamily::Proportional].iter().cloned());
        defs.families.insert(FontFamily::Name(path.into()), family);
    }
}
fn font(f: &Value) -> FontFamily {
    let key = format!("{}_{}", f["weight"], strval(&f["style"]));
    let path = strval(&TOKENS["fonts"][strval(&f["family"])]["files"][key]);
    FontFamily::Name(path.into())
}
type Pixels = Arc<ColorImage>;
static PNG: LazyLock<HashMap<&str, OnceLock<Pixels>>> = LazyLock::new(|| {
    LAYERS
        .iter()
        .map(|(path, _)| (*path, OnceLock::new()))
        .collect()
});
fn layer(path: &str) -> Pixels {
    PNG[path]
        .get_or_init(|| {
            let bytes = LAYERS.iter().find(|(p, _)| *p == path).unwrap().1;
            let im = image::load_from_memory(bytes).unwrap().into_rgba8();
            Arc::new(ColorImage::from_rgba_unmultiplied(
                [im.width() as usize, im.height() as usize],
                &im,
            ))
        })
        .clone()
}
fn masked(src: &ColorImage, mask: &ColorImage) -> Pixels {
    let [w, h] = mask.size;
    let [sw, sh] = src.size;
    let scale = (sw as f32 / w as f32).min(sh as f32 / h as f32);
    let sample = |i: usize, len: usize, out: usize| {
        ((len as f32 * 0.5 + (i as f32 + 0.5 - out as f32 * 0.5) * scale) as usize).min(len - 1)
    };
    let pixels = mask
        .pixels
        .iter()
        .enumerate()
        .map(|(i, m)| {
            src[(sample(i % w, sw, w), sample(i / w, sh, h))].gamma_multiply(m.a() as f32 / 255.)
        })
        .collect();
    Arc::new(ColorImage::new([w, h], pixels))
}
#[derive(Default, Clone)]
pub(super) struct Photos {
    images: HashMap<String, Pixels>,
    textures: HashMap<String, TextureHandle>,
    status: Option<Arc<std::sync::Mutex<Option<String>>>>,
}
impl Photos {
    pub(super) fn load(&mut self, ctx: &Context, tops: &Tops, avatar: Option<&str>, slide: usize) {
        for e in &CARDS[slide].landscape.elements {
            if e["type"] != "photo_slot" || e["optional"] == true {
                continue;
            }
            let slot = strval(&e["slot"]);
            if self.images.contains_key(slot) {
                continue;
            }
            let url = match slot {
                "user_profile" => avatar,
                "artist" => tops
                    .artists
                    .first()
                    .and_then(|t| t.thumbnail_url.as_deref()),
                _ => tops
                    .songs
                    .get(rank(slot))
                    .and_then(|t| t.thumbnail_url.as_deref()),
            };
            if let Some(url) = url
                && let Ok(egui::load::ImagePoll::Ready { image }) =
                    ctx.try_load_image(url, egui::load::SizeHint::Width(800))
            {
                let im = masked(&image, &layer(strval(&e["mask"])));
                self.textures.insert(
                    slot.into(),
                    ctx.load_texture(slot, im.clone(), Default::default()),
                );
                self.images.insert(slot.into(), im);
            }
        }
    }
}
fn rank(key: &str) -> usize {
    key.rsplit('_')
        .next()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(1)
        .saturating_sub(1)
}
fn texture(ctx: &Context, path: &str) -> TextureHandle {
    let id = egui::Id::unique(("wrapped", path));
    if let Some(handle) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return handle;
    }
    let handle = ctx.load_texture(path, layer(path), egui::TextureOptions::LINEAR_REPEAT);
    ctx.data_mut(|d| d.insert_temp(id, handle.clone()));
    handle
}
fn animations(slide: usize) -> &'static [Value] {
    MOTION["cards"][&CARDS[slide].slug].as_array().unwrap()
}
fn progress(a: &Value, ms: f32) -> f32 {
    let t = ((ms - n(&a["delay_ms"])) / n(&a["duration_ms"])).clamp(0., 1.);
    let x = t - 1.;
    match strval(&a["easing"]) {
        "ease_out" => 1. + x.powi(3),
        "ease_out_back" => 1. + 2.70158 * x.powi(3) + 1.70158 * x * x,
        "ease_in_out" => {
            if t < 0.5 {
                4. * t.powi(3)
            } else {
                1. + 4. * x.powi(3)
            }
        }
        _ => t,
    }
}
pub(super) fn turn(slide: usize, ms: f32) -> f32 {
    animations(slide)
        .iter()
        .find(|a| a["effect"] == "page_turn")
        .map_or(1., |a| progress(a, ms))
}
fn matches_pattern(pattern: &str, id: &str) -> bool {
    if pattern == id {
        return true;
    }
    if let Some((prefix, suffix)) = pattern.split_once('*') {
        return id.starts_with(prefix)
            && id.ends_with(suffix)
            && id.len() >= prefix.len() + suffix.len();
    }
    false
}
struct ExportStyle {
    color: Option<String>,
    opacity: Option<f32>,
    size_delta_px: f32,
}
fn is_export_emphasized(e: &Value) -> bool {
    e["export_emphasis"] == true
        || TOKENS["export_mode"]["reinforce"]["elements"]
            .as_array()
            .is_some_and(|els| els.iter().any(|v| v.as_str() == e["id"].as_str()))
}
fn export_style(e: &Value, export_mode: bool) -> ExportStyle {
    if !export_mode || !is_export_emphasized(e) {
        return ExportStyle {
            color: None,
            opacity: None,
            size_delta_px: 0.,
        };
    }
    let reinforce = &TOKENS["export_mode"]["reinforce"];
    let opacity = reinforce["opacity"].as_f64().unwrap_or(1.0) as f32;
    if e["type"] == "text" {
        ExportStyle {
            color: Some(reinforce["color"].as_str().unwrap_or("ink").to_string()),
            opacity: Some(opacity),
            size_delta_px: reinforce["size_delta_px"].as_f64().unwrap_or(2.0) as f32,
        }
    } else {
        ExportStyle {
            color: None,
            opacity: Some(opacity),
            size_delta_px: 0.,
        }
    }
}
pub(super) struct Scene<'a> {
    data: &'a Data,
    photos: &'a Photos,
    slide: usize,
    portrait: bool,
    export_mode: bool,
    pub(super) active: bool,
}
impl<'a> Scene<'a> {
    pub(super) fn new(data: &'a Data, photos: &'a Photos, slide: usize, portrait: bool) -> Self {
        Self {
            data,
            photos,
            slide,
            portrait,
            export_mode: false,
            active: false,
        }
    }
    pub(super) fn for_export(
        data: &'a Data,
        photos: &'a Photos,
        slide: usize,
        portrait: bool,
    ) -> Self {
        Self {
            export_mode: true,
            ..Self::new(data, photos, slide, portrait)
        }
    }
    pub(super) fn paint(&mut self, p: &Painter, area: Rect, ms: f32) {
        let card = &CARDS[self.slide];
        let layout = if self.portrait {
            &card.portrait
        } else {
            &card.landscape
        };
        let k = (area.width() / layout.width).min(area.height() / layout.height);
        if k <= 0. {
            return;
        }
        let canvas = Rect::from_center_size(area.center(), vec2(layout.width, layout.height) * k);
        let col = |key: &str| color(self.data.period, key);
        let point = |v: &Value| canvas.min + vec2(n(&v["x"]), n(&v["y"])) * k;
        p.rect_filled(area, 0, col("ivory"));
        for e in &layout.elements {
            let id = strval(&e["id"]);
            if !e["visible_when"].is_null() && period(self.data.period)["seal_rays"] != true {
                continue;
            }
            let b = &e["rect"];
            let mut r = Rect::from_min_size(point(b), vec2(n(&b["w"]), n(&b["h"])) * k);
            if id == "ratio_bar_fill" {
                let outline = layout
                    .elements
                    .iter()
                    .find(|e| e["id"] == "ratio_bar_outline")
                    .unwrap();
                r.set_width(n(&outline["rect"]["w"]) * k * self.data.phone);
            }
            let exp = export_style(e, self.export_mode);
            let mut painter = p.with_clip_rect(if id == "background" { area } else { canvas });
            let base_opacity = exp
                .opacity
                .unwrap_or_else(|| e["opacity"].as_f64().unwrap_or(1.) as f32);
            painter.multiply_opacity(base_opacity);
            let mut count = 1.;
            for a in animations(self.slide) {
                let target = strval(&a["element"]);
                if a["effect"] == "page_turn"
                    || (!a["only"].is_null() && (a["only"] == "portrait") != self.portrait)
                    || !matches_pattern(target, id)
                {
                    continue;
                }
                if ms >= n(&a["delay_ms"]) + n(&a["duration_ms"]) {
                    continue;
                }
                self.active = true;
                let t = progress(a, ms);
                match strval(&a["effect"]) {
                    "fade" => painter.multiply_opacity(t),
                    "scale" => {
                        r = Rect::from_center_size(
                            r.center(),
                            r.size() * (1. + (n(&a["from_scale"]) - 1.) * (1. - t)),
                        )
                    }
                    "slide" => {
                        r = r.translate(vec2(n(&a["from_dx"]), n(&a["from_dy"])) * k * (1. - t))
                    }
                    "grow" => r.set_width(r.width() * t),
                    "count_up" => count = t,
                    "ink_reveal" => {
                        let mut clip = r.expand(2. * k);
                        match strval(&a["direction"]) {
                            "top_to_bottom" => clip.set_height(clip.height() * t),
                            "center_out" => {
                                clip = Rect::from_center_size(r.center(), clip.size() * vec2(t, 1.))
                            }
                            "radial" => clip = Rect::from_center_size(r.center(), clip.size() * t),
                            _ => clip.set_width(clip.width() * t),
                        }
                        painter.shrink_clip_rect(clip);
                    }
                    _ => (),
                }
            }
            if painter.opacity() <= 0. || !painter.clip_rect().is_positive() {
                continue;
            }
            let color_key = exp.color.as_deref().unwrap_or_else(|| strval(&e["color"]));
            let ink = col(color_key);
            let angle = n(&e["rotation_deg"]).to_radians();
            let stroke = Stroke::new((n(&e["stroke_width_px"]) * k).max(0.6), ink);
            match strval(&e["type"]) {
                "image" => {
                    // TODO: ring_text
                    let tex = texture(p.ctx(), strval(&e["layer"]));
                    let mut uv = Rect::from_min_max(pos2(0., 0.), pos2(1., 1.));
                    if e["fit"] == "tile" {
                        r = area;
                        uv.max = (area.size() / tex.size_vec2() / k).to_pos2();
                    } else if e["fit"] != "stretch" {
                        let ratio = r.size() / tex.size_vec2();
                        r = Rect::from_center_size(
                            r.center(),
                            tex.size_vec2() * ratio.x.min(ratio.y),
                        );
                    }
                    let draw = |texture: &TextureHandle, r: Rect, tint| {
                        let mut mesh = egui::Mesh::with_texture(texture.id());
                        mesh.add_rect_with_uv(r, uv, tint);
                        mesh.rotate(egui::emath::Rot2::from_angle(angle), r.center());
                        painter.add(Shape::mesh(mesh));
                    };
                    let shadow = &e["shadow"];
                    if !shadow.is_null() {
                        draw(
                            &tex,
                            r.translate(vec2(n(&shadow["dx"]), n(&shadow["dy"])) * k),
                            col(strval(&shadow["color"])).gamma_multiply(n(&shadow["opacity"])),
                        );
                    }
                    draw(&tex, r, col(strval(&e["tint"])));
                    if let Some(path) = e["accent_layer"].as_str() {
                        draw(&texture(p.ctx(), path), r, col(strval(&e["accent_color"])));
                    }
                }
                "text" => {
                    let mut text = self.data.text(self.slide, e);
                    if count < 1.
                        && let Some(start) = text.find(|c: char| c.is_ascii_digit())
                    {
                        let end =
                            start + text[start..].bytes().take_while(u8::is_ascii_digit).count();
                        if let Ok(v) = text[start..end].parse::<f32>() {
                            text.replace_range(start..end, &format!("{:.0}", v * count));
                        }
                    }
                    if !text.is_empty() {
                        draw_text(&painter, e, r, k, ink, text, exp.size_delta_px)
                    }
                }
                "photo_slot" => {
                    if e["optional"] == true {
                        continue;
                    }
                    let slot = strval(&e["slot"]);
                    let circle = e["shape"] == "circle";
                    let radius = n(&e["corner_radius_px"]) * k;
                    if let Some(tex) = self.photos.textures.get(slot) {
                        painter.image(
                            tex.id(),
                            r,
                            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                            Color32::WHITE,
                        );
                    } else {
                        if circle {
                            painter.circle_filled(r.center(), r.width() / 2., col("cream"));
                        } else {
                            painter.rect_filled(r, radius, col("cream"));
                        }
                        let initial = if slot == "user_profile" {
                            self.data.user.chars().next().unwrap_or('M')
                        } else {
                            'M'
                        };
                        painter.text(
                            r.center(),
                            egui::Align2::CENTER_CENTER,
                            initial,
                            FontId::new(
                                r.height() * 0.65,
                                FontFamily::Name("fonts/CormorantGaramond-Regular.ttf".into()),
                            ),
                            col("ink"),
                        );
                    }
                    for border in [&e["frame_ring"], &e["border"]] {
                        if !border.is_null() {
                            let stroke = Stroke::new(
                                n(&border["width_px"]) * k,
                                col(strval(&border["color"])),
                            );
                            if circle {
                                painter.circle_stroke(
                                    r.center(),
                                    r.width() / 2. + n(&border["gap_px"]) * k,
                                    stroke,
                                );
                            } else {
                                painter.rect_stroke(r, radius, stroke, egui::StrokeKind::Inside);
                            }
                        }
                    }
                }
                "line" => {
                    let path = if e["from"].is_object() {
                        [point(&e["from"]), point(&e["to"])]
                    } else if r.width() >= r.height() {
                        [r.left_center(), r.right_center()]
                    } else {
                        [r.center_top(), r.center_bottom()]
                    };
                    match strval(&e["stroke"]) {
                        "dotted" | "dashed" => painter.extend(Shape::dashed_line(
                            &path,
                            stroke,
                            if e["stroke"] == "dotted" { k } else { 7. * k },
                            4. * k,
                        )),
                        _ => {
                            painter.line_segment(path, stroke);
                        }
                    }
                }
                "shape" => {
                    if e["shape"] == "circle" {
                        let path: Vec<_> = (0..=96)
                            .map(|i| {
                                r.center()
                                    + egui::Vec2::angled(i as f32 * std::f32::consts::TAU / 96.)
                                        * r.width()
                                        * 0.5
                            })
                            .collect();
                        if e["stroke"] == "dashed" {
                            painter.extend(Shape::dashed_line(&path, stroke, 6. * k, 4. * k));
                        } else {
                            painter.circle_stroke(r.center(), r.width() / 2., stroke);
                        }
                    } else if e["fill"] == "hatch" {
                        let clipped = painter.with_clip_rect(r);
                        let mut x = r.left();
                        while x < r.right() + r.height() {
                            clipped.line_segment(
                                [pos2(x, r.top()), pos2(x - r.height(), r.bottom())],
                                Stroke::new(2. * k, ink),
                            );
                            x += 5. * k;
                        }
                    } else if e.get("fill").is_some() && e["fill"].is_null() {
                        painter.rect_stroke(r, 0, stroke, egui::StrokeKind::Inside);
                    } else {
                        painter.rect_filled(r, 0, e["fill"].as_str().map_or(ink, col));
                    }
                }
                _ => unreachable!(),
            }
        }
    }
}
fn draw_text(
    p: &Painter,
    e: &Value,
    r: Rect,
    k: f32,
    ink: Color32,
    text: String,
    size_delta_px: f32,
) {
    let f = &e["font"];
    let base_px = n(&f["size_px"]) + size_delta_px;
    let size = base_px * k;
    let align = strval(&f["align"]);
    let r = if size_delta_px > 0. {
        let v_pad = size_delta_px * 1.5 * k;
        let h_pad = (size_delta_px * 4. * k).min(8. * k);
        match align {
            "right" => Rect::from_min_max(
                pos2((r.left() - h_pad).max(0.), r.top() - v_pad),
                pos2(r.right(), r.bottom() + v_pad),
            ),
            "center" => Rect::from_min_max(
                pos2((r.left() - h_pad * 0.5).max(0.), r.top() - v_pad),
                pos2(r.right() + h_pad * 0.5, r.bottom() + v_pad),
            ),
            _ => Rect::from_min_max(
                pos2(r.left(), r.top() - v_pad),
                pos2(r.right() + h_pad, r.bottom() + v_pad),
            ),
        }
    } else {
        r
    };
    let autoshrink_min = (e["autoshrink"]["enabled"] == true)
        .then(|| n(&e["autoshrink"]["min_size_px"]).min(base_px) * k)
        .filter(|&v| v > 0.);
    let line_height_mult = f["line_height"].as_f64().map(|h| h as f32);
    let layout = |size: f32, ellipsize: bool| {
        let mut format = egui::TextFormat::simple(FontId::new(size, font(f)), ink);
        format.extra_letter_spacing = n(&f["tracking_em"]) * size;
        format.line_height = line_height_mult.map(|h| h * size);
        if e["underline"] == true {
            format.underline = Stroke::new(k, ink);
        }
        let mut job = egui::text::LayoutJob::simple_format(text.clone(), format);
        let multiline = text.contains('\n') || (text.contains(' ') && r.height() > size * 1.7);
        if multiline || ellipsize {
            job.wrap.max_width = r.width();
        }
        if ellipsize {
            let row_h = size * line_height_mult.unwrap_or(1.15);
            let max_rows = if text.contains('\n') {
                text.lines().count().max(1)
            } else if multiline {
                (r.height() / row_h).floor().max(1.) as usize
            } else {
                1
            };
            job.wrap.max_rows = max_rows;
            job.wrap.overflow_character = Some('…');
        }
        p.layout_job(job)
    };
    let mut galley = layout(size, false);
    let factor = r.size() / galley.size().max(vec2(1., 1.));
    let fit = factor.x.min(factor.y);
    if let Some(min_size) = autoshrink_min {
        if fit < 0.99 {
            let fitted = (size * fit).max(min_size);
            galley = layout(fitted, false);
            if galley.size().x > r.width() * 1.01 || galley.size().y > r.height() * 1.01 {
                galley = layout(fitted, true);
            }
        }
    } else if fit < 0.99 {
        galley = layout((size * fit).max(1.), false);
    }
    let x = match align {
        "center" => r.center().x - galley.size().x / 2.,
        "right" => r.right() - galley.size().x,
        _ => r.left(),
    };
    let at = pos2(x, r.center().y - galley.size().y / 2.);
    p.add(
        egui::epaint::TextShape::new(at, galley, ink).with_angle_and_anchor(
            n(&e["rotation_deg"]).to_radians(),
            egui::Align2::CENTER_CENTER,
        ),
    );
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kit_is_complete() {
        assert_eq!(CARDS.len(), 10);
        for (slide, c) in CARDS.iter().enumerate() {
            assert!(c.slug.starts_with(&format!("{:02}-", slide + 1)));
            assert!(!animations(slide).is_empty());
            for (layout, size) in [
                (&c.landscape, (1920., 1080.)),
                (&c.portrait, (1080., 1920.)),
            ] {
                assert_eq!((layout.width, layout.height), size);
                assert!(!layout.elements.is_empty());
                for e in &layout.elements {
                    assert_ne!(e["id"], "footer_share", "{}", c.slug);
                    for key in ["layer", "accent_layer", "mask"] {
                        if let Some(path) = e[key].as_str() {
                            assert!(PNG.contains_key(path), "{path}");
                        }
                    }
                    if e["type"] == "text" {
                        assert!(
                            FONTS
                                .iter()
                                .any(|(p, _)| font(&e["font"]) == FontFamily::Name((*p).into())),
                            "{}",
                            e["id"]
                        );
                    }
                }
                for req_id in ["header_logo", "footer_logo", "footer_brand"] {
                    assert!(
                        layout.elements.iter().any(|e| e["id"] == req_id),
                        "{} missing {req_id}",
                        c.slug
                    );
                }
            }
        }
        assert!(PNG.contains_key("layers/logo_mimusic.png"));
        assert!(PNG.contains_key("layers/vinyl_ejes_sepia.png"));
    }
    #[test]
    fn v2_export_mode_and_autoshrink() {
        assert_eq!(TOKENS["kit_version"], "2.0");
        let card0 = &CARDS[0].portrait.elements;
        let footer_brand = card0.iter().find(|e| e["id"] == "footer_brand").unwrap();
        let footer_logo = card0.iter().find(|e| e["id"] == "footer_logo").unwrap();
        let stat_total = card0.iter().find(|e| e["id"] == "stat_total").unwrap();

        let live_brand = export_style(footer_brand, false);
        assert!(live_brand.color.is_none());
        assert_eq!(live_brand.size_delta_px, 0.);

        let exp_brand = export_style(footer_brand, true);
        assert_eq!(exp_brand.color.as_deref(), Some("ink"));
        assert_eq!(exp_brand.size_delta_px, 2.);
        assert_eq!(exp_brand.opacity, Some(1.));

        let exp_logo = export_style(footer_logo, true);
        assert_eq!(exp_logo.opacity, Some(1.));
        assert_eq!(exp_logo.size_delta_px, 0.);

        assert_eq!(stat_total["autoshrink"]["enabled"], true);
        assert!(n(&stat_total["autoshrink"]["min_size_px"]) >= 144.);
    }
    #[test]
    fn period_palette() {
        for (p, hex, rpm, rays) in [
            (Period::Week, "#2A4B7C", "45", false),
            (Period::Month, "#B8860B", "45", false),
            (Period::Half, "#9E3B2B", "33⅓", false),
            (Period::Year, "#9E3B2B", "33⅓", true),
        ] {
            assert_eq!(accent(p), Color32::from_hex(hex).unwrap());
            assert_eq!(period(p)["rpm"], rpm);
            assert_eq!(period(p)["seal_rays"], rays);
        }
    }
    #[test]
    fn mask_multiplies_alpha() {
        let im = ColorImage::filled([3, 2], Color32::from_white_alpha(128));
        let mask = ColorImage::new(
            [2, 1],
            vec![Color32::TRANSPARENT, Color32::from_white_alpha(128)],
        );
        let result = masked(&im, &mask);
        assert_eq!(result.pixels[0].a(), 0);
        assert_eq!(result.pixels[1].a(), 64);
    }
    #[test]
    fn render_both_orientations() {
        let ctx = Context::default();
        let mut defs = egui::FontDefinitions::default();
        fonts(&mut defs);
        ctx.set_fonts(defs);
        let (entries, mut tops) = crate::recaps::demo();
        if let Some(song) = tops.songs.first_mut() {
            song.title = "Una Canción Con Un Título Extraordinariamente Largo Para Probar Autoshrink".into();
        }
        let photos = Photos::default();
        let data = Data::new(&entries[0], &tops, "Ana");
        for slide in 0..COUNT {
            for portrait in [false, true] {
                let mut output = ctx.run_pass(Default::default(), |ctx| {
                    let p = ctx.layer_painter(egui::LayerId::background());
                    for ms in [200., f32::INFINITY] {
                        let mut scene = Scene::new(&data, &photos, slide, portrait);
                        scene.paint(&p, Rect::from_min_size(pos2(0., 0.), vec2(960., 540.)), ms);
                        assert_eq!(scene.active, ms.is_finite());
                    }
                    let mut exp = Scene::for_export(&data, &photos, slide, portrait);
                    exp.paint(
                        &p,
                        Rect::from_min_size(pos2(0., 0.), vec2(1080., 1920.)),
                        f32::INFINITY,
                    );
                    assert!(!exp.active);
                });
                output.textures_delta.clear();
            }
        }
    }
}
