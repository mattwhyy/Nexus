//! The inspector: a drawer at the right of the Processes table that says more about what is selected (or about the
//! machine, when nothing is). It is an overlay: it lies over the table's right edge and never moves a column, so
//! opening it costs the table no layout.
//!
//! - `model` turns the selection into a card and says what the card shows, offers and copies.
//! - `details` keeps what is read lazily on a thread of its own (command line, owner).
//! - `view` draws a card.
//! - This file holds the drawer's own parts: its width and how far it is open.

pub mod details;
pub mod model;
pub mod view;

use std::time::Instant;

use crate::motion::clock::Clock;
use crate::motion::spring::{Motion, Spring};

pub const DEFAULT_WIDTH: f32 = 340.;
pub const MIN_WIDTH: f32 = 280.;
pub const MAX_WIDTH: f32 = 560.;
/// What the table keeps to itself at the least: a drawer is never wider than the view minus this.
pub const TABLE_MIN: f32 = 260.;
/// How far to the right the drawer starts, in pixels, as it opens (and returns to as it closes).
pub const SLIDE: f32 = 24.;
/// A critically damped spring that is settled in about 200 ms: the spec's 220 ms to open and 160 ms to close, as one
/// curve that carries a reversal half way without a jump.
const SPRING: f64 = 38.0;

/// A width the drawer may have in a view `available` pixels wide: not under `MIN_WIDTH`, not over `MAX_WIDTH`, and
/// leaving `TABLE_MIN` to the table where the view is wide enough to have both. A saved width that is not a number
/// gives the usual one.
pub fn clamp_width(width: f32, available: f32) -> f32 {
    let width = if width.is_finite() { width } else { DEFAULT_WIDTH };
    let top = MAX_WIDTH.min(available - TABLE_MIN).max(MIN_WIDTH);
    width.clamp(MIN_WIDTH, top)
}

/// The width a drag gives: the drawer's left edge follows the pointer, its right edge stays at the view's.
pub fn dragged_width(right_edge: f32, pointer_x: f32, available: f32) -> f32 {
    clamp_width(right_edge - pointer_x, available)
}

/// The drawer: whether it is open, how wide, and how far the opening or closing has come.
#[derive(Clone, Debug)]
pub struct Drawer {
    pub open: bool,
    pub width: f32,
    motion: Motion,
    clock: Clock,
}

impl Drawer {
    pub fn new(open: bool, width: f32) -> Self {
        Self {
            open,
            width: if width.is_finite() { width.clamp(MIN_WIDTH, MAX_WIDTH) } else { DEFAULT_WIDTH },
            motion: Motion::at(Spring::critical(SPRING), if open { 1.0 } else { 0.0 }),
            clock: Clock::new(),
        }
    }

    /// Opens or closes it, from wherever it is. With `animate` false it is there at once.
    pub fn set_open(&mut self, open: bool, now: Instant, animate: bool) {
        self.open = open;
        // the clock only runs while frames are drawn: bring it up to date, so the motion starts now and not up to
        // 50 ms in
        self.clock.tick(now);
        self.motion.set_target(if open { 1.0 } else { 0.0 }, self.clock.now(), animate);
    }

    /// How far open it is, 0 (shut) to 1, at the real instant `now`. Moves the clock, so call it once per frame.
    pub fn frame(&mut self, now: Instant) -> f32 {
        self.clock.tick(now);
        self.motion.value(self.clock.now()).clamp(0.0, 1.0)
    }

    /// Whether another frame is wanted.
    pub fn moving(&self) -> bool {
        self.motion.running(self.clock.now())
    }
}

#[cfg(test)]
mod tests {
    // not `super::*`: gpui's glob brings its own `test` macro, which shadows the built-in one
    use std::time::{Duration, Instant};

    use super::{DEFAULT_WIDTH, Drawer, MAX_WIDTH, MIN_WIDTH, TABLE_MIN, clamp_width, dragged_width};

    #[test]
    fn a_width_stays_between_the_limits_and_leaves_room_for_the_table() {
        assert_eq!(clamp_width(340.0, 1000.0), 340.0);
        assert_eq!(clamp_width(10.0, 1000.0), MIN_WIDTH);
        assert_eq!(clamp_width(2000.0, 2000.0), MAX_WIDTH);
        // a narrow view: the table keeps its share
        assert_eq!(clamp_width(500.0, 700.0), 700.0 - TABLE_MIN);
        // a very narrow one: the minimum wins, the drawer is not squeezed away
        assert_eq!(clamp_width(500.0, 400.0), MIN_WIDTH);
        assert_eq!(clamp_width(f32::NAN, 1000.0), DEFAULT_WIDTH);
    }

    #[test]
    fn dragging_the_edge_left_widens_it() {
        assert_eq!(dragged_width(1000.0, 700.0, 1000.0), 300.0);
        assert_eq!(dragged_width(1000.0, 600.0, 1000.0), 400.0);
        assert_eq!(dragged_width(1000.0, 990.0, 1000.0), MIN_WIDTH);
        assert_eq!(dragged_width(1000.0, 0.0, 1000.0), MAX_WIDTH);
    }

    #[test]
    fn opening_runs_to_exactly_one_and_closing_to_zero() {
        let t0 = Instant::now();
        let mut d = Drawer::new(false, 340.0);
        assert_eq!(d.frame(t0), 0.0);
        assert!(!d.moving());
        d.set_open(true, t0, true);
        assert!(d.moving());
        let mut now = t0;
        let mut last = 0.0;
        for _ in 0..40 {
            now += Duration::from_millis(16);
            let v = d.frame(now);
            assert!(v >= last, "no bounce on the way");
            last = v;
        }
        assert_eq!(last, 1.0);
        assert!(!d.moving());
        d.set_open(false, now, true);
        for _ in 0..40 {
            now += Duration::from_millis(16);
            last = d.frame(now);
        }
        assert_eq!(last, 0.0);
        assert!(!d.moving());
    }

    #[test]
    fn with_animations_off_it_is_there_at_once() {
        let t0 = Instant::now();
        let mut d = Drawer::new(false, 340.0);
        d.set_open(true, t0, false);
        assert_eq!(d.frame(t0), 1.0);
        assert!(!d.moving());
        d.set_open(false, t0, false);
        assert_eq!(d.frame(t0), 0.0);
    }

    #[test]
    fn a_reversal_half_way_does_not_jump() {
        let t0 = Instant::now();
        let mut d = Drawer::new(false, 340.0);
        d.set_open(true, t0, true);
        let mid = d.frame(t0 + Duration::from_millis(60));
        assert!(mid > 0.1 && mid < 0.99);
        d.set_open(false, t0 + Duration::from_millis(60), true);
        let after = d.frame(t0 + Duration::from_millis(62));
        assert!((after - mid).abs() < 0.1, "{mid} then {after}");
    }

    #[test]
    fn a_saved_open_drawer_starts_open() {
        let mut d = Drawer::new(true, 400.0);
        assert!(d.open);
        assert_eq!(d.frame(Instant::now()), 1.0);
        assert_eq!(d.width, 400.0);
        // a width nobody could have saved is brought back
        assert_eq!(Drawer::new(false, f32::NAN).width, DEFAULT_WIDTH);
        assert_eq!(Drawer::new(false, 9999.0).width, MAX_WIDTH);
    }
}
