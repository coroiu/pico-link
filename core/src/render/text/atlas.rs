//! Reader for the baked `A4F1` atlases (`tools/fontbake/bake.py` documents the
//! layout). Atlases are read in place from flash: nothing here allocates.
//! Malformed data reads as missing glyphs, never as a panic.

const HEADER_LEN: usize = 12;
const RECORD_LEN: usize = 12;
const ASCII_FIRST: u16 = 32;

/// One `A4F1` atlas.
#[derive(Debug, Clone, Copy)]
pub struct Atlas {
    data: &'static [u8],
}

/// One glyph: its box relative to the pen on the baseline, and its coverage.
#[derive(Debug, Clone, Copy)]
pub struct Glyph {
    pub advance: u8,
    pub width: u8,
    pub height: u8,
    pub x_off: i8,
    /// Top of the box relative to the baseline, negative = up.
    pub y_off: i8,
    bits: &'static [u8],
}

impl Glyph {
    /// Coverage `0..=15` at (`col`, `row`) inside the box.
    #[must_use]
    pub fn coverage(&self, col: u8, row: u8) -> u8 {
        let stride = usize::from(self.width.div_ceil(2));
        let byte = self.bits.get(usize::from(row) * stride + usize::from(col / 2)).copied().unwrap_or(0);
        if col % 2 == 0 {
            byte >> 4
        } else {
            byte & 0x0F
        }
    }
}

impl Glyph {
    /// The packed coverage of row `row`: two pixels a byte, the left one in
    /// the high nibble. Empty for a row outside the box.
    #[must_use]
    pub fn row(&self, row: usize) -> &'static [u8] {
        let stride = usize::from(self.width.div_ceil(2));
        self.bits.get(row * stride..(row + 1) * stride).unwrap_or(&[])
    }
}

impl Atlas {
    #[must_use]
    pub const fn new(data: &'static [u8]) -> Self {
        Self { data }
    }

    fn byte(&self, at: usize) -> u8 {
        self.data.get(at).copied().unwrap_or(0)
    }

    fn u16_at(&self, at: usize) -> u16 {
        u16::from_le_bytes([self.byte(at), self.byte(at + 1)])
    }

    #[must_use]
    pub fn ascent(&self) -> i32 {
        i32::from(self.byte(5))
    }

    #[must_use]
    pub fn descent(&self) -> i32 {
        i32::from(self.byte(6))
    }

    #[must_use]
    pub fn line_height(&self) -> i32 {
        i32::from(self.byte(7))
    }

    #[must_use]
    pub fn glyph_count(&self) -> usize {
        usize::from(self.u16_at(8))
    }

    fn codepoint(&self, index: usize) -> u16 {
        self.u16_at(HEADER_LEN + index * RECORD_LEN)
    }

    fn index_of(&self, cp: u16) -> Option<usize> {
        let count = self.glyph_count();
        // ASCII is the contiguous prefix of a full face; a subset face (or
        // anything past ASCII) falls through to the binary search.
        if let Some(direct) = cp.checked_sub(ASCII_FIRST).map(usize::from) {
            if direct < count && self.codepoint(direct) == cp {
                return Some(direct);
            }
        }
        let (mut lo, mut hi) = (0, count);
        while lo < hi {
            let mid = (lo + hi) / 2;
            match self.codepoint(mid).cmp(&cp) {
                core::cmp::Ordering::Less => lo = mid + 1,
                core::cmp::Ordering::Greater => hi = mid,
                core::cmp::Ordering::Equal => return Some(mid),
            }
        }
        None
    }

    /// `None` for a character the atlas does not hold.
    #[must_use]
    pub fn glyph(&self, ch: char) -> Option<Glyph> {
        let cp = u16::try_from(u32::from(ch)).ok()?;
        let at = HEADER_LEN + self.index_of(cp)? * RECORD_LEN;
        let (width, height) = (self.byte(at + 3), self.byte(at + 4));
        let offset = u32::from_le_bytes([self.byte(at + 8), self.byte(at + 9), self.byte(at + 10), self.byte(at + 11)]) as usize;
        let len = usize::from(width.div_ceil(2)) * usize::from(height);
        Some(Glyph {
            advance: self.byte(at + 2),
            width,
            height,
            x_off: i8::from_le_bytes([self.byte(at + 5)]),
            y_off: i8::from_le_bytes([self.byte(at + 6)]),
            bits: self.data.get(offset..offset.checked_add(len)?)?,
        })
    }
}
