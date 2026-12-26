//! Directional swipe gesture. Port of `uiautomator2/swipe.py` (`SwipeExt`).

use crate::device::Device;
use crate::errors::Result;
use crate::proto::Direction;

/// Compute `(from, to)` coordinates for a directional swipe inside `box_`.
pub(crate) fn swipe_box_coords(
    direction: Direction,
    scale: f64,
    box_: (i64, i64, i64, i64),
) -> ((i64, i64), (i64, i64)) {
    let (lx, ly, rx, ry) = box_;
    let width = rx - lx;
    let height = ry - ly;
    let h_offset = (width as f64 * (1.0 - scale)).round() as i64 / 2;
    let v_offset = (height as f64 * (1.0 - scale)).round() as i64 / 2;

    let center = (lx + width / 2, ly + height / 2);
    let left = (lx + h_offset, ly + height / 2);
    let up = (lx + width / 2, ly + v_offset);
    let right = (rx - h_offset, ly + height / 2);
    let bottom = (lx + width / 2, ry - v_offset);

    match direction {
        Direction::Left => (right, left),
        Direction::Right => (left, right),
        Direction::Up => (center, up),
        Direction::Down => (center, bottom),
    }
}

impl Device {
    /// Swipe in a direction across a box (or the whole screen). `scale` is the
    /// fraction of the box the swipe covers, in `(0, 1.0]`. Mirrors `swipe_ext`.
    pub async fn swipe_ext(
        &self,
        direction: Direction,
        scale: f64,
        box_: Option<(i64, i64, i64, i64)>,
    ) -> Result<()> {
        let bounds = match box_ {
            Some(b) => b,
            None => {
                let (w, h) = self.window_size().await?;
                (0, 0, w as i64, h as i64)
            }
        };
        let (from, to) = swipe_box_coords(direction, scale, bounds);
        self.swipe(from.0 as f64, from.1 as f64, to.0 as f64, to.1 as f64, None)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swipe_box_coords_computes_cardinal_directions() {
        let box_ = (0, 0, 1000, 2000);
        assert_eq!(
            swipe_box_coords(Direction::Left, 0.8, box_),
            ((900, 1000), (100, 1000))
        );
        assert_eq!(
            swipe_box_coords(Direction::Right, 0.8, box_),
            ((100, 1000), (900, 1000))
        );
        assert_eq!(
            swipe_box_coords(Direction::Up, 0.8, box_),
            ((500, 1000), (500, 200))
        );
        assert_eq!(
            swipe_box_coords(Direction::Down, 0.8, box_),
            ((500, 1000), (500, 1800))
        );
    }
}
