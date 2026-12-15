pub const LOGICAL_WIDTH: usize = 320;
pub const LOGICAL_HEIGHT: usize = 200;
pub const FONT_BYTES: usize = 1160;

pub struct BitmapFont {
    bytes: [u8; FONT_BYTES],
}

pub struct Glyph<'a> {
    pub rows: &'a [u8],
    pub advance: usize,
}

impl Glyph<'_> {
    pub fn pixels(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.rows.iter().enumerate().flat_map(|(row, mask)| {
            (0..8).filter_map(move |col| (mask & (0x80 >> col) != 0).then_some((col, row)))
        })
    }
}

impl BitmapFont {
    pub fn new(bytes: &[u8]) -> Result<Self, String> {
        let bytes: [u8; FONT_BYTES] = bytes
            .try_into()
            .map_err(|_| "Expected 116 ten-byte font records.")?;
        if bytes
            .chunks_exact(10)
            .any(|glyph| !(1..=9).contains(&glyph[9]))
        {
            return Err("Font advance must be in 1..9.".to_owned());
        }
        Ok(Self { bytes })
    }

    pub fn advance(&self, code: u8) -> Option<usize> {
        let index = code.checked_sub(32)? as usize;
        self.bytes
            .get(index * 10 + 9)
            .map(|width| usize::from(*width))
    }

    pub fn glyph(&self, code: u8) -> Option<Glyph<'_>> {
        let advance = self.advance(code)?;
        let record = usize::from(code - 32) * 10;
        Some(Glyph {
            rows: &self.bytes[record..record + 9],
            advance,
        })
    }

    /// The font record for `letter`: its Latin-1 code when the font has one,
    /// else the code the main font's character map gives it.
    pub fn code(&self, letter: char) -> Option<u8> {
        if let Ok(code) = u8::try_from(u32::from(letter)) {
            if self.glyph(code).is_some() {
                return Some(code);
            }
        }
        crate::modern::code(letter).filter(|&code| self.glyph(code).is_some())
    }

    pub fn draw(
        &self,
        pixels: &mut [u8; 64000],
        code: u8,
        colour: u8,
        x: i32,
        y: i32,
        clip_y: std::ops::Range<i32>,
    ) -> Result<usize, String> {
        let glyph = self
            .glyph(code)
            .ok_or_else(|| format!("Unsupported FFE font byte {code:#x}"))?;
        if clip_y.start < 0 || clip_y.end > 200 || clip_y.start > clip_y.end {
            return Err("Invalid text clip range.".to_owned());
        }
        if y >= 200 || y >= clip_y.end {
            return Ok(0);
        }
        for (col, row) in glyph.pixels() {
            let Some(py) = y.checked_add(row as i32) else {
                continue;
            };
            if !clip_y.contains(&py) {
                continue;
            }
            let Some(px) = x.checked_add(col as i32) else {
                continue;
            };
            if (0..320).contains(&px) {
                pixels[py as usize * 320 + px as usize] = colour;
            }
        }
        Ok(glyph.advance)
    }

    pub fn width(&self, text: &str) -> Result<usize, String> {
        text.chars().try_fold(0, |total, letter| {
            let code = self
                .code(letter)
                .ok_or_else(|| format!("Unsupported FFE font character {letter:?}"))?;
            self.advance(code)
                .map(|advance| total + advance)
                .ok_or_else(|| format!("Unsupported FFE font byte {code:#x}"))
        })
    }
}

pub struct IndexedImage {
    width: usize,
    height: usize,
    offset: [i16; 2],
    masked_zero: bool,
    indices: Vec<u8>,
}

impl IndexedImage {
    pub fn new(
        width: u32,
        height: u32,
        offset: [i16; 2],
        masked_zero: bool,
        indices: &[u8],
    ) -> Result<Self, String> {
        if width == 0
            || width > 320
            || height == 0
            || height > 255
            || u64::from(width) * u64::from(height) != indices.len() as u64
            || indices.iter().any(|index| *index >= 128)
        {
            return Err("Expected a bounded bitmap using the fixed low palette.".to_owned());
        }
        Ok(Self {
            width: width as usize,
            height: height as usize,
            offset,
            masked_zero,
            indices: indices.to_vec(),
        })
    }

    /// The bitmap's width in pixels.
    pub fn width(&self) -> usize {
        self.width
    }

    /// Placement metadata for replacement art, without exposing indexed bitmap pixels.
    pub fn bounds(&self, x: i32, y: i32) -> [i32; 4] {
        [
            x + i32::from(self.offset[0]),
            y + i32::from(self.offset[1]),
            self.width as i32,
            self.height as i32,
        ]
    }

    /// Blit a cached indexed bitmap straight into a 32-bit logical frame, as
    /// the docked screens' buttons and arrows are drawn after the palette pass.
    pub fn blit_rgb(&self, frame: &mut [u32], palette: &[u32; 128], x: i32, y: i32) {
        self.blit_over(frame, palette, x, y, &[]);
    }

    /// [`Self::blit_rgb`] over replaceable art. Modern graphics shows its larger
    /// backdrop wherever a frame pixel equals the original's `behind`, so a pixel of
    /// this bitmap with that very colour is written one step of blue away: without
    /// that the backdrop shows through the bitmap in specks.
    pub fn blit_over(
        &self,
        frame: &mut [u32],
        palette: &[u32; 128],
        x: i32,
        y: i32,
        behind: &[u32],
    ) {
        for row in 0..self.height {
            let py = i64::from(y) + i64::from(self.offset[1]) + row as i64;
            if !(0..200).contains(&py) {
                continue;
            }
            for col in 0..self.width {
                let px = i64::from(x) + i64::from(self.offset[0]) + col as i64;
                if !(0..320).contains(&px) {
                    continue;
                }
                let index = self.indices[row * self.width + col];
                if index != 0 || !self.masked_zero {
                    let at = py as usize * 320 + px as usize;
                    let colour = palette[usize::from(index)];
                    frame[at] = colour ^ u32::from(behind.get(at) == Some(&colour));
                }
            }
        }
    }

    /// The raw low-palette indices, row-major.
    pub fn indices(&self) -> &[u8] {
        &self.indices
    }

    /// The image's dimensions.
    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    pub fn blit(&self, pixels: &mut [u8; 64000], x: i32, y: i32) {
        for row in 0..self.height {
            let py = i64::from(y) + i64::from(self.offset[1]) + row as i64;
            if !(0..200).contains(&py) {
                continue;
            }
            for col in 0..self.width {
                let px = i64::from(x) + i64::from(self.offset[0]) + col as i64;
                if !(0..320).contains(&px) {
                    continue;
                }
                let index = self.indices[row * self.width + col];
                if index != 0 || !self.masked_zero {
                    pixels[py as usize * 320 + px as usize] = index;
                }
            }
        }
    }

    /// Blit straight into a palette-expanded logical frame (the navigation list's
    /// marker is drawn after the flight view, which is already in RGB).
    pub fn blit_colours(&self, pixels: &mut [u32], palette: &[u32; 128], x: i32, y: i32) {
        self.blit_rgb(pixels, palette, x, y);
    }

    /// F1622's clipped blit: the same image, but only rows at or below `ymin`
    /// (F270 grows each gauge bar upward from the bottom by raising `ymin`).
    pub fn blit_clipped(&self, pixels: &mut [u8; 64000], x: i32, y: i32, ymin: i32) {
        for row in 0..self.height {
            let py = i64::from(y) + i64::from(self.offset[1]) + row as i64;
            if !(0..200).contains(&py) || py < i64::from(ymin) {
                continue;
            }
            for col in 0..self.width {
                let px = i64::from(x) + i64::from(self.offset[0]) + col as i64;
                if !(0..320).contains(&px) {
                    continue;
                }
                let index = self.indices[row * self.width + col];
                if index != 0 || !self.masked_zero {
                    pixels[py as usize * 320 + px as usize] = index;
                }
            }
        }
    }
}

pub fn palette_rgb6(bytes: &[u8]) -> Result<[u32; 128], String> {
    if bytes.len() != 384 || bytes.iter().any(|component| *component > 63) {
        return Err("Expected 128 six-bit RGB palette entries.".to_owned());
    }
    Ok(std::array::from_fn(|i| {
        (u32::from(bytes[i * 3]) << 18)
            | (u32::from(bytes[i * 3 + 1]) << 10)
            | (u32::from(bytes[i * 3 + 2]) << 2)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bitmap_over_a_backdrop_never_repeats_its_colour() {
        let mut palette = [0; 128];
        palette[1] = 0x606060;
        palette[2] = 0x909090;
        let image = IndexedImage::new(2, 1, [0, 0], true, &[1, 2]).unwrap();
        let behind = vec![0x606060; 320];
        let mut frame = behind.clone();
        image.blit_over(&mut frame, &palette, 0, 0, &behind);
        assert_eq!(frame[..2], [0x606061, 0x909090]);
        image.blit_rgb(&mut frame, &palette, 0, 0);
        assert_eq!(frame[..2], [0x606060, 0x909090]);
    }

    #[test]
    fn the_font_reads_accented_letters_by_their_game_codes() {
        let mut bytes = [0u8; FONT_BYTES];
        for record in bytes.chunks_exact_mut(10) {
            record[9] = 1;
        }
        let font = BitmapFont::new(&bytes).unwrap();
        assert_eq!(font.code('A'), Some(65));
        assert_eq!(font.code('é'), Some(131));
        // A name saved as its Latin-1 code (0x83) is the same glyph as 'é'.
        assert_eq!(font.code('\u{83}'), Some(131));
        assert_eq!(font.width("éA"), Ok(2));
    }
}
