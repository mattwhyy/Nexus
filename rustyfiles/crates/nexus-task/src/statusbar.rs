//! The status bar, 24 px along the window's bottom: what the machine is doing on the left (processes, threads,
//! handles, up time), and on the right how HyperTask is doing (a pause, the age of old data, what a pass costs) and
//! whether it runs with administrator rights.

use std::time::Duration;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, IconName, Sizable as _, h_flex};
use gpui_kit::*;

use crate::app::TaskManager;
use crate::collector;
use crate::format;
use crate::look::Look;
use crate::snapshot::Snapshot;
use crate::text;

pub const HEIGHT: f32 = 24.;

pub struct StatusState<'a> {
    pub snap: Option<&'a Snapshot>,
    /// The numbers are held (Ctrl is down); the data is then old on purpose.
    pub paused: bool,
    pub elevated: bool,
    /// On the Processes page: whether the table's rows keep their ranks for now (`procs::anim`). `None` elsewhere.
    pub sorting_held: Option<bool>,
}

/// Three missed collections in a row: the numbers on screen are old.
pub fn is_stale(age: Duration) -> bool {
    age > collector::INTERVAL * 3
}

/// The right-hand text: the age of the data when it is stale, else what the last pass cost and what HyperTask
/// itself uses. A paused window is not stale: it holds its last snapshot on purpose.
pub fn right_text(snap: &Snapshot, age: Duration, paused: bool) -> (String, bool) {
    if is_stale(age) && !paused {
        return (text::stale_data(age.as_secs()), true);
    }
    let own = snap.procs.iter().find(|p| p.pid == std::process::id());
    let t = match own {
        Some(o) => {
            let usage = text::own_usage(&format::percent(o.cpu), &format::bytes(o.memory));
            format!("{} · {usage}", text::collect_time(snap.collect_ms))
        }
        None => text::collect_time(snap.collect_ms),
    };
    (t, false)
}

pub fn render(state: StatusState, look: &Look, cx: &mut Context<TaskManager>) -> AnyElement {
    let p = &look.palette;
    let mut left = h_flex().gap_4();
    let mut right = h_flex().gap_3().items_center().text_color(p.text_tertiary);
    match state.snap {
        None => left = left.child(text::collecting()),
        Some(s) => {
            left = left
                .child(text::processes_count(s.procs.len()))
                .child(text::threads_count(&s.threads.to_string()))
                .child(text::handles_count(&s.handles.to_string()))
                .child(format!("{}: {}", text::uptime(), format::uptime(s.uptime_secs)));
            let (t, stale) = right_text(s, s.taken.elapsed(), state.paused);
            right = if stale { right.text_color(look.metrics.warm).child(t) } else { right.child(t) };
        }
    }
    // The pause says so in words and with an icon, not by a colour alone.
    let paused = state.paused.then(|| {
        h_flex()
            .gap_1()
            .px_2()
            .rounded_full()
            .bg(p.accent.opacity(0.18))
            .text_color(p.text)
            .child(Icon::new(IconName::Info).path("icons/pause.svg").small())
            .child(text::paused())
    });
    // Whether the table's order follows the numbers or waits for the pointer. The held one has its icon and a chip, as
    // the pause has: a state to notice, said in words too.
    let sorting = state.sorting_held.map(|held| {
        if held {
            h_flex()
                .id("status-sorting")
                .gap_1()
                .px_2()
                .rounded_full()
                .bg(p.accent.opacity(0.18))
                .text_color(p.text)
                .child(Icon::new(IconName::Info).path("icons/pause.svg").small())
                .child(text::sorting_held())
                .tooltip(|window, cx| Tooltip::new(text::sorting_held_tip()).build(window, cx))
                .into_any_element()
        } else {
            div().child(text::sorting_live()).into_any_element()
        }
    });
    // Who runs it: restarting as administrator is one click away while it is not.
    let badge = if state.elevated {
        h_flex()
            .gap_1()
            .child(Icon::new(IconName::Info).path("icons/shield-check.svg").small())
            .child(text::admin())
            .into_any_element()
    } else {
        h_flex()
            .id("status-permission")
            .gap_1()
            .px_1()
            .rounded_md()
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .child(Icon::new(IconName::Info).path("icons/shield.svg").small())
            .child(text::standard())
            .tooltip(|window, cx| Tooltip::new(text::run_as_admin()).build(window, cx))
            .on_click(cx.listener(|this, _, window, cx| this.relaunch_elevated(window, cx)))
            .into_any_element()
    };
    h_flex()
        .h(px(HEIGHT))
        .flex_none()
        .px_3()
        .gap_4()
        .items_center()
        .border_t_1()
        .border_color(p.divider)
        .text_xs()
        .text_color(p.text_secondary)
        .child(left)
        .child(div().flex_1())
        .children(sorting)
        .children(paused)
        .child(right)
        .child(badge)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{collector, is_stale};

    #[test]
    fn data_goes_stale_after_three_missed_collections() {
        assert!(!is_stale(collector::INTERVAL * 3));
        assert!(is_stale(collector::INTERVAL * 3 + Duration::from_millis(1)));
        assert!(!is_stale(Duration::ZERO));
    }
}
