// Also used by the build crate, which makes the program's icon from it.

/// `rrggbb` as numbers. Grey if it isn't a colour.
pub fn color(text: &str) -> [u8; 3] {
    match u32::from_str_radix(text.trim_start_matches('#'), 16) {
        Ok(c) if c < 1 << 24 => [(c >> 16) as u8, (c >> 8) as u8, c as u8],
        _ => [170; 3],
    }
}

/// A ring with a dot, as RGBA.
pub fn draw(size: u32, ring: [u8; 3], dot: [u8; 3]) -> Vec<u8> {
    let scale = size as f32 / 32.0;
    let middle = (size as f32 - 1.0) / 2.0;
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let r = ((x as f32 - middle).powi(2) + (y as f32 - middle).powi(2)).sqrt();
            let cover = |edge: f32| (edge * scale - r + 0.5).clamp(0.0, 1.0);
            let (outside, inside) = (cover(15.0) - cover(12.0), cover(8.0));
            pixels.extend(if inside > 0.0 { dot } else { ring });
            pixels.push((outside.max(inside) * 255.0) as u8);
        }
    }
    pixels
}
