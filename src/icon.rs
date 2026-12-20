//! Shared icon pixels for the window and the executable's Windows resource.

pub fn rgba(size: u32) -> Vec<u8> {
    let size = size as usize;
    let mut rgba = vec![0u8; size * size * 4];
    for (i, pixel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x = (i % size) as f32 * 32.0 / size as f32 + 16.0 / size as f32;
        let y = (i / size) as f32 * 32.0 / size as f32 + 16.0 / size as f32;
        if !((2.0..30.0).contains(&x) && (2.0..30.0).contains(&y)) {
            continue;
        }
        let band = (8.0..24.0).contains(&y);
        let stem = (9.0..12.5).contains(&x) || (19.5..23.0).contains(&x);
        let diagonal = (x - (10.75 + (y - 8.0) * 0.6)).abs() < 1.8;
        *pixel = if band && (stem || diagonal) {
            [255, 255, 255, 255]
        } else {
            [0xE6, 0x33, 0x22, 255]
        };
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::rgba;

    #[test]
    fn shell_sizes_preserve_the_red_n_and_transparent_border() {
        for size in [16, 24, 32, 48, 64, 128, 256] {
            let pixels = rgba(size);
            let size = size as usize;
            assert_eq!(pixels.len(), size * size * 4);
            let pixel = |x, y| &pixels[(y * size + x) * 4..(y * size + x + 1) * 4];
            assert_eq!(pixel(0, 0), [0, 0, 0, 0]);
            assert_eq!(pixel(size - 1, size - 1), [0, 0, 0, 0]);
            assert_eq!(pixel(size / 2, size / 8), [0xE6, 0x33, 0x22, 255]);
            assert_eq!(pixel(size * 10 / 32, size / 2), [255, 255, 255, 255]);
        }
    }
}
