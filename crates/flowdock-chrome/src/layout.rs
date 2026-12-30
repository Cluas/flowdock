#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Smallest windows we will create — below this Flow's UI stops being usable.
pub const MIN_TILE_WIDTH: u32 = 480;
pub const MIN_TILE_HEIGHT: u32 = 360;

pub fn tile_layout(count: usize, area: Rect, gap: i32) -> Vec<Rect> {
    if count == 0 {
        return Vec::new();
    }
    let mut best_cols = 1usize;
    let mut best_score = f64::INFINITY;

    for cols in 1..=count {
        let rows = count.div_ceil(cols);
        let w = (area.width as f64 - (gap as f64) * (cols as f64 + 1.0)) / cols as f64;
        let h = (area.height as f64 - (gap as f64) * (rows as f64 + 1.0)) / rows as f64;
        if w <= 0.0 || h <= 0.0 {
            continue;
        }
        let aspect = w / h;
        let score = (aspect / 1.6).ln().abs() + ((rows * cols - count) as f64) * 0.05;
        if score < best_score {
            best_score = score;
            best_cols = cols;
        }
    }

    let cols = best_cols;
    let rows = count.div_ceil(cols);
    let w = (((area.width as i64 - (gap as i64) * (cols as i64 + 1)) / cols as i64)
        .max(MIN_TILE_WIDTH as i64)) as u32;
    let h = (((area.height as i64 - (gap as i64) * (rows as i64 + 1)) / rows as i64)
        .max(MIN_TILE_HEIGHT as i64)) as u32;

    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let c = (i % cols) as i32;
        let r = (i / cols) as i32;
        out.push(Rect {
            x: area.x + gap + c * (w as i32 + gap),
            y: area.y + gap + r * (h as i32 + gap),
            width: w,
            height: h,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_four_windows_in_2x2_grid() {
        let area = Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let rects = tile_layout(4, area, 8);
        assert_eq!(rects.len(), 4);
        assert_eq!(rects[0].x, 8);
        assert_eq!(rects[0].y, 8);
        assert!(rects[1].x > rects[0].x);
        assert_eq!(rects[1].y, rects[0].y);
        assert_eq!(rects[2].x, rects[0].x);
        assert!(rects[2].y > rects[0].y);
    }
}
