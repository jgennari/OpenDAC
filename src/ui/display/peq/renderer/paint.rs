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
    FONT[match byte.to_ascii_uppercase() {
        b' '..=b'Z' => usize::from(byte.to_ascii_uppercase() - b' '),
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
    pub fn pixel(&mut self, x: usize, y: usize, lit: bool) {
        let byte = &mut self.0[y * 16 + x / 8];
        let mask = 0x80 >> (x % 8);
        if lit {
            *byte |= mask;
        } else {
            *byte &= !mask;
        }
    }

    pub fn fill(&mut self, x: usize, y: usize, width: usize, height: usize, lit: bool) {
        let end = x + width;
        let mut column = x;
        while column < end {
            let count = (8 - column % 8).min(end - column);
            let mask = (0xff << (8 - count)) >> (column % 8);
            for row in y..y + height {
                let byte = &mut self.0[row * 16 + column / 8];
                if lit {
                    *byte |= mask;
                } else {
                    *byte &= !mask;
                }
            }
            column += count;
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
        self.0[6 * 16..7 * 16].fill(0xff);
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
