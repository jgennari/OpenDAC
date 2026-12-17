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
        // The horizontal sampling map is identical on every scan line.
        let columns: Vec<_> = (0..self.width)
            .map(|x| (2 * x + 1) * w / (2 * self.width))
            .collect();
        let (top, rest) = out.split_at_mut(self.top * self.stride);
        let (scene, bottom) = rest.split_at_mut(self.height * self.stride);
        for (y, output_row) in scene.chunks_exact_mut(self.stride).enumerate() {
            let (left, rest) = output_row.split_at_mut(self.left);
            let (pixels, right) = rest.split_at_mut(self.width);
            let row = (2 * y + 1) * h / (2 * self.height) * w;
            for (pixel, &column) in pixels.iter_mut().zip(&columns) {
                *pixel = rgb(&src[row + column]);
            }
            left.fill(pixels[0]);
            right.fill(pixels[self.width - 1]);
        }
        for row in top.chunks_exact_mut(self.stride) {
            row.copy_from_slice(&scene[..self.stride]);
        }
        for row in bottom.chunks_exact_mut(self.stride) {
            row.copy_from_slice(&scene[scene.len() - self.stride..]);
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

    #[test]
    fn margins_extend_the_nearest_rendered_edges() {
        let mut image = tiny_skia::Pixmap::new(2, 2).unwrap();
        for (pixel, red) in image.pixels_mut().iter_mut().zip(1..=4) {
            *pixel = tiny_skia::PremultipliedColorU8::from_rgba(red, 0, 0, 255).unwrap();
        }
        let [a, b, c, d] = [0x010000, 0x020000, 0x030000, 0x040000];

        let mut wide = [0; 16];
        Viewport::new(8, 2).paint(&image, &mut wide);
        assert_eq!(wide, [a, a, a, a, b, b, b, b, c, c, c, c, d, d, d, d]);

        let mut tall = [0; 25];
        Viewport::new(5, 5).paint(&image, &mut tall);
        let top = [a, a, b, b, b];
        let bottom = [c, c, d, d, d];
        assert_eq!(tall.as_slice(), [top, top, bottom, bottom, bottom].concat());
    }
}
