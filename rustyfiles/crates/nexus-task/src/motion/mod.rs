//! Motion as pure functions of a clock. Nothing here draws or starts a timer: a caller asks "where is it at time t"
//! and gets the same answer at 60, 144 or 240 frames a second, so an animation is as long on a fast display as on a
//! slow one, and a frame is needed only while something is still moving (`running`).
//!
//! Every function that starts or evaluates a motion takes `animate: bool` and, when it is false, returns the end
//! state at once. The caller passes rustyfiles' Animations setting (with "system" Windows' animation effects).

// Nothing outside the tests draws with these yet: the chart's flow has its own clock (`chart::flow`), and the page
// switch, the rail and the other motions of the design build on this core as their steps land.
#![allow(dead_code)]

pub mod clock;
pub mod ease;
pub mod fade;
pub mod spring;

/// The house springs, the same four inalterm uses, so the two add-ons move alike. Springs, not tweens: a motion
/// stopped half way carries its speed into the new target.
pub mod springs {
    use super::spring::Spring;

    /// Quick and without bounce: the selection pill, hover fills, focus rings.
    pub const SNAPPY: Spring = Spring::critical(28.0);
    /// Calm and without bounce: the rail opening and closing, panels sliding.
    pub const SMOOTH: Spring = Spring::critical(18.0);
    /// A touch of overshoot: things arriving (a page, the palette).
    pub const LIVELY: Spring = Spring::new(24.0, 0.78);
    /// A visible bounce, for small playful moments only (the rail button's turn).
    pub const BOUNCY: Spring = Spring::new(26.0, 0.55);
}
