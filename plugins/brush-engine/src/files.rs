//! Pictures as the plugin takes them: decoded RGBA, and made grey as the app makes a brush file's
//! shape and grain grey (their alpha taken in, white for paint).

/// A picture: its width, height and straight RGBA pixels, rows from the top.
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// The largest side of a picture taken.
pub const MOST_SIDE: u32 = 16_384;

/// A PNG decoded (for builds other than the module, which the app's utilities decode for).
#[cfg(not(target_arch = "wasm32"))]
pub fn decode_png(bytes: &[u8]) -> Option<Rgba> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width, info.height);
    if w == 0 || h == 0 || w > MOST_SIDE || h > MOST_SIDE {
        return None;
    }
    let channels = info.color_type.samples();
    let mut pixels = Vec::with_capacity(w as usize * h as usize * 4);
    for px in buf.chunks_exact(channels.max(1)).take(w as usize * h as usize) {
        let get = |k: usize| px.get(k).copied().unwrap_or(0);
        pixels.extend(match channels {
            1 => [get(0), get(0), get(0), 255],
            2 => [get(0), get(0), get(0), get(1)],
            3 => [get(0), get(1), get(2), 255],
            _ => [get(0), get(1), get(2), get(3)],
        });
    }
    (pixels.len() == w as usize * h as usize * 4).then_some(Rgba { width: w, height: h, pixels })
}

impl Rgba {
    /// How much a pixel paints, 0..255: its brightness (as the app weighs red, green and blue)
    /// times its alpha.
    fn value(&self, x: usize, y: usize) -> f32 {
        let at = (y * self.width as usize + x) * 4;
        let px = self.pixels.get(at..at + 4).unwrap_or(&[0; 4]);
        let get = |k: usize| f32::from(px.get(k).copied().unwrap_or(0));
        (0.299 * get(0) + 0.587 * get(1) + 0.114 * get(2)) * get(3) / 255.0
    }

    /// The picture as grey, `n` square, white for paint (inverted if it says), as the app makes a
    /// brush file's picture grey: a smaller picture blown up smoothly between its pixels' centres,
    /// a bigger one each square's pixels averaged.
    pub fn grey_square(&self, inverted: bool, n: usize) -> Vec<u8> {
        let (w, h) = (self.width as usize, self.height as usize);
        let between = |fx: f32, fy: f32| -> f32 {
            let (fx, fy) = (fx.clamp(0.0, (w - 1) as f32), fy.clamp(0.0, (h - 1) as f32));
            let (x0, y0) = (fx.floor() as usize, fy.floor() as usize);
            let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
            let (u, v) = (fx - x0 as f32, fy - y0 as f32);
            let top = self.value(x0, y0) * (1.0 - u) + self.value(x1, y0) * u;
            let bottom = self.value(x0, y1) * (1.0 - u) + self.value(x1, y1) * u;
            top * (1.0 - v) + bottom * v
        };
        let mut pixels = Vec::with_capacity(n * n);
        for ty in 0..n {
            let (y0, y1) = (ty * h / n, ((ty + 1) * h / n).max(ty * h / n + 1).min(h));
            for tx in 0..n {
                let v = if w < n || h < n {
                    let at = |t: usize, size: usize| (t as f32 + 0.5) * size as f32 / n as f32 - 0.5;
                    between(at(tx, w), at(ty, h))
                } else {
                    let (x0, x1) = (tx * w / n, ((tx + 1) * w / n).max(tx * w / n + 1).min(w));
                    let mut sum = 0.0;
                    for y in y0..y1 {
                        for x in x0..x1 {
                            sum += self.value(x, y);
                        }
                    }
                    sum / ((y1 - y0) * (x1 - x0)).max(1) as f32
                };
                let v = if inverted { 255.0 - v } else { v };
                pixels.push(v.round().clamp(0.0, 255.0) as u8);
            }
        }
        pixels
    }
}
