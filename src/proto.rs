//! Constants and shared types. Port of `uiautomator2/_proto.py` (+ `core.py:31`).

/// Default on-device server port.
pub const DEFAULT_SERVER_PORT: u16 = 9008;

/// Steps used for scroll/swipe gestures (`SCROLL_STEPS`).
pub const SCROLL_STEPS: u32 = 55;

/// Default HTTP timeout (seconds) for JSON-RPC calls (`HTTP_TIMEOUT`).
pub const HTTP_TIMEOUT: f64 = 300.0;

/// Android `UiDevice` gesture steps per second (5 ms/step).
pub(crate) const STEPS_PER_SEC: f64 = 200.0;

/// Scroll/fling/swipe direction. Wire values match the Python enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    /// Wire token (`left`/`right`/`up`/`down`).
    pub fn as_str(self) -> &'static str {
        match self {
            Direction::Left => "left",
            Direction::Right => "right",
            Direction::Up => "up",
            Direction::Down => "down",
        }
    }

    /// Parse from a token, accepting the Python aliases
    /// (`forward`=up, `backward`=down, `horiz_forward`=left, `horiz_backward`=right).
    pub fn parse(s: &str) -> Option<Direction> {
        Some(match s.to_ascii_lowercase().as_str() {
            "left" | "horiz_forward" => Direction::Left,
            "right" | "horiz_backward" => Direction::Right,
            "up" | "forward" => Direction::Up,
            "down" | "backward" => Direction::Down,
            _ => return None,
        })
    }
}
