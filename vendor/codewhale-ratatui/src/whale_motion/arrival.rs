use std::time::Duration;

use crate::whale::{BITS, Grid};

use super::math::smooth;

pub const FRAMES: usize = 24;
const FRAME_MS: u64 = 60;
pub const DURATION: Duration = Duration::from_millis(FRAME_MS * FRAMES as u64);
pub const RIM_LEVELS: usize = 5;

pub fn frame_index(elapsed: Duration) -> usize {
    (elapsed.as_millis() / u128::from(FRAME_MS)).min(FRAMES as u128) as usize
}

pub struct Arrival {
    pub grid: Grid,
    pub rim: Vec<u8>,
}

pub fn frame(poster: &Grid, index: usize) -> Option<Arrival> {
    let cols = usize::from(poster.cols);
    let rows = usize::from(poster.rows);
    if !(1..=160).contains(&cols) || !(1..=80).contains(&rows) || poster.cells.len() != cols * rows
    {
        return None;
    }
    let mut grid = poster.clone();
    let mut rim = vec![0; grid.cells.len()];
    if index >= FRAMES {
        return Some(Arrival { grid, rim });
    }

    let t = index as f64 / FRAMES as f64;
    let approach = 1.0 - smooth(0.0, 0.84, t);
    if cols >= 8 && rows >= 4 && approach > 0.0 {
        let w = (2 * cols) as f64;
        let h = (4 * rows) as f64;
        let scale = 1.0 - 0.23 * approach;
        let lift = (std::f64::consts::PI * t).sin();
        let (sin, cos) = (approach * (0.18 * lift - 0.15)).sin_cos();
        let cx = w * (0.5 - 0.068 * approach);
        let cy = h * (0.5 + (0.072 - 0.14 * lift) * approach);
        grid.cells.fill(0);
        for y in 0..4 * rows {
            let dy = (y as f64 + 0.5 - cy) / scale;
            for x in 0..2 * cols {
                let dx = (x as f64 + 0.5 - cx) / scale;
                let src_x = (cos * dx + sin * dy + w * 0.5).floor();
                let src_y = (cos * dy - sin * dx + h * 0.5).floor();
                if !(0.0..w).contains(&src_x) || !(0.0..h).contains(&src_y) {
                    continue;
                }
                let sx = src_x as usize;
                let sy = src_y as usize;
                if poster.cells[(sy / 4) * cols + sx / 2] & BITS[sy % 4][sx % 2] != 0 {
                    grid.cells[(y / 4) * cols + x / 2] |= BITS[y % 4][x % 2];
                }
            }
        }
    }

    let angle = -1.02 - 3.82 * smooth(0.02, 0.9, t);
    let (light_y, light_x) = angle.sin_cos();
    let strength = smooth(0.0, 0.14, t) * (1.0 - smooth(0.68, 1.0, t));
    for (i, level) in rim.iter_mut().enumerate() {
        let bits = grid.cells[i];
        if bits == 0 {
            continue;
        }
        let x = i % cols;
        let y = i / cols;
        let edge = bits != u8::MAX
            || x == 0
            || y == 0
            || x + 1 == cols
            || y + 1 == rows
            || grid.cells[i - 1] == 0
            || grid.cells[i + 1] == 0
            || grid.cells[i - cols] == 0
            || grid.cells[i + cols] == 0;
        if edge {
            let nx = (x as f64 + 0.5) / cols as f64 - 0.5;
            let ny = (y as f64 + 0.5) / rows as f64 - 0.5;
            let alignment = (nx * light_x + ny * light_y) / nx.hypot(ny).max(0.001);
            let specular = smooth(0.48, 0.97, alignment) * strength;
            *level = (specular * (RIM_LEVELS - 1) as f64).round() as u8;
        }
    }
    Some(Arrival { grid, rim })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gliding_pose_and_rim_resolve_to_the_exact_canonical_poster() {
        let poster = crate::whale::frame(crate::whale::WhaleState::Rest, 48, 24).unwrap();
        let opening = frame(&poster, 0).unwrap();
        let upper = frame(&poster, frame_index(Duration::from_millis(360))).unwrap();
        let flank = frame(&poster, frame_index(Duration::from_millis(720))).unwrap();
        let lower = frame(&poster, frame_index(Duration::from_millis(1080))).unwrap();
        assert_ne!(opening.grid, upper.grid);
        assert_ne!(upper.grid, flank.grid);
        let center = |f: &Arrival| {
            let mut weighted = (0, 0, 0);
            for (i, &energy) in f.rim.iter().enumerate().filter(|(_, e)| **e > 0) {
                assert_ne!(f.grid.cells[i], 0);
                let weight = usize::from(energy);
                weighted.0 += (i % usize::from(f.grid.cols)) * weight;
                weighted.1 += (i / usize::from(f.grid.cols)) * weight;
                weighted.2 += weight;
            }
            (weighted.0 / weighted.2, weighted.1 / weighted.2)
        };
        let (x0, y0) = center(&upper);
        let (x1, y1) = center(&flank);
        let (x2, y2) = center(&lower);
        assert!(x1 < x0 && x1 < x2 && y0 < y1 && y1 < y2);
        for elapsed in [DURATION, Duration::MAX] {
            let settled = frame(&poster, frame_index(elapsed)).unwrap();
            assert_eq!(settled.grid, poster);
            assert!(settled.rim.iter().all(|&energy| energy == 0));
        }
    }
}
