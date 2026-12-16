//! Fit the entire desktop scene while preserving the physical proportions.
//! Use the same transform for hit testing and nearest-neighbor presentation.
use crate::panel::{HEIGHT, WIDTH};

pub struct Viewport {
    left: usize,
    top: usize,
    width: usize,
    height: usize,
    stride: usize,
}

impl Viewport {
    pub fn new(width: u32, height: u32) -> Self {
        let ratio = (width as f64 / WIDTH as f64).min(height as f64 / HEIGHT as f64);
        let w = ((WIDTH as f64 * ratio).round() as u32).max(1);
        let h = ((HEIGHT as f64 * ratio).round() as u32).max(1);
        Self {
            left: (width.saturating_sub(w) / 2) as usize,
            top: (height.saturating_sub(h) / 2) as usize,
            width: w as usize,
            height: h as usize,
            stride: width as usize,
        }
    }

    pub fn logical(&self, x: f64, y: f64) -> (f32, f32) {
        (
            ((x - self.left as f64) * WIDTH as f64 / self.width as f64) as f32,
            ((y - self.top as f64) * HEIGHT as f64 / self.height as f64) as f32,
        )
    }

    pub fn scale(&self) -> u32 {
        (self.width as u32).div_ceil(WIDTH).clamp(1, 3)
    }

    pub fn paint(&self, image: &tiny_skia::Pixmap, out: &mut [u32]) {
        let rgb = |p: &tiny_skia::PremultipliedColorU8| {
            u32::from_be_bytes([0, p.red(), p.green(), p.blue()])
        };
        let src = image.pixels();
        let w = image.width() as usize;
        let h = image.height() as usize;
        if self.stride == w && out.len() == src.len() {
            for (d, s) in out.iter_mut().zip(src) {
                *d = rgb(s);
            }
            return;
        }
        out.fill(rgb(&src[0]));
        for y in 0..self.height {
            let offset = (self.top + y) * self.stride + self.left;
            let row = (2 * y + 1) * h / (2 * self.height) * w;
            for (x, pixel) in out[offset..offset + self.width].iter_mut().enumerate() {
                *pixel = rgb(&src[row + (2 * x + 1) * w / (2 * self.width)]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn centers_match_across_scales_and_margins() {
        for (w, h) in [
            (WIDTH, HEIGHT),
            (2 * WIDTH, 2 * HEIGHT),
            (WIDTH + 300, HEIGHT),
            (WIDTH, HEIGHT + 300),
            (731, 495),
        ] {
            let v = Viewport::new(w, h);
            let (x, y) = v.logical(w as f64 / 2., h as f64 / 2.);
            assert!((x - WIDTH as f32 / 2.).abs() <= 1.);
            assert!((y - HEIGHT as f32 / 2.).abs() <= 1.);
            let mut image = tiny_skia::Pixmap::new(4, 2).unwrap();
            image.fill(tiny_skia::Color::WHITE);
            image.pixels_mut()[0] = tiny_skia::PremultipliedColorU8::TRANSPARENT;
            let mut out = vec![0; (w * h) as usize];
            v.paint(&image, &mut out);
            assert_eq!(out[(h / 2 * w + w / 2) as usize], 0xffffff);
            assert_eq!(out[0], 0);
        }
    }
}
