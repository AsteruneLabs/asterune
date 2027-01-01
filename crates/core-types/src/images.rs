use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

pub const EDITABLE_SCHEME: &str = "asterune://editable/";

pub const MAX_EDITABLE_SIDE: u32 = 2048;

#[derive(Debug)]
pub struct EditableImage {
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pixels: RwLock<Vec<u8>>,
    revision: AtomicU64,
}

fn registry() -> &'static Mutex<HashMap<u64, Arc<EditableImage>>> {
    static REGISTRY: std::sync::OnceLock<Mutex<HashMap<u64, Arc<EditableImage>>>> =
        std::sync::OnceLock::new();
    REGISTRY.get_or_init(Default::default)
}

static NEXT: AtomicU64 = AtomicU64::new(1);

pub fn create(width: u32, height: u32) -> Arc<EditableImage> {
    let width = width.clamp(1, MAX_EDITABLE_SIDE);
    let height = height.clamp(1, MAX_EDITABLE_SIDE);
    let image = Arc::new(EditableImage {
        id: NEXT.fetch_add(1, Ordering::Relaxed),
        width,
        height,
        pixels: RwLock::new(vec![0; (width * height * 4) as usize]),
        revision: AtomicU64::new(1),
    });
    if let Ok(mut images) = registry().lock() {
        images.insert(image.id, Arc::clone(&image));
    }
    image
}

pub fn by_content(content: &str) -> Option<Arc<EditableImage>> {
    let id: u64 = content.trim().strip_prefix(EDITABLE_SCHEME)?.parse().ok()?;
    registry().lock().ok()?.get(&id).cloned()
}

pub fn release(id: u64) {
    if let Ok(mut images) = registry().lock() {
        images.remove(&id);
    }
}

fn blend(under: [u8; 4], over: [u8; 4]) -> [u8; 4] {
    let a = u32::from(over[3]);
    if a == 255 {
        return over;
    }
    if a == 0 {
        return under;
    }
    let inverse = 255 - a;
    let out_alpha = a + u32::from(under[3]) * inverse / 255;
    let mut out = [0u8; 4];
    for channel in 0..3 {
        let premultiplied = u32::from(over[channel]) * a
            + u32::from(under[channel]) * u32::from(under[3]) * inverse / 255;
        out[channel] = (premultiplied / out_alpha.max(1)).min(255) as u8;
    }
    out[3] = out_alpha.min(255) as u8;
    out
}

impl EditableImage {
    pub fn content_id(&self) -> String {
        format!("{EDITABLE_SCHEME}{}", self.id)
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub fn snapshot(&self) -> (u64, Vec<u8>) {
        let pixels = self
            .pixels
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (self.revision(), pixels.clone())
    }

    fn edit(&self, change: impl FnOnce(&mut [u8], u32, u32)) {
        let mut pixels = self
            .pixels
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        change(&mut pixels, self.width, self.height);
        self.revision.fetch_add(1, Ordering::AcqRel);
    }

    fn clip(&self, x: i64, y: i64, w: i64, h: i64) -> Option<(u32, u32, u32, u32)> {
        let x0 = x.clamp(0, i64::from(self.width));
        let y0 = y.clamp(0, i64::from(self.height));
        let x1 = x.saturating_add(w).clamp(0, i64::from(self.width));
        let y1 = y.saturating_add(h).clamp(0, i64::from(self.height));
        (x1 > x0 && y1 > y0).then_some((x0 as u32, y0 as u32, x1 as u32, y1 as u32))
    }

    pub fn write_pixels(&self, x: i64, y: i64, w: u32, h: u32, rgba: &[u8]) -> Result<(), String> {
        let expected = (w as usize)
            .checked_mul(h as usize)
            .and_then(|count| count.checked_mul(4));
        if expected != Some(rgba.len()) {
            return Err(format!(
                "{w} × {h} pixels require {expected:?} bytes, received {}",
                rgba.len()
            ));
        }
        let Some((x0, y0, x1, y1)) = self.clip(x, y, i64::from(w), i64::from(h)) else {
            return Ok(());
        };
        self.edit(|pixels, width, _| {
            for row in y0..y1 {
                let source_row = (i64::from(row) - y) as usize;
                let source_start = (source_row * w as usize + (i64::from(x0) - x) as usize) * 4;
                let count = (x1 - x0) as usize * 4;
                let target = ((row * width + x0) * 4) as usize;
                pixels[target..target + count]
                    .copy_from_slice(&rgba[source_start..source_start + count]);
            }
        });
        Ok(())
    }

    pub fn read_pixels(&self, x: i64, y: i64, w: u32, h: u32) -> Vec<u8> {
        let pixels = self
            .pixels
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut out = vec![0u8; w as usize * h as usize * 4];
        if let Some((x0, y0, x1, y1)) = self.clip(x, y, i64::from(w), i64::from(h)) {
            for row in y0..y1 {
                let target = (((i64::from(row) - y) as usize) * w as usize
                    + (i64::from(x0) - x) as usize)
                    * 4;
                let source = ((row * self.width + x0) * 4) as usize;
                let count = (x1 - x0) as usize * 4;
                out[target..target + count].copy_from_slice(&pixels[source..source + count]);
            }
        }
        out
    }

    fn paint(
        &self,
        bounds: (i64, i64, i64, i64),
        color: [u8; 4],
        inside: impl Fn(f32, f32) -> f32,
    ) {
        let Some((x0, y0, x1, y1)) = self.clip(bounds.0, bounds.1, bounds.2, bounds.3) else {
            return;
        };
        self.edit(|pixels, width, _| {
            for y in y0..y1 {
                for x in x0..x1 {
                    let coverage = inside(x as f32 + 0.5, y as f32 + 0.5).clamp(0.0, 1.0);
                    if coverage <= 0.0 {
                        continue;
                    }
                    let mut over = color;
                    over[3] = (f32::from(color[3]) * coverage).round() as u8;
                    let at = ((y * width + x) * 4) as usize;
                    let under = [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]];
                    pixels[at..at + 4].copy_from_slice(&blend(under, over));
                }
            }
        });
    }

    pub fn fill(&self, color: [u8; 4]) {
        self.edit(|pixels, _, _| {
            for pixel in pixels.as_chunks_mut::<4>().0 {
                pixel.copy_from_slice(&color);
            }
        });
    }

    pub fn draw_rectangle(&self, x: f32, y: f32, w: f32, h: f32, color: [u8; 4]) {
        if ![x, y, w, h].into_iter().all(f32::is_finite) || w <= 0.0 || h <= 0.0 {
            return;
        }
        let bounds = (
            x.floor() as i64,
            y.floor() as i64,
            (w.ceil() as i64).saturating_add(1),
            (h.ceil() as i64).saturating_add(1),
        );
        self.paint(bounds, color, |px, py| {
            let cover_x = (px + 0.5).min(x + w) - (px - 0.5).max(x);
            let cover_y = (py + 0.5).min(y + h) - (py - 0.5).max(y);
            cover_x.clamp(0.0, 1.0) * cover_y.clamp(0.0, 1.0)
        });
    }

    pub fn draw_circle(&self, cx: f32, cy: f32, radius: f32, color: [u8; 4]) {
        if ![cx, cy, radius].into_iter().all(f32::is_finite) || radius < 0.0 {
            return;
        }
        let bounds = (
            ((cx - radius).floor() as i64).saturating_sub(1),
            ((cy - radius).floor() as i64).saturating_sub(1),
            ((radius * 2.0).ceil() as i64).saturating_add(3),
            ((radius * 2.0).ceil() as i64).saturating_add(3),
        );
        self.paint(bounds, color, |px, py| {
            radius - ((px - cx).powi(2) + (py - cy).powi(2)).sqrt() + 0.5
        });
    }

    pub fn draw_line(&self, from: (f32, f32), to: (f32, f32), thickness: f32, color: [u8; 4]) {
        if ![from.0, from.1, to.0, to.1, thickness]
            .into_iter()
            .all(f32::is_finite)
        {
            return;
        }
        let half = (thickness * 0.5).max(0.5);
        let bounds = (
            ((from.0.min(to.0) - half).floor() as i64).saturating_sub(1),
            ((from.1.min(to.1) - half).floor() as i64).saturating_sub(1),
            (((from.0 - to.0).abs() + half * 2.0).ceil() as i64).saturating_add(3),
            (((from.1 - to.1).abs() + half * 2.0).ceil() as i64).saturating_add(3),
        );
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let length_sq = (dx * dx + dy * dy).max(1e-6);
        self.paint(bounds, color, |px, py| {
            let t = (((px - from.0) * dx + (py - from.1) * dy) / length_sq).clamp(0.0, 1.0);
            let (nx, ny) = (from.0 + dx * t, from.1 + dy * t);
            half - ((px - nx).powi(2) + (py - ny).powi(2)).sqrt() + 0.5
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extreme_coordinates_are_clipped_without_overflow() {
        let image = create(2, 2);
        image
            .write_pixels(i64::MAX, i64::MAX, 1, 1, &[255; 4])
            .unwrap();
        assert_eq!(image.read_pixels(i64::MAX, i64::MAX, 1, 1), vec![0; 4]);
        assert!(image.write_pixels(0, 0, u32::MAX, u32::MAX, &[]).is_err());
        image.draw_rectangle(f32::MAX, f32::MAX, f32::MAX, f32::MAX, [255; 4]);
        image.draw_circle(f32::MAX, f32::MAX, 1.0, [255; 4]);
        image.draw_line((f32::MAX, f32::MAX), (f32::MAX, f32::MAX), 1.0, [255; 4]);
        assert_eq!(image.read_pixels(0, 0, 2, 2), vec![0; 16]);
        release(image.id);
    }

    #[test]
    fn pixels_are_written_read_and_drawn_on() {
        let image = create(8, 4);
        assert_eq!(by_content(&image.content_id()).unwrap().id, image.id);
        let before = image.revision();
        image.write_pixels(6, 2, 4, 1, &[255; 16]).unwrap();
        assert!(image.revision() > before);
        assert_eq!(image.read_pixels(6, 2, 2, 1), vec![255; 8]);
        assert_eq!(
            image.read_pixels(7, 3, 2, 1),
            vec![0; 8],
            "outside is transparent"
        );
        assert!(image.write_pixels(0, 0, 2, 2, &[0; 3]).is_err());
        image.fill([0, 0, 0, 255]);
        image.draw_rectangle(0.0, 0.0, 2.0, 2.0, [255, 0, 0, 255]);
        assert_eq!(image.read_pixels(1, 1, 1, 1), vec![255, 0, 0, 255]);
        image.draw_circle(5.0, 2.0, 1.5, [0, 255, 0, 128]);
        let half = image.read_pixels(5, 2, 1, 1);
        assert!(half[1] > 100 && half[0] == 0 && half[3] == 255, "{half:?}");
        image.draw_line((0.0, 3.5), (8.0, 3.5), 1.0, [0, 0, 255, 255]);
        assert_eq!(image.read_pixels(4, 3, 1, 1), vec![0, 0, 255, 255]);
        release(image.id);
        assert!(by_content(&image.content_id()).is_none());
    }
}
