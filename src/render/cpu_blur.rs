//! CPU-side downsampling and box blur for the small backdrops the client
//! composes itself: a wide menu's blurred background ([`super::movie_backdrop`])
//! and the performance panel's glass ground.
//!
//! Both blur a picture far below its own size and let the GPU scale the result
//! back up, so a blur costs a few thousand texels whatever the window is.

/// Each texel is the mean of the source pixels under it. `to` is no larger
/// than `from` on either axis, so every texel has some.
pub fn averaged(rgba: &[u8], from: (usize, usize), to: (usize, usize)) -> Vec<[u32; 3]> {
    let mut out = Vec::with_capacity(to.0 * to.1);
    for ty in 0..to.1 {
        let rows = ty * from.1 / to.1..(ty + 1) * from.1 / to.1;
        for tx in 0..to.0 {
            let columns = tx * from.0 / to.0..(tx + 1) * from.0 / to.0;
            let mut sum = [0u32; 3];
            for y in rows.clone() {
                let row = &rgba[(y * from.0 + columns.start) * 4..(y * from.0 + columns.end) * 4];
                for pixel in row.chunks_exact(4) {
                    for (total, &value) in sum.iter_mut().zip(pixel) {
                        *total += u32::from(value);
                    }
                }
            }
            let count = (rows.len() * columns.len()).max(1) as u32;
            out.push(sum.map(|total| total / count));
        }
    }
    out
}

/// One box blur along `step`, the edge texels repeated past the edge.
pub fn box_blur(
    from: &[[u32; 3]],
    to: &mut [[u32; 3]],
    (width, height): (usize, usize),
    step: (usize, usize),
    radius: usize,
) {
    let radius = radius as isize;
    let at = |base: usize, offset: isize, step: usize, len: usize| {
        (base as isize + offset * step as isize).clamp(0, len as isize - 1) as usize
    };
    for y in 0..height {
        for x in 0..width {
            let mut sum = [0u32; 3];
            for offset in -radius..=radius {
                let column = at(x, offset, step.0, width);
                let row = at(y, offset, step.1, height);
                for (total, value) in sum.iter_mut().zip(from[row * width + column]) {
                    *total += value;
                }
            }
            to[y * width + x] = sum.map(|total| total / (2 * radius as u32 + 1));
        }
    }
}

/// `rgba` averaged down to `to`, then blurred with `passes` box passes of
/// `radius` texels on each axis. Repeated box passes approach a Gaussian.
pub fn blurred(
    rgba: &[u8],
    from: (usize, usize),
    to: (usize, usize),
    passes: usize,
    radius: usize,
) -> Vec<[u32; 3]> {
    let mut pixels = averaged(rgba, from, to);
    let mut scratch = pixels.clone();
    for _ in 0..passes {
        box_blur(&pixels, &mut scratch, to, (1, 0), radius);
        box_blur(&scratch, &mut pixels, to, (0, 1), radius);
    }
    pixels
}

#[cfg(all(test, tests_render_a_r))]
mod tests {
    use super::*;

    #[test]
    fn averaging_keeps_a_flat_picture_flat_and_merges_neighbours() {
        // Two black and two white pixels across become one mid-grey texel.
        let rgba = [0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255];
        assert_eq!(averaged(&rgba, (4, 1), (1, 1)), [[127, 127, 127]]);
        // A picture as wide as the target is its own average.
        let flat = [10, 20, 30, 255];
        assert_eq!(averaged(&flat, (1, 1), (1, 1)), [[10, 20, 30]]);
    }

    #[test]
    fn box_blur_spreads_a_single_bright_texel_over_its_row_and_column() {
        let mut pixels = vec![[0u32; 3]; 9];
        pixels[4] = [90, 90, 90];
        let mut scratch = pixels.clone();
        // One pass along x: the centre's row shares its brightness three ways,
        // and the rows beside it stay dark.
        box_blur(&pixels, &mut scratch, (3, 3), (1, 0), 1);
        assert_eq!(scratch[3], [30, 30, 30]);
        assert_eq!(scratch[4], [30, 30, 30]);
        assert_eq!(scratch[0], [0, 0, 0]);
        // One pass along y, with the edge texels repeated past the edge: every
        // texel takes a third of its column, so the centre's brightness now
        // reaches all nine, a ninth each.
        box_blur(&scratch, &mut pixels, (3, 3), (0, 1), 1);
        assert!(pixels.iter().all(|texel| *texel == [10, 10, 10]), "{pixels:?}");
    }

    #[test]
    fn blurred_downsamples_before_it_blurs() {
        // A 4x4 picture with one white corner, averaged to 2x2 and blurred:
        // the white corner texel spreads over the whole 2x2.
        let mut rgba = vec![0u8; 4 * 4 * 4];
        for pixel in rgba.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
        rgba[0..4].copy_from_slice(&[255, 255, 255, 255]);
        let pixels = blurred(&rgba, (4, 4), (2, 2), 1, 1);
        assert_eq!(pixels.len(), 4);
        // No texel is as bright as the source corner (64 of 255 averaged).
        assert!(pixels.iter().all(|texel| texel[0] < 64));
    }
}
