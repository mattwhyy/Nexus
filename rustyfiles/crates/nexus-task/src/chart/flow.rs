//! How a chart flows: its position is a function of the clock, not of how many frames were drawn. The line moves left
//! at one step a second and the newest point comes in at the right edge exactly when the next one is due, so the
//! chart shows the value the previous second reached. That one second of delay is what lets it move at all: the
//! alternative is to guess where the line is going.
//!
//! Nothing here draws or times anything; `slide_at` and `frame_after` take the instant they are asked about.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::collector::INTERVAL;

/// How often a chart is drawn while it flows (Settings > Refresh and Animations).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartMode {
    /// Every frame the display makes.
    Smooth,
    /// 60 a second, whatever the display does.
    Balanced,
    /// Only when the line has moved a whole pixel.
    PowerSaving,
    /// One redraw per sample, no flow.
    Off,
}

impl ChartMode {
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "smooth" => Some(Self::Smooth),
            "balanced" => Some(Self::Balanced),
            "power" | "powersaving" | "power-saving" | "power_saving" => Some(Self::PowerSaving),
            "off" => Some(Self::Off),
            _ => None,
        }
    }
}

/// The frame interval of `Balanced`.
const BALANCED_FRAME: Duration = Duration::from_micros(16_667);
/// A frame is never asked for sooner than this after the last: a line that is a hair from a pixel boundary must not
/// make the window spin.
const LEAST_WAIT: Duration = Duration::from_millis(4);

/// When the next frame of a flowing chart is due.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame {
    /// Nothing is moving: no frame until the next sample.
    None,
    /// The display's next frame.
    Next,
    /// A frame after this long.
    After(Duration),
}

/// Where the flow stands since the last sample.
#[derive(Clone, Copy, Debug, Default)]
pub struct Flow {
    /// The share of a step the line still had to move when the last sample came (1 when it was on time).
    slide0: f32,
    arrived: Option<Instant>,
    /// Held at this value while the pages are paused.
    frozen: Option<f32>,
}

impl Flow {
    /// A sample came at `now`. The position carries over, so a sample that comes early (the line was 0.2 of a step
    /// from its end) does not make it jump; one that comes late starts from a full step. Never more than one step
    /// behind.
    pub fn arrive(&mut self, now: Instant) {
        self.slide0 = (self.slide_at(now) + 1.0).min(1.0);
        self.arrived = Some(now);
    }

    /// The share of a step the line still has to move left, 1 down to 0 over `INTERVAL`. A function of `now` alone,
    /// and held in 0..=1 however long nothing arrived: a stalled collector leaves the line where it ended.
    pub fn slide_at(&self, now: Instant) -> f32 {
        if let Some(frozen) = self.frozen {
            return frozen;
        }
        let Some(arrived) = self.arrived else { return 0.0 };
        let gone = now.saturating_duration_since(arrived).as_secs_f32() / INTERVAL.as_secs_f32();
        (self.slide0 - gone).clamp(0.0, 1.0)
    }

    /// Holds the line exactly where it is at `now`.
    pub fn freeze(&mut self, now: Instant) {
        if self.frozen.is_none() {
            self.frozen = Some(self.slide_at(now));
        }
    }

    /// Lets it go again, from a full step: what came while it was held is on the chart at once, and the line flows
    /// from there.
    pub fn restart(&mut self, now: Instant) {
        self.frozen = None;
        self.slide0 = 1.0;
        self.arrived = Some(now);
    }

    /// When the next frame is due after one drawn at `now`, and what position a chart should draw in `mode`.
    /// `px_per_step` is how far the widest chart moves in one step.
    pub fn frame_after(&self, mode: ChartMode, now: Instant, px_per_step: f32) -> Frame {
        let slide = self.slide_at(now);
        if self.frozen.is_some() || slide <= 0.0 {
            return Frame::None;
        }
        match mode {
            ChartMode::Off => Frame::None,
            ChartMode::Smooth => Frame::Next,
            ChartMode::Balanced => Frame::After(BALANCED_FRAME),
            ChartMode::PowerSaving => {
                let px = slide * px_per_step.max(0.1);
                // the position shown is rounded to a whole pixel: it next changes when the line passes half way
                // between this pixel and the one before
                let rounded = px.round();
                if rounded < 1.0 {
                    return Frame::None;
                }
                let secs = (px - (rounded - 0.5)) / px_per_step.max(0.1) * INTERVAL.as_secs_f32();
                Frame::After(Duration::from_secs_f32(secs.max(0.0)).max(LEAST_WAIT))
            }
        }
    }
}

/// What a chart is told to draw.
#[derive(Clone)]
pub struct Drawing {
    /// How much of a step the line still has to move (0 in `Off`).
    pub slide: f32,
    /// Round the position to a whole pixel (`PowerSaving`).
    pub snap: bool,
    /// The charts report here how far they move in one step, widest wins; the power-saving mode times its frames
    /// by it.
    pub widest_step: Rc<Cell<f32>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    fn flowing(base: Instant) -> Flow {
        let mut f = Flow::default();
        f.arrive(base);
        f.arrive(base); // the second sample: a full step to flow
        f
    }

    #[test]
    fn the_position_is_a_function_of_the_clock_alone() {
        let base = Instant::now();
        let f = flowing(base);
        // asking often, rarely or out of order changes nothing
        assert_eq!(f.slide_at(at(base, 250)), f.slide_at(at(base, 250)));
        let a = f.slide_at(at(base, 700));
        for ms in [10, 400, 699, 50] {
            f.slide_at(at(base, ms));
        }
        assert_eq!(f.slide_at(at(base, 700)), a);
        // and it moves at one step a second, evenly
        assert_eq!(f.slide_at(base), 1.0);
        assert!((f.slide_at(at(base, 250)) - 0.75).abs() < 1e-5);
        assert!((f.slide_at(at(base, 500)) - 0.5).abs() < 1e-5);
        assert_eq!(f.slide_at(at(base, 1000)), 0.0);
    }

    #[test]
    fn a_stall_leaves_the_line_at_its_end() {
        let base = Instant::now();
        let f = flowing(base);
        for secs in [2, 30, 3600] {
            assert_eq!(f.slide_at(base + Duration::from_secs(secs)), 0.0);
        }
    }

    #[test]
    fn a_sample_that_comes_early_does_not_make_the_line_jump() {
        let base = Instant::now();
        let mut f = flowing(base);
        let before = f.slide_at(at(base, 800)); // 0.2 of a step still to go
        f.arrive(at(base, 800));
        // the newest point sits a step further out now, so the position is one step plus what was left, but never
        // more than one step behind
        assert_eq!(f.slide_at(at(base, 800)), 1.0);
        assert!((before - 0.2).abs() < 1e-5);
    }

    #[test]
    fn a_sample_that_comes_late_starts_from_a_full_step() {
        let base = Instant::now();
        let mut f = flowing(base);
        f.arrive(at(base, 3000));
        assert_eq!(f.slide_at(at(base, 3000)), 1.0);
    }

    #[test]
    fn a_pause_holds_the_position_exactly_and_a_resume_flows_on() {
        let base = Instant::now();
        let mut f = flowing(base);
        f.freeze(at(base, 400));
        let held = f.slide_at(at(base, 400));
        assert!((held - 0.6).abs() < 1e-5);
        for ms in [401, 999, 5000, 60_000] {
            assert_eq!(f.slide_at(at(base, ms)), held);
        }
        // a sample during the pause does not move it either
        f.freeze(at(base, 5000)); // a second freeze keeps the first position
        assert_eq!(f.slide_at(at(base, 6000)), held);
        assert_eq!(f.frame_after(ChartMode::Smooth, at(base, 6000), 3.0), Frame::None);
        f.restart(at(base, 7000));
        assert_eq!(f.slide_at(at(base, 7000)), 1.0);
        assert!((f.slide_at(at(base, 7500)) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn before_the_first_sample_nothing_flows() {
        let f = Flow::default();
        assert_eq!(f.slide_at(Instant::now()), 0.0);
        assert_eq!(f.frame_after(ChartMode::Smooth, Instant::now(), 3.0), Frame::None);
    }

    #[test]
    fn each_mode_asks_for_its_own_frames() {
        let base = Instant::now();
        let f = flowing(base);
        let now = at(base, 100);
        assert_eq!(f.frame_after(ChartMode::Off, now, 3.0), Frame::None);
        assert_eq!(f.frame_after(ChartMode::Smooth, now, 3.0), Frame::Next);
        assert_eq!(f.frame_after(ChartMode::Balanced, now, 3.0), Frame::After(BALANCED_FRAME));
        // nothing moves once the line is at its end, in any mode
        for mode in [ChartMode::Smooth, ChartMode::Balanced, ChartMode::PowerSaving] {
            assert_eq!(f.frame_after(mode, at(base, 1000), 3.0), Frame::None);
        }
    }

    #[test]
    fn power_saving_draws_once_per_whole_pixel() {
        let base = Instant::now();
        let f = flowing(base);
        // 100 px a step: a pixel every 10 ms, never closer than the least wait
        let Frame::After(d) = f.frame_after(ChartMode::PowerSaving, base, 100.0) else { panic!() };
        assert!(d >= LEAST_WAIT && d <= Duration::from_millis(20), "{d:?}");
        // 3 px a step: about a third of a second between frames
        let Frame::After(d) = f.frame_after(ChartMode::PowerSaving, base, 3.0) else { panic!() };
        assert!(d > Duration::from_millis(100) && d < Duration::from_millis(400), "{d:?}");
        // under half a pixel from the end: done
        assert_eq!(f.frame_after(ChartMode::PowerSaving, at(base, 900), 3.0), Frame::None);
    }

    #[test]
    fn mode_names() {
        assert_eq!(ChartMode::from_name("Smooth"), Some(ChartMode::Smooth));
        assert_eq!(ChartMode::from_name(" power-saving "), Some(ChartMode::PowerSaving));
        assert_eq!(ChartMode::from_name("off"), Some(ChartMode::Off));
        assert_eq!(ChartMode::from_name("fast"), None);
    }
}
