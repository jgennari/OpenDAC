//! Drawing primitives for the packed OLED buffer used by the EQ module.

use super::small_font::SMALL_ROWS;

const fn pack() -> [u32; 62] {
    let mut table = [0; 62];
    let mut i = 0;
    while i < table.len() {
        table[i] = SMALL_ROWS[i][0] as u32;
        let mut row = 1;
        while row < 6 {
            table[i] |= (SMALL_ROWS[i][row] as u32) << (3 + 5 * (row - 1));
            row += 1;
        }
        i += 1;
    }
    table
}

pub(super) const ELLIPSIS: u8 = 0x80;

fn glyph(byte: u8) -> u32 {
    const FONT: [u32; 62] = pack();
    let byte = byte.to_ascii_uppercase();
    FONT[match byte {
        b' '..=b'Z' => usize::from(byte - b' '),
        b'_' => 0,
        ELLIPSIS => 59,
        0x81 => 60,
        _ => 61,
    }]
}

pub fn pitch(byte: u8) -> usize {
    (glyph(byte) & 7) as usize + 1
}

pub(super) fn measure(text: &[u8]) -> usize {
    text.iter()
        .map(|&byte| pitch(byte))
        .sum::<usize>()
        .saturating_sub(1)
}

pub(super) struct Canvas<'a>(pub &'a mut [u8; 512]);

impl Canvas<'_> {
    pub fn caption(&mut self, mut x: usize, y: usize, text: &[u8], width: usize) {
        if measure(text) <= width {
            self.ink(x, y, text, 1);
            return;
        }
        if width < 5 {
            return;
        }
        let mut end = text.len();
        let mut used = 0;
        while end > 0 {
            let next = used + pitch(text[end - 1]);
            if (next - 1) * 100 >= width * 37 {
                break;
            }
            used = next;
            end -= 1;
        }
        used += pitch(ELLIPSIS);
        let mut start = 0;
        while start < end && used + pitch(text[start]) <= width + 1 {
            used += pitch(text[start]);
            start += 1;
        }
        while start > 0 && text[start - 1] == b' ' {
            start -= 1;
        }
        while end < text.len() && text[end] == b' ' {
            end += 1;
        }
        x = self.ink(x, y, &text[..start], 1);
        x = self.ink(x, y, &[ELLIPSIS], 1);
        self.ink(x, y, &text[end..], 1);
    }

    pub fn pixel(&mut self, x: usize, y: usize) {
        self.0[y * 16 + x / 8] |= 0x80 >> (x % 8);
    }

    pub fn vertical(&mut self, x: usize, top: usize, bottom: usize) {
        let mask = 0x80 >> (x % 8);
        for y in top..=bottom {
            self.0[y * 16 + x / 8] |= mask;
        }
    }

    pub fn marker(&mut self, x: usize, y: usize, enabled: bool) {
        let shift = 11 - x % 8;
        let [left, right] = (31u16 << shift).to_be_bytes();
        for (line, bits) in [31u16, 17, if enabled { 21 } else { 17 }, 17, 31]
            .into_iter()
            .enumerate()
        {
            let [first, second] = (bits << shift).to_be_bytes();
            let index = (y + line) * 16 + x / 8;
            self.0[index] = (self.0[index] & !left) | first;
            if right != 0 {
                self.0[index + 1] = (self.0[index + 1] & !right) | second;
            }
        }
    }

    pub fn invert(&mut self, y: usize, height: usize) {
        for byte in &mut self.0[y * 16..(y + height) * 16] {
            *byte = !*byte;
        }
    }

    pub fn header_chip(&mut self, x: usize) {
        for row in self.0.chunks_exact_mut(16).take(6) {
            row[x / 8] ^= 0xff >> (x % 8);
            for byte in &mut row[x / 8 + 1..] {
                *byte = !*byte;
            }
        }
    }

    pub fn ink(&mut self, mut x: usize, y: usize, text: &[u8], scale: usize) -> usize {
        for &byte in text {
            let glyph = glyph(byte);
            let width = (glyph & 7) as usize;
            let mut rows = glyph >> 3;
            for line in 0..5 {
                self.blit(x, y + line * scale, width, rows & 31, scale);
                rows >>= 5;
            }
            x += (width + 1) * scale;
        }
        x
    }

    fn blit(&mut self, x: usize, y: usize, mut width: usize, mut bits: u32, scale: usize) {
        if x >= 128 || y >= 32 || bits == 0 {
            return;
        }
        if scale == 2 {
            let mut doubled = 0;
            for bit in 0..width {
                doubled |= (((bits >> bit) & 1) * 3) << (2 * bit);
            }
            bits = doubled;
            width *= 2;
        }
        let bytes = (bits << (32 - width - x % 8)).to_be_bytes();
        let count = (width + x % 8).div_ceil(8).min(16 - x / 8);
        for row in y..(y + scale).min(32) {
            let start = row * 16 + x / 8;
            for (dest, source) in self.0[start..start + count].iter_mut().zip(bytes) {
                *dest |= source;
            }
        }
    }

    pub fn body_star(&mut self, x: usize, y: usize) {
        for (line, row) in [31, 17, 17, 17, 17, 17, 31].into_iter().enumerate() {
            self.blit(x, y + line, 5, row, 1);
        }
    }

    pub fn marked(&mut self, y: usize, text: &[u8], focus: bool) {
        self.ink(2, y + 1, text, 1);
        if focus {
            self.invert(y, 7);
        }
    }
}
