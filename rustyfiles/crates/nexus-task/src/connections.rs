//! The Connections page: every TCP connection and UDP endpoint with the process that owns it, from the IP Helper
//! tables. Chips narrow it to TCP, UDP or the ports that listen; the search reads process, address and port. The list is
//! read on a thread of its own every two seconds, and only while the page is shown.

use std::cmp::Ordering;
use std::time::{Duration, Instant};

use futures::channel::mpsc::{UnboundedSender, unbounded};
use futures::future::{Either, select};
use futures::{FutureExt as _, StreamExt as _};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::table::{Column, ColumnSort, DataTable, TableDelegate, TableEvent, TableState};
use gpui_kit::component::{Icon, IconName, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use crate::empty::{self, Body, Facts};
use crate::keys::{self, Back, Layers, Step};
use crate::look::Look;
use crate::look::palette::Palette;
use crate::text;
use crate::win::connections::{Connection, Proto, TcpState};

pub const CONTEXT: &str = "Connections";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", Back, Some(CONTEXT))]);
}

const REFRESH: Duration = Duration::from_secs(2);
/// A read that has not answered by now is said to be slow, on the page.
const READ_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    Process,
    Pid,
    Proto,
    Local,
    Remote,
    State,
}

type ColumnDef = (&'static str, fn() -> &'static str, f32, Key);

const COLUMNS: [ColumnDef; 6] = [
    ("process", text::col_name, 200.0, Key::Process),
    ("pid", text::col_pid, 70.0, Key::Pid),
    ("proto", text::col_protocol, 80.0, Key::Proto),
    ("local", text::col_local_address, 250.0, Key::Local),
    ("remote", text::col_remote_address, 250.0, Key::Remote),
    ("state", text::col_status, 130.0, Key::State),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Show {
    All,
    Tcp,
    Udp,
    Listening,
}

impl Show {
    const ALL: [Show; 4] = [Show::All, Show::Tcp, Show::Udp, Show::Listening];

    fn label(self) -> &'static str {
        match self {
            Show::All => text::startup_all(),
            Show::Tcp => "TCP",
            Show::Udp => "UDP",
            Show::Listening => text::conn_listening(),
        }
    }

    fn id(self) -> &'static str {
        match self {
            Show::All => "conn-chip-all",
            Show::Tcp => "conn-chip-tcp",
            Show::Udp => "conn-chip-udp",
            Show::Listening => "conn-chip-listening",
        }
    }

    fn matches(self, c: &Connection) -> bool {
        match self {
            Show::All => true,
            Show::Tcp => c.proto == Proto::Tcp,
            Show::Udp => c.proto == Proto::Udp,
            // a UDP endpoint is always waiting for something to arrive
            Show::Listening => c.state == Some(TcpState::Listen) || c.proto == Proto::Udp,
        }
    }
}

fn state_text(s: Option<TcpState>) -> &'static str {
    match s {
        None => "",
        Some(TcpState::Closed) => text::conn_closed(),
        Some(TcpState::Listen) => text::conn_listening(),
        Some(TcpState::SynSent) => text::conn_syn_sent(),
        Some(TcpState::SynReceived) => text::conn_syn_received(),
        Some(TcpState::Established) => text::conn_established(),
        Some(TcpState::FinWait1) => text::conn_fin_wait_1(),
        Some(TcpState::FinWait2) => text::conn_fin_wait_2(),
        Some(TcpState::CloseWait) => text::conn_close_wait(),
        Some(TcpState::Closing) => text::conn_closing(),
        Some(TcpState::LastAck) => text::conn_last_ack(),
        Some(TcpState::TimeWait) => text::conn_time_wait(),
        Some(TcpState::DeleteTcb) => text::conn_delete_tcb(),
    }
}

/// "192.168.1.5:443", "[::1]:80"; a port of zero on the remote side of a listener is left out.
fn endpoint(ip: std::net::IpAddr, port: u16) -> String {
    match ip {
        std::net::IpAddr::V4(a) => format!("{a}:{port}"),
        std::net::IpAddr::V6(a) => format!("[{a}]:{port}"),
    }
}

fn remote_text(c: &Connection) -> String {
    match c.remote {
        Some(ip) if c.state != Some(TcpState::Listen) => endpoint(ip, c.remote_port),
        _ => String::new(),
    }
}

/// The key a row is selected by: the same connection after a refresh is the same row.
type RowKey = (Proto, std::net::IpAddr, u16, Option<std::net::IpAddr>, u16, u32);

fn row_key(c: &Connection) -> RowKey {
    (c.proto, c.local, c.local_port, c.remote, c.remote_port, c.pid)
}

pub struct ConnTable {
    all: Vec<Connection>,
    rows: Vec<Connection>,
    filter: String,
    show: Show,
    sort: (Key, bool),
    selected: Option<RowKey>,
    palette: Palette,
}

impl ConnTable {
    fn rebuild(&mut self) {
        let f = &self.filter;
        let show = self.show;
        let mut rows: Vec<Connection> = self
            .all
            .iter()
            .filter(|c| show.matches(c))
            .filter(|c| {
                f.is_empty()
                    || c.process.to_lowercase().contains(f)
                    || c.pid.to_string().starts_with(f)
                    || endpoint(c.local, c.local_port).contains(f)
                    || remote_text(c).contains(f)
            })
            .cloned()
            .collect();
        let (key, desc) = self.sort;
        rows.sort_by(|a, b| {
            let by_process = || a.process.to_lowercase().cmp(&b.process.to_lowercase()).then(a.local_port.cmp(&b.local_port));
            let o = match key {
                Key::Process => by_process(),
                Key::Pid => a.pid.cmp(&b.pid),
                Key::Proto => a.proto.cmp(&b.proto),
                Key::Local => (a.local, a.local_port).cmp(&(b.local, b.local_port)),
                Key::Remote => (a.remote, a.remote_port).cmp(&(b.remote, b.remote_port)),
                Key::State => a.state.cmp(&b.state),
            };
            let o = if desc { o.reverse() } else { o };
            if o == Ordering::Equal { by_process() } else { o }
        });
        self.rows = rows;
    }
}

fn sync_selection(table: &mut TableState<ConnTable>, cx: &mut Context<TableState<ConnTable>>) {
    let d = table.delegate();
    let want = d.selected.as_ref().and_then(|k| d.rows.iter().position(|c| &row_key(c) == k));
    match (want, table.selected_row()) {
        (Some(i), Some(j)) if i == j => {}
        (Some(i), _) => {
            table.set_selected_row(i, cx);
            table.vertical_scroll_handle.0.borrow_mut().deferred_scroll_to_item = None;
        }
        (None, Some(_)) => {
            table.delegate_mut().selected = None;
            table.clear_selection(cx);
        }
        (None, None) => {}
    }
}

impl TableDelegate for ConnTable {
    fn columns_count(&self, _: &App) -> usize {
        COLUMNS.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        let (key, title, width, k) = COLUMNS[col_ix];
        let mut col = Column::new(key, title()).width(px(width)).sortable();
        if k == Key::Pid {
            col = col.text_right();
        }
        if k == Key::Process {
            col = col.ascending();
        }
        col
    }

    fn perform_sort(&mut self, col_ix: usize, sort: ColumnSort, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        let key = COLUMNS[col_ix].3;
        self.sort = match sort {
            ColumnSort::Descending => (key, true),
            ColumnSort::Ascending => (key, false),
            ColumnSort::Default => (Key::Process, false),
        };
        self.rebuild();
        let table = cx.entity();
        cx.defer(move |cx| table.update(cx, sync_selection));
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        let Some(c) = self.rows.get(row_ix) else {
            return div();
        };
        let p = &self.palette;
        let (value, color) = match COLUMNS[col_ix].3 {
            Key::Process => (if c.process.is_empty() { "—".to_string() } else { c.process.clone() }, p.text),
            Key::Pid => (c.pid.to_string(), p.text_secondary),
            Key::Proto => ((if c.proto == Proto::Tcp { "TCP" } else { "UDP" }).to_string(), p.text_secondary),
            Key::Local => (endpoint(c.local, c.local_port), p.text),
            Key::Remote => (remote_text(c), p.text),
            Key::State => (state_text(c.state).to_string(), if c.state == Some(TcpState::Established) { p.text } else { p.text_secondary }),
        };
        div().truncate().text_color(color).child(value)
    }
}

pub struct ConnectionsView {
    table: Entity<TableState<ConnTable>>,
    search: Entity<InputState>,
    focus: FocusHandle,
    shown: bool,
    loaded: bool,
    error: Option<String>,
    waiting_since: Option<Instant>,
    check_armed: bool,
    animate: bool,
    wake: UnboundedSender<()>,
    _subs: Vec<Subscription>,
}

impl ConnectionsView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let table = cx.new(|cx| {
            TableState::new(
                ConnTable {
                    all: Vec::new(),
                    rows: Vec::new(),
                    filter: String::new(),
                    show: Show::All,
                    sort: (Key::Process, false),
                    selected: None,
                    palette: Palette::dark(None),
                },
                window,
                cx,
            )
            .sortable(true)
            .col_selectable(false)
        });
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(text::search_connections()));
        let subs = vec![
            cx.subscribe_in(&search, window, |this, input, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    let filter = input.read(cx).value().trim().to_lowercase();
                    this.update_table(cx, move |d| d.filter = filter);
                }
            }),
            cx.subscribe(&table, |_, table, ev: &TableEvent, cx| match ev {
                TableEvent::SelectRow(ix) => table.update(cx, |t, _| {
                    let key = t.delegate().rows.get(*ix).map(row_key);
                    t.delegate_mut().selected = key;
                }),
                TableEvent::ClearSelection => table.update(cx, |t, _| t.delegate_mut().selected = None),
                _ => {}
            }),
        ];

        // the refresh loop: reads on a thread of its own every two seconds while the page is shown, and at once when it opens
        let (wake, mut wake_rx) = unbounded::<()>();
        cx.spawn(async move |this, cx| {
            loop {
                let shown = match this.update(cx, |this, _| this.shown) {
                    Ok(s) => s,
                    Err(_) => break,
                };
                if shown {
                    let read = Box::pin(crate::blocking::run("hypertask-connections", crate::win::connections::read));
                    let answer = match select(read, cx.background_executor().timer(READ_TIMEOUT)).await {
                        Either::Left((answer, _)) => answer,
                        Either::Right((_, read)) => {
                            // one read at a time: a hung call is never joined by a second, and recovers by itself
                            if this.update(cx, |this, cx| this.fail(text::connections_slow().into(), cx)).is_err() {
                                break;
                            }
                            read.await
                        }
                    };
                    let alive = this.update(cx, |this, cx| match answer {
                        Some(Ok(list)) => {
                            this.loaded = true;
                            this.error = None;
                            this.update_table(cx, move |d| d.all = list);
                        }
                        Some(Err(e)) => {
                            log::warn!("reading the connections failed: {e}");
                            this.fail(text::connections_unreadable(&e), cx);
                        }
                        None => this.fail(text::connections_unreadable(text::not_answered_yet()), cx),
                    });
                    if alive.is_err() {
                        break;
                    }
                }
                let pause = cx.background_executor().timer(REFRESH).fuse();
                let asked = wake_rx.next().fuse();
                futures::pin_mut!(pause, asked);
                futures::select! {
                    _ = pause => {}
                    asked = asked => {
                        if asked.is_none() {
                            break;
                        }
                    }
                }
            }
        })
        .detach();

        Self {
            table,
            search,
            focus: cx.focus_handle(),
            shown: false,
            loaded: false,
            error: None,
            waiting_since: None,
            check_armed: false,
            animate: true,
            wake,
            _subs: subs,
        }
    }

    pub fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.shown = shown;
        if shown {
            if !self.loaded && self.waiting_since.is_none() {
                self.waiting_since = Some(Instant::now());
            }
            let _ = self.wake.unbounded_send(());
        }
        cx.notify();
    }

    pub fn set_motion(&mut self, on: bool) {
        self.animate = on;
    }

    pub fn set_look(&mut self, look: &Look, cx: &mut Context<Self>) {
        let palette = look.palette;
        self.table.update(cx, |t, cx| {
            t.delegate_mut().palette = palette;
            cx.notify();
        });
    }

    fn fail(&mut self, why: String, cx: &mut Context<Self>) {
        if self.error.as_deref() != Some(why.as_str()) {
            self.error = Some(why);
            cx.notify();
        }
    }

    fn try_again(&mut self, cx: &mut Context<Self>) {
        let _ = self.wake.unbounded_send(());
        cx.notify();
    }

    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        self.update_table(cx, |d| d.filter.clear());
        self.focus_search(window, cx);
    }

    fn set_show(&mut self, show: Show, cx: &mut Context<Self>) {
        self.update_table(cx, move |d| d.show = show);
    }

    fn update_table(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut ConnTable)) {
        self.table.update(cx, |t, cx| {
            change(t.delegate_mut());
            t.delegate_mut().rebuild();
            sync_selection(t, cx);
            cx.notify();
        });
        cx.notify();
    }

    pub fn focus_table(&self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.table.focus_handle(cx);
        window.focus(&handle, cx);
    }

    pub fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.focus(window, cx));
    }

    fn back(&mut self, _: &Back, window: &mut Window, cx: &mut Context<Self>) {
        let search = self.search.read(cx);
        let layers = Layers {
            search_text: !search.value().is_empty(),
            search_focused: search.focus_handle(cx).is_focused(window),
            selection: self.table.read(cx).delegate().selected.is_some(),
            panel_open: false,
        };
        match keys::escape_step(layers) {
            Step::ClearSearch => {
                self.search.update(cx, |s, cx| s.set_value("", window, cx));
                self.update_table(cx, |d| d.filter.clear());
            }
            Step::LeaveSearch => self.focus_table(window, cx),
            Step::ClearSelection => self.table.update(cx, |t, cx| {
                t.delegate_mut().selected = None;
                t.clear_selection(cx);
            }),
            Step::ClosePanel | Step::Nothing => {}
        }
    }
}

impl Render for ConnectionsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let waited = self.waiting_since.map_or(Duration::ZERO, |t| t.elapsed());
        let (rows, query, show) = {
            let d = self.table.read(cx).delegate();
            (d.rows.len(), d.filter.clone(), d.show)
        };
        let shape = empty::layout(&Facts { loaded: self.loaded, waited, error: self.error.as_deref(), rows, query: &query });
        if !self.loaded && !self.check_armed && let Some(wait) = empty::next_change(waited) {
            self.check_armed = true;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |this, cx| {
                    this.check_armed = false;
                    cx.notify();
                });
            })
            .detach();
        }
        if empty::needs_frames(&shape.body, self.animate) {
            window.request_animation_frame();
        }
        let p = self.table.read(cx).delegate().palette;
        let this = cx.entity().downgrade();
        let retry = move || -> empty::Handler {
            let this = this.clone();
            Box::new(move |_, _, cx| {
                let _ = this.update(cx, |this, cx| this.try_again(cx));
            })
        };
        let list: AnyElement = match shape.body {
            Body::Data => v_flex()
                .size_full()
                .children(shape.strip.map(|why| empty::error_strip(&p, why, Some((text::try_again().into(), retry())))))
                .child(div().flex_1().min_h_0().child(DataTable::new(&self.table).stripe(true)))
                .into_any_element(),
            Body::Blank => div().size_full().into_any_element(),
            Body::Skeleton => crate::skeleton::rows(&p, 10, crate::skeleton::phase_now(self.animate)),
            Body::Failed(why) => empty::empty_state(&p, "icons/server-off.svg", why, Some((text::try_again().into(), retry()))),
            Body::Stalled => empty::empty_state(&p, "icons/hourglass.svg", text::not_answered_yet().into(), Some((text::try_again().into(), retry()))),
            Body::NoMatch(q) => {
                let this = cx.entity().downgrade();
                empty::empty_state(
                    &p,
                    "icons/search-x.svg",
                    text::no_connections_match(&q),
                    Some((
                        text::clear_search().into(),
                        Box::new(move |_, window, cx| {
                            let _ = this.update(cx, |this, cx| this.clear_search(window, cx));
                        }),
                    )),
                )
            }
            Body::Empty => empty::empty_state(&p, "icons/server-off.svg", text::no_connections().into(), None),
        };
        v_flex()
            .id("connections")
            .key_context(CONTEXT)
            .size_full()
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::back))
            .child(
                h_flex()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .child(
                        Input::new(&self.search)
                            .small()
                            .w(px(280.))
                            .prefix(Icon::new(IconName::Search).small())
                            .cleanable(true),
                    )
                    .children(Show::ALL.map(|s| {
                        Button::new(s.id())
                            .label(s.label())
                            .small()
                            .ghost()
                            .selected(s == show)
                            .on_click(cx.listener(move |this, _, _, cx| this.set_show(s, cx)))
                    })),
            )
            .child(div().flex_1().min_h_0().child(list))
    }
}

#[cfg(test)]
mod tests {
    // not `super::*`: gpui's glob brings its own `test` macro, which shadows the built-in one
    use super::{ConnTable, Key, Palette, Show};
    use crate::win::connections::{Connection, Proto, TcpState};
    use std::net::{IpAddr, Ipv4Addr};

    fn conn(proto: Proto, process: &str, port: u16, state: Option<TcpState>) -> Connection {
        Connection {
            proto,
            local: IpAddr::V4(Ipv4Addr::LOCALHOST),
            local_port: port,
            remote: (proto == Proto::Tcp).then_some(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 7))),
            remote_port: if state == Some(TcpState::Listen) { 0 } else { 443 },
            state,
            pid: 100 + u32::from(port),
            process: process.into(),
        }
    }

    fn table() -> ConnTable {
        ConnTable {
            all: vec![
                conn(Proto::Tcp, "chrome.exe", 5000, Some(TcpState::Established)),
                conn(Proto::Tcp, "sshd.exe", 22, Some(TcpState::Listen)),
                conn(Proto::Udp, "dns.exe", 53, None),
            ],
            rows: Vec::new(),
            filter: String::new(),
            show: Show::All,
            sort: (Key::Process, false),
            selected: None,
            palette: Palette::dark(None),
        }
    }

    #[test]
    fn the_chips_pick_tcp_udp_or_the_listening_ones() {
        let mut t = table();
        t.rebuild();
        assert_eq!(t.rows.len(), 3);
        t.show = Show::Tcp;
        t.rebuild();
        assert_eq!(t.rows.len(), 2);
        t.show = Show::Udp;
        t.rebuild();
        assert_eq!(t.rows[0].process, "dns.exe");
        // a listener, and the UDP endpoint that waits for datagrams
        t.show = Show::Listening;
        t.rebuild();
        assert_eq!(t.rows.len(), 2);
    }

    #[test]
    fn the_search_reads_process_port_and_remote_address() {
        let mut t = table();
        t.filter = "chrome".into();
        t.rebuild();
        assert_eq!(t.rows.len(), 1);
        t.filter = ":22".into();
        t.rebuild();
        assert_eq!(t.rows[0].process, "sshd.exe");
        t.filter = "10.0.0.7".into();
        t.rebuild();
        // a listener's remote side is empty, so only the established connection matches
        assert_eq!(t.rows.len(), 1);
    }
}
