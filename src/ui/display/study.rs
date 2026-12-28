// Bitmap rows from the OpenDAC Nano study. See docs/development/052-review.md.
use super::{Framebuffer, Page, Ui};
// Three low bits hold the width, followed by five bits per scan line.
const fn pack<const ROWS: usize, const COUNT: usize, const BYTES: usize>(
    glyphs: [[u8; ROWS]; COUNT],
) -> [[u8; BYTES]; COUNT] {
    let mut table = [[0; BYTES]; COUNT];
    let mut i = 0;
    while i < COUNT {
        let mut bits = glyphs[i][0] as u64;
        let mut row = 1;
        while row < ROWS {
            bits |= (glyphs[i][row] as u64) << (3 + 5 * (row - 1));
            row += 1;
        }
        let bytes = bits.to_le_bytes();
        let mut j = 0;
        while j < BYTES {
            table[i][j] = bytes[j];
            j += 1;
        }
        i += 1;
    }
    table
}
const BODY_ROWS: [[u8; 8]; 62] = [
    [3, 0, 0, 0, 0, 0, 0, 0],        //
    [2, 1, 1, 1, 1, 1, 0, 1],        // !
    [5, 10, 10, 0, 0, 0, 0, 0],      // "
    [5, 10, 10, 31, 10, 10, 31, 10], // #
    [5, 4, 15, 20, 14, 5, 30, 4],    // $
    [5, 24, 25, 2, 4, 8, 19, 3],     // %
    [5, 12, 18, 8, 13, 20, 18, 13],  // &
    [2, 1, 1, 0, 0, 0, 0, 0],        // '
    [5, 2, 4, 8, 8, 8, 4, 2],        // (
    [5, 8, 4, 2, 2, 2, 4, 8],        // )
    [5, 31, 17, 17, 17, 17, 17, 31], // *
    [5, 0, 0, 4, 31, 4, 0, 0],       // +
    [2, 0, 0, 0, 0, 0, 1, 1],        // ,
    [5, 0, 0, 0, 31, 0, 0, 0],       // -
    [2, 0, 0, 0, 0, 0, 1, 1],        // .
    [5, 1, 1, 2, 4, 4, 8, 16],       // /
    [5, 14, 17, 19, 21, 25, 17, 14], // 0
    [5, 4, 12, 4, 4, 4, 4, 14],      // 1
    [5, 14, 17, 1, 2, 4, 8, 31],     // 2
    [5, 30, 1, 1, 14, 1, 1, 30],     // 3
    [5, 2, 6, 10, 18, 31, 2, 2],     // 4
    [5, 31, 16, 16, 30, 1, 1, 30],   // 5
    [5, 14, 16, 16, 30, 17, 17, 14], // 6
    [5, 31, 1, 2, 2, 4, 8, 8],       // 7
    [5, 14, 17, 17, 14, 17, 17, 14], // 8
    [5, 14, 17, 17, 15, 1, 1, 14],   // 9
    [2, 0, 1, 1, 0, 0, 1, 0],        // :
    [2, 0, 1, 1, 0, 1, 1, 2],        // ;
    [5, 31, 17, 17, 17, 17, 17, 31], // <
    [5, 0, 0, 31, 0, 31, 0, 0],      // =
    [5, 31, 17, 17, 17, 17, 17, 31], // >
    [5, 14, 17, 1, 2, 4, 0, 4],      // ?
    [5, 14, 17, 23, 21, 23, 16, 14], // @
    [5, 14, 17, 17, 17, 31, 17, 17], // A
    [5, 30, 17, 17, 30, 17, 17, 30], // B
    [5, 15, 16, 16, 16, 16, 16, 15], // C
    [5, 30, 17, 17, 17, 17, 17, 30], // D
    [5, 31, 16, 16, 30, 16, 16, 31], // E
    [5, 31, 16, 16, 30, 16, 16, 16], // F
    [5, 15, 16, 16, 23, 17, 17, 15], // G
    [5, 17, 17, 17, 31, 17, 17, 17], // H
    [5, 14, 4, 4, 4, 4, 4, 14],      // I
    [5, 7, 1, 1, 1, 1, 17, 14],      // J
    [5, 17, 18, 20, 24, 20, 18, 17], // K
    [5, 16, 16, 16, 16, 16, 16, 31], // L
    [5, 17, 27, 21, 21, 17, 17, 17], // M
    [5, 17, 17, 25, 21, 19, 17, 17], // N
    [5, 14, 17, 17, 17, 17, 17, 14], // O
    [5, 30, 17, 17, 30, 16, 16, 16], // P
    [5, 14, 17, 17, 17, 21, 18, 15], // Q
    [5, 30, 17, 17, 30, 20, 18, 17], // R
    [5, 15, 16, 16, 14, 1, 1, 30],   // S
    [5, 31, 4, 4, 4, 4, 4, 4],       // T
    [5, 17, 17, 17, 17, 17, 17, 14], // U
    [5, 17, 17, 17, 17, 17, 10, 4],  // V
    [5, 17, 17, 17, 21, 21, 21, 10], // W
    [5, 17, 17, 10, 4, 10, 17, 17],  // X
    [5, 17, 17, 10, 4, 4, 4, 4],     // Y
    [5, 31, 1, 2, 4, 8, 16, 31],     // Z
    [5, 0, 0, 0, 0, 0, 0, 21],       // …
    [5, 0, 0, 0, 12, 0, 0, 0],       // •
    [5, 31, 17, 17, 17, 17, 17, 31], // □
];
const SMALL_ROWS: [[u8; 6]; 62] = [
    [3, 0, 0, 0, 0, 0],      //
    [2, 2, 2, 2, 0, 2],      // !
    [4, 10, 10, 0, 0, 0],    // "
    [4, 10, 15, 10, 15, 10], // #
    [4, 15, 9, 9, 9, 15],    // $
    [4, 9, 2, 4, 8, 9],      // %
    [4, 6, 8, 13, 10, 5],    // &
    [2, 2, 2, 0, 0, 0],      // '
    [3, 2, 4, 4, 4, 2],      // (
    [3, 2, 1, 1, 1, 2],      // )
    [4, 15, 9, 9, 9, 15],    // *
    [4, 0, 4, 14, 4, 0],     // +
    [2, 0, 0, 0, 1, 2],      // ,
    [4, 0, 0, 14, 0, 0],     // -
    [2, 0, 0, 0, 0, 2],      // .
    [4, 1, 2, 2, 4, 8],      // /
    [4, 6, 9, 9, 9, 6],      // 0
    [3, 2, 6, 2, 2, 7],      // 1
    [4, 14, 1, 6, 8, 15],    // 2
    [4, 14, 1, 6, 1, 14],    // 3
    [4, 9, 9, 15, 1, 1],     // 4
    [4, 15, 8, 14, 1, 14],   // 5
    [4, 6, 8, 14, 9, 6],     // 6
    [4, 15, 1, 2, 2, 4],     // 7
    [4, 6, 9, 6, 9, 6],      // 8
    [4, 6, 9, 7, 1, 6],      // 9
    [2, 0, 2, 0, 2, 0],      // :
    [4, 15, 9, 9, 9, 15],    // ;
    [4, 15, 9, 9, 9, 15],    // <
    [4, 15, 9, 9, 9, 15],    // =
    [4, 15, 9, 9, 9, 15],    // >
    [4, 14, 1, 2, 0, 2],     // ?
    [4, 15, 9, 9, 9, 15],    // @
    [4, 6, 9, 9, 15, 9],     // A
    [4, 14, 9, 14, 9, 14],   // B
    [4, 7, 8, 8, 8, 7],      // C
    [4, 14, 9, 9, 9, 14],    // D
    [4, 15, 8, 14, 8, 15],   // E
    [4, 15, 8, 14, 8, 8],    // F
    [4, 7, 8, 11, 9, 7],     // G
    [4, 9, 9, 15, 9, 9],     // H
    [3, 7, 2, 2, 2, 7],      // I
    [4, 3, 1, 1, 9, 6],      // J
    [4, 9, 10, 12, 10, 9],   // K
    [4, 8, 8, 8, 8, 15],     // L
    [5, 17, 27, 21, 17, 17], // M
    [4, 9, 13, 11, 9, 9],    // N
    [4, 6, 9, 9, 9, 6],      // O
    [4, 14, 9, 14, 8, 8],    // P
    [4, 6, 9, 9, 11, 7],     // Q
    [4, 14, 9, 14, 10, 9],   // R
    [4, 7, 8, 6, 1, 14],     // S
    [3, 7, 2, 2, 2, 2],      // T
    [4, 9, 9, 9, 9, 6],      // U
    [5, 17, 17, 17, 10, 4],  // V
    [5, 17, 17, 21, 21, 10], // W
    [4, 9, 9, 6, 9, 9],      // X
    [3, 5, 5, 2, 2, 2],      // Y
    [4, 15, 1, 2, 4, 15],    // Z
    [5, 0, 0, 0, 0, 21],     // …
    [4, 0, 0, 4, 0, 0],      // •
    [4, 15, 9, 9, 9, 15],    // □
];
const BODY: [[u8; 5]; 62] = pack(BODY_ROWS);
const SMALL: [[u8; 4]; 62] = pack(SMALL_ROWS);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum Icon {
    Note,
    Folder,
    Disc,
    Artist,
    Play,
    Pause,
    Volume,
    Mute,
    Open,
    Sd,
    Wave,
    Usb,
    Sliders,
    DiscLarge,
}

pub(in crate::ui) fn symbol(f: &mut Framebuffer, x: usize, y: usize, icon: Icon, z: usize) {
    // Small icon rows follow the discriminant order above.
    const ROWS: [[u8; 7]; Icon::DiscLarge as usize] = [
        [14, 11, 8, 8, 56, 120, 48],   // Note
        [0, 48, 72, 127, 65, 65, 127], // Folder
        [28, 34, 65, 73, 65, 34, 28],  // Disc
        [28, 34, 34, 28, 0, 62, 65],   // Artist
        [32, 48, 60, 63, 60, 48, 32],  // Play
        [54, 54, 54, 54, 54, 54, 54],  // Pause
        [8, 25, 58, 122, 58, 25, 8],   // Volume
        [8, 24, 61, 122, 61, 24, 8],   // Mute
        [24, 12, 6, 3, 6, 12, 24],     // Open
        [30, 42, 90, 66, 66, 66, 126], // Sd
        [0, 32, 80, 73, 5, 2, 0],      // Wave
        [8, 28, 9, 75, 42, 8, 28],     // Usb
        [32, 127, 32, 0, 4, 127, 4],   // Sliders
    ];
    if icon == Icon::DiscLarge {
        const DISC: [u32; 17] = [
            1984, 6192, 8200, 19460, 36866, 73729, 66433, 66625, 66881, 66625, 66433, 65545, 32786,
            16484, 8200, 6192, 1984,
        ];
        for (j, row) in DISC.into_iter().enumerate() {
            blit(f, x, y + j, 17, row, 1);
        }
    } else {
        let width = if icon == Icon::Open { 5 } else { 7 };
        for (j, &row) in ROWS[icon as usize].iter().enumerate() {
            blit(f, x, y + j * z, width, u32::from(row), z);
        }
    }
}

// A glyph spans at most three bytes of one OLED scan line. Merge its ink
// in one pass so painting a full card stays within the audio service interval.
fn blit(f: &mut Framebuffer, x: usize, y: usize, w: usize, mut row: u32, z: usize) {
    if x >= 128 || y >= 32 || row == 0 {
        return;
    }
    let mut width = w;
    if z == 2 {
        let mut doubled = 0;
        for i in 0..w {
            doubled |= (((row >> i) & 1) * 3) << (2 * i);
        }
        row = doubled;
        width *= 2;
    }
    let bits = row << (32 - width - x % 8);
    let bytes = bits.to_be_bytes();
    let count = (width + x % 8).div_ceil(8).min(16 - x / 8);
    for dy in 0..z.min(32 - y) {
        let start = (y + dy) * 16 + x / 8;
        for (dst, src) in f.bytes[start..start + count].iter_mut().zip(bytes) {
            *dst |= src;
        }
    }
}
const ELLIPSIS: u8 = 0x80;
fn letter(c: u8, small: bool) -> &'static [u8] {
    const BRACKETS: [[u8; 5]; 6] = pack([
        [3, 7, 4, 4, 4, 4, 4, 7],   // [
        [5, 16, 16, 8, 4, 2, 1, 1], // backslash
        [3, 7, 1, 1, 1, 1, 1, 7],   // ]
        [5, 4, 10, 17, 0, 0, 0, 0], // ^
        [5, 0, 0, 0, 0, 0, 0, 31],  // _
        [2, 2, 1, 0, 0, 0, 0, 0],   // backtick
    ]);
    const BRACES: [[u8; 5]; 4] = pack([
        [4, 3, 4, 4, 8, 4, 4, 3],   // {
        [1, 1, 1, 1, 1, 1, 1, 1],   // |
        [4, 12, 2, 2, 1, 2, 2, 12], // }
        [5, 0, 0, 9, 22, 0, 0, 0],  // ~
    ]);
    let i = match c.to_ascii_uppercase() {
        b' '..=b'Z' => usize::from(c.to_ascii_uppercase() - 32),
        b'['..=b'`' if !small => return &BRACKETS[usize::from(c - b'[')],
        b'{'..=b'~' if !small => return &BRACES[usize::from(c - b'{')],
        b'_' => 0,
        ELLIPSIS => 59,
        0x81 => 60,
        _ => 61,
    };
    if small { &SMALL[i] } else { &BODY[i] }
}
fn scanlines(glyph: &[u8], small: bool) -> impl Iterator<Item = u8> {
    let mut bits = u64::from(u32::from_le_bytes([glyph[0], glyph[1], glyph[2], glyph[3]]));
    if !small {
        bits |= u64::from(glyph[4]) << 32;
    }
    bits >>= 3;
    (0..if small { 5 } else { 7 }).map(move |_| {
        let row = bits as u8 & 31;
        bits >>= 5;
        row
    })
}
pub(super) fn pitch(c: u8, small: bool) -> usize {
    usize::from(letter(c, small)[0] & 7) + 1
}
pub(in crate::ui) fn measure(text: &[u8], small: bool) -> usize {
    text.iter()
        .map(|&c| pitch(c, small))
        .sum::<usize>()
        .saturating_sub(1)
}
pub(in crate::ui) fn ink(
    f: &mut Framebuffer,
    mut x: usize,
    y: usize,
    text: &[u8],
    small: bool,
    z: usize,
) -> usize {
    for &c in text {
        let l = letter(c, small);
        let w = (l[0] & 7) as usize;
        for (j, bits) in scanlines(l, small).enumerate() {
            blit(f, x, y + j * z, w, u32::from(bits), z);
        }
        x += (w + 1) * z;
    }
    x
}
pub(super) fn pan(f: &mut Framebuffer, x: isize, y: usize, c: u8, right: usize) {
    let l = letter(c, false);
    let width = l[0] & 7;
    let left = x.max(13);
    let right = (x + isize::from(width)).min(right as isize);
    for (j, bits) in scanlines(l, false).enumerate() {
        for col in left..right {
            if bits & (1 << (width - (col - x) as u8 - 1)) != 0 {
                f.set(col as usize, y + j, true);
            }
        }
    }
}
// Retain the version suffix in the first frame, before the marquee starts.
pub(super) fn compact(
    f: &mut Framebuffer,
    mut x: usize,
    y: usize,
    t: &[u8],
    w: usize,
    small: bool,
) -> usize {
    if measure(t, small) <= w {
        return ink(f, x, y, t, small, 1);
    }
    if w < 5 {
        return x;
    }
    let mut end = t.len();
    let mut used = 0;
    while end > 0 {
        let next = used + pitch(t[end - 1], small);
        if (next - 1) * 100 >= w * 37 {
            break;
        }
        used = next;
        end -= 1;
    }
    used += pitch(ELLIPSIS, small);
    let mut n = 0;
    while n < end && used + pitch(t[n], small) <= w + 1 {
        used += pitch(t[n], small);
        n += 1
    }
    while n > 0 && t[n - 1] == b' ' {
        n -= 1
    }
    while end < t.len() && t[end] == b' ' {
        end += 1
    }
    x = ink(f, x, y, &t[..n], small, 1);
    x = ink(f, x, y, &[ELLIPSIS], small, 1);
    ink(f, x, y, &t[end..], small, 1)
}
pub(super) fn caption(f: &mut Framebuffer, x: usize, y: usize, t: &[u8], w: usize) {
    compact(f, x, y, t, w, true);
}
pub(super) fn heading(f: &mut Framebuffer, ui: &Ui, title: &[u8], side: &[u8]) {
    serviced_heading(f, ui, (title, side), None, None, None, &mut || {})
}
pub(super) fn serviced_heading(
    f: &mut Framebuffer,
    ui: &Ui,
    (title, side): (&[u8], &[u8]),
    kind: Option<Icon>,
    dots: Option<(usize, usize)>,
    progress: Option<(u32, u32)>,
    service: &mut dyn FnMut(),
) {
    let mut x = 2;
    if let Some(kind) = kind {
        symbol(f, 2, 0, kind, 1);
        x = 13;
    }
    let mut end = ui.header_right(f);
    if let Some((idx, n)) = dots {
        end -= n * 6 - 1;
        for i in 0..n {
            let p = end + 6 * i;
            if idx == i {
                f.fill(p, 0, 5, 5, true)
            } else {
                f.fill(p + 1, 2, 3, 1, true)
            }
        }
    } else {
        end = end.saturating_sub(measure(side, true));
        ink(f, end, 0, side, true, 1);
    }
    service();
    // Settings editors can drop the divider to fit the full setting name.
    let gap = if ui.page == Page::EditSetting { 3 } else { 12 };
    let after = compact(f, x, 0, title, end.saturating_sub(x + gap), true);
    service();
    if end > after + 10 {
        let left = after + 3;
        let w = end - after - 7;
        f.fill(left, 2, w, 1, true);
        if w >= 12
            && let Some((elapsed, total)) = progress
            && total != 0
        {
            let p = super::super::music::progress_pixels(elapsed, total, w - 3);
            f.fill(left, 1, p, 3, true);
            f.fill(left + p + 1, 0, 1, 5, true);
            f.fill(left + p, 1, 3, 3, true);
        }
    }
}
const CARD_LEFT: usize = 24;
const CARD_TITLE_WIDTH: usize = 94;
const CARD_CAPTION_WIDTH: usize = 91;

fn card_caption<'a>(sub: &'a [u8], song: &'a str) -> impl Iterator<Item = u8> + Clone + 'a {
    sub.iter()
        .copied()
        .chain(
            b"  "
                .iter()
                .copied()
                .take(if song.is_empty() { 0 } else { 2 }),
        )
        .chain(super::music_characters(song))
}

fn card_tail(label: impl Iterator<Item = u8>, scale: usize, width: usize) -> usize {
    let pixels = label
        .map(|c| pitch(c, true))
        .sum::<usize>()
        .saturating_sub(1);
    (pixels * scale).saturating_sub(width)
}

pub(super) fn card_scroll_changed(
    title: &[u8],
    sub: &[u8],
    song: &str,
    from: usize,
    to: usize,
) -> bool {
    [
        card_tail(title.iter().copied(), 2, CARD_TITLE_WIDTH),
        card_tail(card_caption(sub, song), 1, CARD_CAPTION_WIDTH),
    ]
    .into_iter()
    .any(|tail| super::marquee_offset(from, tail) != super::marquee_offset(to, tail))
}

fn card_marquee(
    f: &mut Framebuffer,
    label: impl Iterator<Item = u8> + Clone,
    (y, scale, width): (usize, usize, usize),
    step: usize,
    ellipsis: bool,
    service: &mut dyn FnMut(),
) {
    let tail = card_tail(label.clone(), scale, width);
    let offset = super::marquee_offset(step, tail);
    let right = CARD_LEFT + width;
    // While stationary, fit only whole letters and any trailing ellipsis.
    let reserve = if ellipsis {
        pitch(ELLIPSIS, true) * scale
    } else {
        0
    };
    let mut x = CARD_LEFT as isize - offset.unwrap_or(0) as isize;
    for (i, c) in label.enumerate() {
        let next = x + (pitch(c, true) * scale) as isize;
        if x >= right as isize {
            break;
        }
        let glyph_right = next - scale as isize;
        if tail != 0 && offset.is_none() && glyph_right as usize + reserve > right {
            if ellipsis {
                ink(f, x as usize, y, &[ELLIPSIS], true, scale);
            }
            break;
        }
        if glyph_right > CARD_LEFT as isize {
            if x >= CARD_LEFT as isize && glyph_right <= right as isize {
                ink(f, x as usize, y, &[c], true, scale);
            } else {
                let glyph = letter(c, true);
                let visible = (x.max(CARD_LEFT as isize)..glyph_right.min(right as isize))
                    .map(|col| (col as usize, ((col - x) as usize / scale) as u8));
                for (row, bits) in scanlines(glyph, true).enumerate() {
                    for (col, source) in visible.clone() {
                        if bits & (1 << ((glyph[0] & 7) - source - 1)) != 0 {
                            f.fill(col, y + row * scale, 1, scale, true);
                        }
                    }
                }
            }
        }
        if i.is_multiple_of(2) {
            service();
        }
        x = next;
    }
}

pub(super) fn serviced_card(
    f: &mut Framebuffer,
    ui: &Ui,
    (area, dots): (&[u8], (usize, usize)),
    (title, sub): (&[u8], &[u8]),
    icon: Icon,
    (progress, song): (Option<(u32, u32)>, &str),
    service: &mut dyn FnMut(),
) {
    serviced_heading(f, ui, (area, b""), None, Some(dots), progress, service);
    service();
    card_body(f, ui, (title, sub), icon, song, service);
}

pub(super) fn card_body(
    f: &mut Framebuffer,
    ui: &Ui,
    (title, sub): (&[u8], &[u8]),
    icon: Icon,
    song: &str,
    service: &mut dyn FnMut(),
) {
    if icon == Icon::Disc {
        symbol(f, 1, 10, Icon::DiscLarge, 1)
    } else {
        symbol(f, 3, 12, icon, 2)
    }
    service();
    if let Some(step) = ui.nav_card_step() {
        card_marquee(
            f,
            title.iter().copied(),
            (9, 2, CARD_TITLE_WIDTH),
            step,
            ui.page != Page::Settings,
            service,
        );
        service();
        card_marquee(
            f,
            card_caption(sub, song),
            (24, 1, CARD_CAPTION_WIDTH),
            step,
            true,
            service,
        );
    } else {
        if measure(title, true) * 2 <= 94 {
            ink(f, CARD_LEFT, 9, title, true, 2);
        } else {
            ink(f, CARD_LEFT, 11, title, false, 1);
        }
        service();
        caption(f, CARD_LEFT, 24, sub, CARD_CAPTION_WIDTH);
    }
    symbol(f, 121, 16, Icon::Open, 1);
}
pub(super) fn notice(
    f: &mut Framebuffer,
    ui: &Ui,
    (title, badge): (&[u8], &[u8]),
    main: &[u8],
    action: &[u8],
    icon: Icon,
) {
    serviced_notice(f, ui, (title, badge), main, action, icon, &mut || {});
}

pub(super) fn serviced_notice(
    f: &mut Framebuffer,
    ui: &Ui,
    (title, badge): (&[u8], &[u8]),
    main: &[u8],
    action: &[u8],
    icon: Icon,
    service: &mut dyn FnMut(),
) {
    heading(f, ui, title, badge);
    service();
    symbol(f, 2, 12, icon, 2);
    service();
    compact(f, 22, 10, main, 105, false);
    service();
    caption(f, 22, 24, action, 105);
}

#[test]
fn packed_glyphs_preserve_widths_and_scanlines() {
    let alphabet = (b' '..=b'Z').chain([ELLIPSIS, 0x81, 0x7f]);
    for (c, (body, small)) in alphabet.zip(BODY_ROWS.iter().zip(&SMALL_ROWS)) {
        for (is_small, rows) in [(false, body.as_slice()), (true, small.as_slice())] {
            assert_eq!(pitch(c, is_small), usize::from(rows[0]) + 1);
            assert!(scanlines(letter(c, is_small), is_small).eq(rows[1..].iter().copied()));
        }
    }
}
