//! Grey blocks where a list's rows will be, while its first data is on its way. A faint sheen crosses each block once
//! every 1.4 s, a straight line over the clock, so it looks the same at any frame rate; with animations off the blocks
//! are still. Only drawn once the wait has passed `empty::SKELETON_AFTER`.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::look::palette::Palette;

/// One pass of the sheen.
pub const PERIOD: Duration = Duration::from_millis(1400);

/// Where the sheen is in its pass, 0 to 1, at `elapsed` since some fixed start; `None` when animations are off.
pub fn phase(elapsed: Duration, animate: bool) -> Option<f32> {
    animate.then(|| (elapsed.as_micros() % PERIOD.as_micros()) as f32 / PERIOD.as_micros() as f32)
}

/// The phase now. All the skeletons of the window share one start, so two of them shimmer together.
pub fn phase_now(animate: bool) -> Option<f32> {
    static START: OnceLock<Instant> = OnceLock::new();
    phase(START.get_or_init(Instant::now).elapsed(), animate)
}

/// The sheen's left edge as a fraction of the block's width: it enters from beyond the left edge and leaves past the
/// right one, so every pass starts and ends out of sight.
pub fn sheen_left(phase: f32) -> f32 {
    -SHEEN + phase.clamp(0.0, 1.0) * (1.0 + SHEEN)
}

/// The sheen's width as a fraction of the block's.
const SHEEN: f32 = 0.5;

fn block(p: &Palette, width: f32, height: f32, phase: Option<f32>) -> Div {
    let base = p.text.opacity(0.07);
    let sheen = p.text.opacity(0.09);
    let clear = p.text.opacity(0.0);
    let half = width * SHEEN / 2.0;
    div()
        .relative()
        .flex_none()
        .w(px(width))
        .h(px(height))
        .rounded(px(4.))
        .overflow_hidden()
        .bg(base)
        .when_some(phase, |el, ph| {
            el.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(sheen_left(ph) * width))
                    .w(px(half * 2.0))
                    .flex()
                    // the sheen is brightest in the middle: one half fades in, the other out
                    .child(div().w(px(half)).h_full().bg(linear_gradient(90., linear_color_stop(clear, 0.), linear_color_stop(sheen, 1.))))
                    .child(div().w(px(half)).h_full().bg(linear_gradient(90., linear_color_stop(sheen, 0.), linear_color_stop(clear, 1.)))),
            )
        })
}

/// A table's worth of rows: an icon, a name and three numbers each. More rows than fit are cut off by the parent.
pub fn rows(p: &Palette, count: usize, phase: Option<f32>) -> AnyElement {
    // widths that differ from row to row, the same every time, so the block reads as a list and not a grid
    const NAMES: [f32; 6] = [190., 140., 220., 120., 170., 150.];
    div()
        .size_full()
        .overflow_hidden()
        .flex()
        .flex_col()
        .children((0..count).map(|i| {
            div()
                .h(px(32.))
                .px_4()
                .flex()
                .items_center()
                .gap_3()
                .child(block(p, 16., 16., phase))
                .child(block(p, NAMES[i % NAMES.len()], 12., phase))
                .child(div().flex_1())
                .child(block(p, 44., 12., phase))
                .child(block(p, 56., 12., phase))
                .child(block(p, 44., 12., phase))
        }))
        .into_any_element()
}

/// One block that fills the space it is given, for a chart that has no data yet.
pub fn plate(p: &Palette, phase: Option<f32>) -> AnyElement {
    div()
        .size_full()
        .relative()
        .rounded(px(6.))
        .overflow_hidden()
        .bg(p.text.opacity(0.05))
        .when_some(phase, |el, ph| {
            let sheen = p.text.opacity(0.07);
            let clear = p.text.opacity(0.0);
            el.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(sheen_left(ph)))
                    .w(relative(SHEEN))
                    .bg(linear_gradient(90., linear_color_stop(clear, 0.), linear_color_stop(sheen, 1.))),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    // not `super::*`: gpui's glob brings its own `test` macro, which shadows the built-in one
    use std::time::Duration;

    use super::{SHEEN, phase, sheen_left};

    #[test]
    fn the_sheen_is_a_straight_loop_of_1_4_seconds() {
        assert_eq!(phase(Duration::ZERO, true), Some(0.0));
        assert_eq!(phase(Duration::from_millis(700), true), Some(0.5));
        assert_eq!(phase(Duration::from_millis(1400), true), Some(0.0), "and round again");
        assert_eq!(phase(Duration::from_millis(2100), true), Some(0.5));
    }

    #[test]
    fn with_animations_off_the_blocks_are_still() {
        assert_eq!(phase(Duration::from_millis(700), false), None);
    }

    #[test]
    fn a_pass_starts_and_ends_out_of_sight() {
        assert!(sheen_left(0.0) + SHEEN <= 0.0, "wholly left of the block at the start");
        assert!(sheen_left(1.0) >= 1.0, "wholly right of it at the end");
        assert!(sheen_left(0.5) > sheen_left(0.4), "and it only moves right");
    }
}
