//! Pixels: grim's PPM (and BGRx/RGBx rows) to RGB, a black canvas that only
//! the target's windows are pasted on (Private mode), downscaling and JPEG.
//! Pure, so it is tested on any OS.

/// An RGB image. Private-mode frames start black: only the target's pixels
/// are pasted in, so nothing else can show.
#[derive(Debug, Clone, PartialEq)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

impl Canvas {
    pub fn black(width: u32, height: u32) -> Canvas {
        Canvas {
            width,
            height,
            rgb: vec![0; width as usize * height as usize * 3],
        }
    }

    /// Paste `src` (RGB, `sw` x `sh`) with its top-left at (`dx`, `dy`) in
    /// canvas pixels, writing only inside `clip` (`[x, y, w, h]`, canvas
    /// pixels). Returns the number of pixels written.
    pub fn paste(&mut self, src: &[u8], sw: u32, sh: u32, dx: i64, dy: i64, clip: [i64; 4]) -> usize {
        let x1 = dx.max(clip[0]).max(0);
        let y1 = dy.max(clip[1]).max(0);
        let x2 = (dx + sw as i64).min(clip[0] + clip[2]).min(self.width as i64);
        let y2 = (dy + sh as i64).min(clip[1] + clip[3]).min(self.height as i64);
        if x2 <= x1 || y2 <= y1 || src.len() < sw as usize * sh as usize * 3 {
            return 0;
        }
        let n = (x2 - x1) as usize;
        for y in y1..y2 {
            let s = (((y - dy) as usize) * sw as usize + (x1 - dx) as usize) * 3;
            let d = ((y as usize) * self.width as usize + x1 as usize) * 3;
            self.rgb[d..d + n * 3].copy_from_slice(&src[s..s + n * 3]);
        }
        n * (y2 - y1) as usize
    }

    /// Box-average down by an integer factor so the width is at most `max_w`.
    pub fn fit_width(self, max_w: u32) -> Canvas {
        if self.width <= max_w || max_w == 0 {
            return self;
        }
        let k = self.width.div_ceil(max_w) as usize;
        let (w, h) = (self.width as usize / k, self.height as usize / k);
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let mut sum = [0u32; 3];
                for yy in 0..k {
                    let row = (y * k + yy) * self.width as usize;
                    for xx in 0..k {
                        let p = (row + x * k + xx) * 3;
                        for (s, v) in sum.iter_mut().zip(&self.rgb[p..p + 3]) {
                            *s += *v as u32;
                        }
                    }
                }
                let d = (y * w + x) * 3;
                for (out, s) in rgb[d..d + 3].iter_mut().zip(sum) {
                    *out = (s / (k * k) as u32) as u8;
                }
            }
        }
        Canvas {
            width: w as u32,
            height: h as u32,
            rgb,
        }
    }

    pub fn jpeg(&self, quality: u8) -> Result<Vec<u8>, String> {
        let (w, h) = (u16::try_from(self.width), u16::try_from(self.height));
        let (Ok(w), Ok(h)) = (w, h) else {
            return Err("frame too large for JPEG".into());
        };
        let mut out = Vec::new();
        jpeg_encoder::Encoder::new(&mut out, quality)
            .encode(&self.rgb, w, h, jpeg_encoder::ColorType::Rgb)
            .map_err(|e| format!("jpeg: {e}"))?;
        Ok(out)
    }
}

/// Global points `[x, y, w, h]` to canvas pixels for a canvas showing `region`.
pub fn to_canvas(rect: [f64; 4], region: [f64; 4], size: [u32; 2]) -> [i64; 4] {
    let sx = size[0] as f64 / region[2];
    let sy = size[1] as f64 / region[3];
    let x = ((rect[0] - region[0]) * sx).round() as i64;
    let y = ((rect[1] - region[1]) * sy).round() as i64;
    [x, y, (rect[2] * sx).round() as i64, (rect[3] * sy).round() as i64]
}

/// A binary PPM (`P6`, 8 bits per channel), as `grim -t ppm` writes it.
pub fn from_ppm(data: &[u8]) -> Result<Canvas, String> {
    let mut pos = 0;
    let mut fields = Vec::new();
    while fields.len() < 4 {
        while pos < data.len() && data[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if data.get(pos) == Some(&b'#') {
            while pos < data.len() && data[pos] != b'\n' {
                pos += 1;
            }
            continue;
        }
        let start = pos;
        while pos < data.len() && !data[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if start == pos {
            return Err("ppm: short header".into());
        }
        fields.push(String::from_utf8_lossy(&data[start..pos]).to_string());
    }
    if fields[0] != "P6" {
        return Err("ppm: not a binary PPM (P6)".into());
    }
    let num = |s: &str| s.parse::<u32>().map_err(|_| format!("ppm: bad number {s}"));
    let (w, h, max) = (num(&fields[1])?, num(&fields[2])?, num(&fields[3])?);
    if max != 255 {
        return Err(format!("ppm: {max} levels, need 255"));
    }
    // One whitespace byte ends the header.
    let body = data.get(pos + 1..).ok_or("ppm: no pixels")?;
    let n = w as usize * h as usize * 3;
    if body.len() < n || w == 0 || h == 0 {
        return Err("ppm: short image".into());
    }
    Ok(Canvas {
        width: w,
        height: h,
        rgb: body[..n].to_vec(),
    })
}

/// Frames wider than this are scaled down before encoding.
pub const MAX_FRAME_WIDTH: u32 = 1920;
pub const JPEG_QUALITY: u8 = 70;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_grims_ppm() {
        let mut data = b"P6\n# grim\n2 1\n255\n".to_vec();
        data.extend_from_slice(&[1, 2, 3, 4, 5, 6]);
        let c = from_ppm(&data).unwrap();
        assert_eq!((c.width, c.height, c.rgb.clone()), (2, 1, vec![1, 2, 3, 4, 5, 6]));
        assert!(from_ppm(&data[..data.len() - 1]).is_err(), "short");
        assert!(from_ppm(b"P5\n1 1\n255\n\0").is_err(), "grey");
        assert!(from_ppm(b"P6\n1 1\n65535\n\0\0\0\0\0\0").is_err(), "16 bit");
        assert!(from_ppm(b"P6").is_err());
    }

    #[test]
    fn paste_writes_only_inside_the_clip() {
        let mut c = Canvas::black(4, 4);
        let white = vec![255u8; 3 * 3 * 3];
        // A 3x3 window at (1,1), but only its top-left 2x2 is the target's.
        assert_eq!(c.paste(&white, 3, 3, 1, 1, [1, 1, 2, 2]), 4);
        let lit: Vec<usize> = (0..16).filter(|i| c.rgb[i * 3] == 255).collect();
        assert_eq!(lit, vec![5, 6, 9, 10]);
        assert_eq!(c.paste(&white, 3, 3, 10, 10, [0, 0, 4, 4]), 0, "outside the canvas");
        assert_eq!(c.paste(&white[..5], 3, 3, 0, 0, [0, 0, 4, 4]), 0, "short source");
    }

    #[test]
    fn downscales_and_encodes_jpeg() {
        let mut c = Canvas::black(8, 4);
        c.rgb.iter_mut().step_by(3).for_each(|r| *r = 200);
        let small = c.fit_width(4);
        assert_eq!((small.width, small.height, small.rgb[0]), (4, 2, 200));
        let jpeg = small.jpeg(JPEG_QUALITY).unwrap();
        assert_eq!(&jpeg[..2], &[0xff, 0xd8]);
        assert_eq!(
            to_canvas([110.0, 120.0, 50.0, 40.0], [100.0, 100.0, 200.0, 100.0], [400, 200]),
            [20, 40, 100, 80]
        );
    }
}
