//! The command palette (Ctrl+K): one box that finds a page, a process, a service or an action by a few letters and
//! carries it out. `search` is the part that thinks (plain data, tested); this file draws it and takes the keys.
//!
//! It never waits on the system: it searches what is already in memory, and what it chooses is handed back to the
//! window as a `Run` to carry out (the same actions the buttons and keys use).

pub mod search;

use std::time::{Duration, Instant};

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::look::Look;
use crate::motion::fade::Fade;
use crate::text;
use search::{Entry, Index, Kind, Run, Target};

actions!(hypertask_palette, [PaletteUp, PaletteDown, PaletteRun, PaletteClose, PaletteTab]);

pub const CONTEXT: &str = "Palette";
/// How many results one search shows: they all fit on screen, so the selection never has to scroll.
const SHOWN: usize = 12;
const OPEN: Duration = Duration::from_millis(160);
const CLOSE: Duration = Duration::from_millis(120);
/// How far the panel rises as it comes in.
const RISE: f32 = 10.;

/// Where the palette's keys work: inside its search field. GPUI reads "A && B" on one element's context only, so the
/// field, a child of the palette's root, is named by "Palette > Input". The field's own bindings sit at the same
/// depth, and these are added after them, which is what makes them win (`bind_keys` runs after the kit's `init`).
const FIELD: &str = "Palette > Input";

pub fn bind_keys(cx: &mut App) {
    let ctx = Some(FIELD);
    cx.bind_keys([
        KeyBinding::new("up", PaletteUp, ctx),
        KeyBinding::new("down", PaletteDown, ctx),
        KeyBinding::new("enter", PaletteRun, ctx),
        KeyBinding::new("escape", PaletteClose, ctx),
        KeyBinding::new("tab", PaletteTab, ctx),
        // and Esc still closes it when the keyboard is somewhere else in the palette
        KeyBinding::new("escape", PaletteClose, Some(CONTEXT)),
    ]);
}

pub enum PaletteEvent {
    /// A result was chosen: the window carries it out.
    Run(Run),
    /// The closing is over (the panel has faded away): the window lets go of the palette.
    Gone,
}

impl EventEmitter<PaletteEvent> for Palette {}

/// One line of the list.
struct Row {
    run: Run,
    title: String,
    detail: String,
    tag: &'static str,
    /// What Tab offers for it.
    actions: Vec<(Run, String)>,
}

fn row_of(e: &Entry) -> Row {
    let tag = match (&e.target, e.kind) {
        (Target::Command(crate::registry::Command::Page(_)), _) => text::tag_page(),
        (_, Kind::Command) => text::tag_action(),
        (_, Kind::Process) => text::tag_process(),
        (_, Kind::Service) => text::tag_service(),
    };
    Row { run: e.run(), title: e.title.clone(), detail: e.detail.clone(), tag, actions: e.actions() }
}

pub struct Palette {
    input: Entity<InputState>,
    index: Index,
    look: Look,
    animate: bool,
    /// The results of the text in the box.
    rows: Vec<Row>,
    selected: usize,
    /// Tab on a result: the heading and the actions for it, shown in place of the results until Esc.
    detail: Option<(String, Vec<Row>)>,
    fade: Fade,
    closing: bool,
    _subs: Vec<Subscription>,
}

impl Palette {
    pub fn new(index: Index, look: Look, animate: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(text::palette_placeholder()));
        let subs = vec![cx.subscribe(&input, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                this.search(cx);
            }
        })];
        input.update(cx, |i, cx| i.focus(window, cx));
        let now = Instant::now();
        let mut fade = Fade::at(0.0, now);
        fade.go(1.0, OPEN, now, animate);
        let mut this = Self { input, index, look, animate, rows: Vec::new(), selected: 0, detail: None, fade, closing: false, _subs: subs };
        this.search(cx);
        this
    }

    fn query(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    /// The results for what is typed; the first is selected.
    fn search(&mut self, cx: &mut Context<Self>) {
        let q = self.query(cx);
        self.rows = self.index.search(&q).into_iter().take(SHOWN).map(row_of).collect();
        self.selected = 0;
        self.detail = None;
        cx.notify();
    }

    fn shown(&self) -> &[Row] {
        self.detail.as_ref().map_or(&self.rows, |(_, r)| r)
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let n = self.shown().len();
        if n > 0 {
            self.selected = (self.selected as isize + delta).rem_euclid(n as isize) as usize;
            cx.notify();
        }
    }

    /// Enter, or a click: hands the chosen row to the window and fades away.
    fn choose(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        if let Some(row) = self.shown().get(ix) {
            let run = row.run.clone();
            cx.emit(PaletteEvent::Run(run));
            self.close(cx);
        }
    }

    /// Tab: the actions of the selected result, or back to the results.
    fn tab(&mut self, cx: &mut Context<Self>) {
        if self.detail.take().is_some() {
            self.selected = 0;
        } else if let Some(row) = self.rows.get(self.selected).filter(|r| !r.actions.is_empty()) {
            let rows = row
                .actions
                .iter()
                .map(|(run, name)| Row { run: run.clone(), title: name.clone(), detail: String::new(), tag: "", actions: Vec::new() })
                .collect();
            self.detail = Some((row.title.clone(), rows));
            self.selected = 0;
        }
        cx.notify();
    }

    /// Esc: back from the actions to the results, else away.
    fn escape(&mut self, cx: &mut Context<Self>) {
        if self.detail.is_some() {
            self.tab(cx);
        } else {
            self.close(cx);
        }
    }

    /// Fades out and then tells the window to let go.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.closing = true;
        let now = Instant::now();
        self.fade.go(0.0, CLOSE, now, self.animate);
        let wait = if self.animate { CLOSE } else { Duration::ZERO };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |_, cx| cx.emit(PaletteEvent::Gone));
        })
        .detach();
        cx.notify();
    }
}

impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let v = self.fade.value(now);
        if self.fade.moving(now) {
            window.request_animation_frame();
        }
        let p = self.look.palette;
        let size = window.viewport_size();
        let width = (f32::from(size.width) - 32.).clamp(280., 560.);
        let top = (f32::from(size.height) * 0.12).max(12.);
        let query = self.query(cx);
        let rows: Vec<AnyElement> = self
            .shown()
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let selected = i == self.selected;
                div()
                    .id(("palette-row", i))
                    .relative()
                    .h(px(34.))
                    .mx_1()
                    .px_3()
                    .rounded_md()
                    .flex()
                    .items_center()
                    .gap_3()
                    .cursor_pointer()
                    .when(selected, |el| el.bg(p.selection))
                    .when(!selected, |el| el.hover(|s| s.bg(p.hover)))
                    // the same short accent bar as a selected page of the rail
                    .when(selected, |el| {
                        el.child(div().absolute().left(px(0.)).top(px(9.)).bottom(px(9.)).w(px(3.)).rounded(px(1.5)).bg(p.accent))
                    })
                    .child(div().flex_1().min_w_0().truncate().text_color(p.text).child(row.title.clone()))
                    .when(!row.detail.is_empty(), |el| {
                        el.child(div().flex_none().text_xs().text_color(p.text_tertiary).child(row.detail.clone()))
                    })
                    .when(!row.tag.is_empty(), |el| {
                        el.child(
                            div()
                                .flex_none()
                                .px_1p5()
                                .rounded_sm()
                                .text_xs()
                                .text_color(p.text_secondary)
                                .bg(p.tile_bg)
                                .child(row.tag),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.choose(i, cx)))
                    .into_any_element()
            })
            .collect();

        let heading = self.detail.as_ref().map(|(h, _)| h.clone());
        let empty = rows.is_empty() && !query.trim().is_empty();
        div()
            .id("palette")
            .key_context(CONTEXT)
            .absolute()
            .inset_0()
            // nothing behind it takes a click or a wheel while it is up
            .occlude()
            .on_action(cx.listener(|this, _: &PaletteUp, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &PaletteDown, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &PaletteRun, _, cx| {
                let at = this.selected;
                this.choose(at, cx)
            }))
            .on_action(cx.listener(|this, _: &PaletteClose, _, cx| this.escape(cx)))
            .on_action(cx.listener(|this, _: &PaletteTab, _, cx| this.tab(cx)))
            .bg(gpui_kit::black().opacity(0.38 * v))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close(cx)))
            .flex()
            .justify_center()
            .items_start()
            .pt(px(top))
            .child(
                v_flex()
                    .relative()
                    .top(px((1.0 - v) * RISE))
                    .opacity(v)
                    .w(px(width))
                    .rounded(px(12.))
                    .bg(p.card_bg)
                    .border_1()
                    .border_color(p.border)
                    .overflow_hidden()
                    .text_sm()
                    .text_color(p.text)
                    // a click inside is not a click on the scrim
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .h(px(48.))
                            .px_3()
                            .gap_2()
                            .items_center()
                            .border_b_1()
                            .border_color(p.divider)
                            .child(Icon::new(IconName::Search).small().text_color(p.text_tertiary))
                            .child(div().flex_1().child(Input::new(&self.input).appearance(false).bordered(false).focus_bordered(false))),
                    )
                    .when_some(heading, |el, h| {
                        el.child(div().px_4().pt_2().text_xs().text_color(p.text_tertiary).child(h))
                    })
                    .child(v_flex().py_1().children(rows))
                    .when(empty, |el| {
                        el.child(div().px_4().py_4().text_color(p.text_secondary).child(text::nothing_matches(query.trim())))
                    })
                    .child(
                        div()
                            .px_4()
                            .py_1p5()
                            .border_t_1()
                            .border_color(p.divider)
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(text::palette_hint()),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    // not `super::*`: gpui's glob brings its own `test` macro, which shadows the built-in one
    use super::{CONTEXT, FIELD};
    use gpui_kit::{KeyBindingContextPredicate, KeyContext};

    #[test]
    fn the_palettes_keys_reach_its_field_and_beat_the_fields_own_at_equal_depth() {
        let ctx = |src: &str| KeyContext::parse(src).expect("parses");
        let field = KeyBindingContextPredicate::parse(FIELD).expect("parses");
        // the window's root, the palette, then the search field the keyboard is in
        let stack = [ctx("TaskManager"), ctx(CONTEXT), ctx("Input")];
        let own = KeyBindingContextPredicate::parse("Input").expect("parses");
        assert_eq!(field.depth_of(&stack), own.depth_of(&stack), "the same depth as the field's own binding");
        // not while the keyboard is on the page behind it
        assert!(field.depth_of(&[ctx("TaskManager"), ctx("Processes"), ctx("Input")]).is_none());
        // "A && B" would need both names on one element: it never matches the field, which is why it is not used
        let both = KeyBindingContextPredicate::parse("Palette && Input").expect("parses");
        assert!(both.depth_of(&stack).is_none());
    }
}
