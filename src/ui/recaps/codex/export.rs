use super::*;
use egui::epaint::{Primitive, Vertex};
use std::sync::Mutex;

impl Photos {
    pub(in crate::ui::recaps) fn status(&self) -> Option<String> {
        self.status.as_ref().map(|s| {
            s.lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| tr!("recaps-saving").to_string())
        })
    }
    pub(in crate::ui::recaps) fn export(&mut self, ctx: &Context, data: Data, slide: usize) {
        if self
            .status
            .as_ref()
            .is_some_and(|s| s.lock().unwrap().is_none())
        {
            return;
        }
        let status = Arc::new(Mutex::new(None));
        self.status = Some(status.clone());
        let ctx = ctx.clone();
        let images = self.images.clone();
        let error = tr!("recaps-export-failed").to_string();
        std::thread::spawn(move || {
            let result = save(&data, images, slide).unwrap_or(error);
            *status.lock().unwrap() = Some(result);
            ctx.request_repaint();
        });
    }
}
fn save(
    data: &Data,
    images: HashMap<String, Pixels>,
    slide: usize,
) -> Result<String, Box<dyn std::error::Error>> {
    let dirs = directories::UserDirs::new().ok_or("home")?;
    let folder = dirs
        .download_dir()
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| dirs.home_dir().join("Downloads"));
    std::fs::create_dir_all(&folder)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis();
    let path = folder.join(format!("MIMUSIC-{}-{stamp}.png", CARDS[slide].slug));
    let output = render(data, images, slide);
    output.save(&path)?;
    Ok(path.display().to_string())
}
fn render(data: &Data, images: HashMap<String, Pixels>, slide: usize) -> image::RgbaImage {
    let ctx = Context::default();
    let mut defs = egui::FontDefinitions::default();
    fonts(&mut defs);
    ctx.set_fonts(defs);
    let mut photos = Photos::default();
    for (slot, image) in images {
        photos.textures.insert(
            slot.clone(),
            ctx.load_texture(slot, image, Default::default()),
        );
    }
    let rect = Rect::from_min_size(pos2(0., 0.), vec2(1080., 1920.));
    let mut out = ctx.run_pass(
        egui::RawInput {
            screen_rect: Some(rect),
            ..Default::default()
        },
        |ctx| {
            Scene::for_export(data, &photos, slide, true).paint(
                &ctx.layer_painter(egui::LayerId::background()),
                rect,
                f32::INFINITY,
            );
        },
    );
    let mut textures: HashMap<_, Pixels> = HashMap::new();
    for (id, deltas) in out.textures_delta.set.drain() {
        for delta in deltas {
            let egui::ImageData::Color(image) = delta.image;
            if let Some([x, y]) = delta.pos {
                let tex = Arc::make_mut(textures.get_mut(&id).unwrap());
                for (row, pixels) in image.pixels.chunks(image.width()).enumerate() {
                    let offset = (y + row) * tex.width() + x;
                    tex.pixels[offset..offset + pixels.len()].copy_from_slice(pixels);
                }
            } else {
                textures.insert(id, image);
            }
        }
    }
    out.textures_delta.clear();
    let mut output = image::RgbaImage::new(1080, 1920);
    for item in ctx.tessellate(out.shapes, out.pixels_per_point) {
        let Primitive::Mesh(mesh) = item.primitive else {
            continue;
        };
        let tex = &textures[&mesh.texture_id];
        for indices in mesh.indices.as_chunks::<3>().0 {
            let vertices = std::array::from_fn(|i| mesh.vertices[indices[i] as usize]);
            triangle(&mut output, item.clip_rect.intersect(rect), tex, vertices);
        }
    }
    output
}
fn triangle(dst: &mut image::RgbaImage, clip: Rect, tex: &ColorImage, [a, b, c]: [Vertex; 3]) {
    let bounds = Rect::from_points(&[a.pos, b.pos, c.pos]).intersect(clip);
    let u = b.pos - a.pos;
    let v = c.pos - a.pos;
    let det = u.x * v.y - u.y * v.x;
    if det.abs() < 1e-6 {
        return;
    }
    let [w, h] = tex.size;
    for y in bounds.top().round() as u32..bounds.bottom().round() as u32 {
        for x in bounds.left().round() as u32..bounds.right().round() as u32 {
            let d = pos2(x as f32 + 0.5, y as f32 + 0.5) - a.pos;
            let s = (d.x * v.y - d.y * v.x) / det;
            let t = (d.y * u.x - d.x * u.y) / det;
            if s < 0. || t < 0. || s + t > 1. {
                continue;
            }
            let uv = a.uv + (b.uv - a.uv) * s + (c.uv - a.uv) * t;
            let sample = tex[(
                (uv.x * w as f32) as usize % w,
                (uv.y * h as f32) as usize % h,
            )];
            let mut rgba = sample.to_array();
            for (i, channel) in rgba.iter_mut().enumerate() {
                let tint = a.color[i] as f32 * (1. - s - t)
                    + b.color[i] as f32 * s
                    + c.color[i] as f32 * t;
                *channel = (*channel as f32 * tint / 255.).round() as u8;
            }
            let pixel = dst.get_pixel_mut(x, y);
            let [r, g, b, a] = pixel.0;
            pixel.0 = Color32::from_rgba_premultiplied(r, g, b, a)
                .blend(Color32::from_rgba_premultiplied(
                    rgba[0], rgba[1], rgba[2], rgba[3],
                ))
                .to_array();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portrait_png() {
        let (entries, tops) = crate::recaps::demo();
        let output = render(&Data::new(&entries[0], &tops, "Ana"), HashMap::new(), 0);
        assert_eq!(output.dimensions(), (1080, 1920));
        assert!(output.pixels().all(|p| p[3] == 255));
        assert!(output.pixels().filter(|p| p[0] < 90).count() > 10000);
    }
}
