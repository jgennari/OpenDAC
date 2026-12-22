// Five pixels per row, most significant pixel at the left.
// Keep one compact table in the RX image, shared by all OLED views.
pub(super) fn glyph(character: u8) -> &'static [u8; 5] {
    const FIRST: u8 = b'!';
    const LAST: u8 = b'Z';
    const LEN: usize = (LAST - FIRST + 1) as usize;
    const FONT: [[u8; 5]; LEN + 1] = {
        let mut glyphs = [[0; 5]; LEN + 1];
        let mut i = 0;
        while i < glyphs.len() {
            let rows = glyph_rows(if i < LEN { i as u8 + FIRST } else { b'z' });
            let mut y = 0;
            while y < 7 {
                let mut x = 0;
                while x < 5 {
                    glyphs[i][x] |= ((rows[y] >> (4 - x)) & 1) << y;
                    x += 1;
                }
                y += 1;
            }
            i += 1;
        }
        glyphs
    };
    let offset = character.wrapping_sub(FIRST) as usize;
    if offset < LEN {
        &FONT[offset]
    } else if character == 0x7f {
        &[127, 65, 65, 65, 127]
    } else if character == b'z' {
        &FONT[LEN]
    } else {
        &[0; 5]
    }
}

// Normalize music labels to the font alphabet, with zero marking unsupported bytes.
pub(super) fn music_character(byte: u8) -> u8 {
    const PUNCTUATION: u32 = {
        let mut mask = 1; // Space advances without drawing.
        let mut i = 1;
        while i < 32 {
            let rows = glyph_rows(b' ' + i);
            let mut y = 0;
            while y < rows.len() {
                if rows[y] != 0 {
                    mask |= 1 << i;
                }
                y += 1;
            }
            i += 1;
        }
        mask
    };
    let c = byte.to_ascii_uppercase();
    let offset = c.wrapping_sub(b' ');
    if offset < 32 && PUNCTUATION & (1 << offset) != 0 || c.is_ascii_uppercase() {
        c
    } else if c == b'_' {
        b' '
    } else {
        0
    }
}

const fn glyph_rows(character: u8) -> [u8; 7] {
    match character {
        b':' => [0, 0, 4, 0, 4, 0, 0],
        b'0' => [14, 17, 17, 17, 17, 17, 14],
        b'1' => [4, 12, 4, 4, 4, 4, 14],
        b'2' => [14, 17, 1, 2, 4, 8, 31],
        b'3' => [30, 1, 1, 14, 1, 1, 30],
        b'4' => [2, 6, 10, 18, 31, 2, 2],
        b'5' => [31, 16, 16, 30, 1, 1, 30],
        b'6' => [14, 16, 16, 30, 17, 17, 14],
        b'7' => [31, 1, 2, 4, 8, 8, 8],
        b'8' => [14, 17, 17, 14, 17, 17, 14],
        b'9' => [14, 17, 17, 15, 1, 1, 14],
        b'A' => [14, 17, 17, 31, 17, 17, 17],
        b'B' => [30, 17, 17, 30, 17, 17, 30],
        b'C' => [14, 17, 16, 16, 16, 17, 14],
        b'D' => [30, 17, 17, 17, 17, 17, 30],
        b'E' => [31, 16, 16, 30, 16, 16, 31],
        b'F' => [31, 16, 16, 30, 16, 16, 16],
        b'G' => [14, 17, 16, 23, 17, 17, 15],
        b'H' => [17, 17, 17, 31, 17, 17, 17],
        b'I' => [14, 4, 4, 4, 4, 4, 14],
        b'J' => [7, 2, 2, 2, 2, 18, 12],
        b'K' => [17, 18, 20, 24, 20, 18, 17],
        b'L' => [16, 16, 16, 16, 16, 16, 31],
        b'M' => [17, 27, 21, 21, 17, 17, 17],
        b'N' => [17, 25, 21, 19, 17, 17, 17],
        b'O' => [14, 17, 17, 17, 17, 17, 14],
        b'P' => [30, 17, 17, 30, 16, 16, 16],
        b'Q' => [14, 17, 17, 17, 21, 18, 13],
        b'R' => [30, 17, 17, 30, 20, 18, 17],
        b'S' => [15, 16, 16, 14, 1, 1, 30],
        b'T' => [31, 4, 4, 4, 4, 4, 4],
        b'U' => [17, 17, 17, 17, 17, 17, 14],
        b'V' => [17, 17, 17, 17, 17, 10, 4],
        b'W' => [17, 17, 17, 21, 21, 21, 10],
        b'X' => [17, 17, 10, 4, 10, 17, 17],
        b'>' => [16, 8, 4, 2, 4, 8, 16],
        b'/' => [1, 1, 2, 4, 8, 16, 16],
        b'-' => [0, 0, 0, 31, 0, 0, 0],
        b'.' => [0, 0, 0, 0, 0, 12, 12],
        b',' => [0, 0, 0, 0, 6, 4, 8],
        b'!' => [4, 4, 4, 4, 4, 0, 4],
        b'&' => [12, 18, 20, 8, 21, 18, 13],
        b'?' => [14, 17, 1, 2, 4, 0, 4],
        b'Y' => [17, 17, 10, 4, 4, 4, 4],
        b'Z' => [31, 1, 2, 4, 8, 16, 31],
        b'z' => [0, 0, 31, 2, 4, 8, 31],
        b'%' => [25, 26, 2, 4, 8, 11, 19],
        b'#' => [10, 10, 31, 10, 31, 10, 10],
        127 => [31, 17, 17, 17, 17, 17, 31],
        _ => [0; 7],
    }
}

#[test]
fn packed_font_preserves_every_glyph() {
    for byte in 0..=u8::MAX {
        for (x, &column) in glyph(byte).iter().enumerate() {
            for (y, row) in glyph_rows(byte).into_iter().enumerate() {
                assert_eq!((column >> y) & 1, (row >> (4 - x)) & 1, "byte {byte}");
            }
        }
    }
}

#[test]
fn music_ampersand_and_question_mark_have_distinct_pixels() {
    assert_eq!(glyph(b'&'), &[0x36, 0x49, 0x55, 0x22, 0x50]);
    assert_eq!(glyph(b'?'), &[0x02, 0x01, 0x51, 0x09, 0x06]);
}
