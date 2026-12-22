use crate::http_request;
use crate::login::{has_login_browser, run_browser_login_popup};
use crate::types::{AccountSnapshot, DaemonSnapshot, ProfileSummary, CONTINENT_ORDER};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    notification::Notification,
    switch::Switch,
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Theme, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};
use std::env;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const APP_ID: &str = "io.github.asabalazy.leinux";

gpui_kit::actions!(leinux_ui, [OpenSettings, CloseWindow, Quit]);

#[derive(Clone, Copy, PartialEq, Eq)]
enum BusyOp {
    Starting,
    Stopping,
    SwitchingNode,
    AccountToggle,
    LoginPopup,
    RefreshNodes,
    RestartService,
}

#[derive(Clone, Copy)]
enum CheckMode {
    None,
    OkBool,
    CodeZero,
    StopAcc,
    SaveToken,
}

struct WorkerTask {
    path: &'static str,
    body: Value,
    timeout_ms: u64,
    check: CheckMode,
    busy: Option<BusyOp>,
    refresh_acct: bool,
    reset_rev: bool,
    ok_toast: Option<String>,
    err_toast: &'static str,
    wait_ms: u64,
    snapshot_after: bool,
}

impl WorkerTask {
    fn post(path: &'static str, body: Value, timeout_ms: u64) -> Self {
        Self {
            path,
            body,
            timeout_ms,
            check: CheckMode::None,
            busy: None,
            refresh_acct: false,
            reset_rev: false,
            ok_toast: None,
            err_toast: "",
            wait_ms: 0,
            snapshot_after: true,
        }
    }

    fn check(mut self, c: CheckMode, err: &'static str) -> Self {
        self.check = c;
        self.err_toast = err;
        self
    }

    fn busy(mut self, op: BusyOp) -> Self {
        self.busy = Some(op);
        self
    }

    fn acct(mut self) -> Self {
        self.refresh_acct = true;
        self
    }

    fn reset_rev(mut self) -> Self {
        self.reset_rev = true;
        self
    }

    fn ok(mut self, msg: impl Into<String>) -> Self {
        self.ok_toast = Some(msg.into());
        self
    }

    fn no_snap(mut self) -> Self {
        self.snapshot_after = false;
        self
    }

    fn wait(mut self, ms: u64) -> Self {
        self.wait_ms = ms;
        self
    }
}

enum WorkerEvent {
    Snapshot(Box<DaemonSnapshot>),
    Toast(String),
    ClearBusy(BusyOp),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Main,
    Regions,
    Settings,
}

struct AppView {
    cmd_tx: mpsc::Sender<WorkerTask>,
    evt_tx: mpsc::Sender<WorkerEvent>,
    _subs: Vec<Subscription>,

    snap: DaemonSnapshot,
    profiles: Vec<ProfileSummary>,
    account: AccountSnapshot,
    connected: bool,
    selected_area: String,

    region_search: Entity<InputState>,
    token_input: Entity<InputState>,
    dns_input: Entity<InputState>,
    region_query: String,
    focus_handle: FocusHandle,

    page: Page,
    busy: Option<(BusyOp, String)>,
    started_at: Option<Instant>,
    last_sample: Option<(u64, u64, Instant)>,
    speed_text: String,
}

fn format_bytes(bytes: f64, decimals: usize) -> String {
    let n = bytes.max(0.0);
    if n < 1024.0 {
        format!("{:.0} B", n.round())
    } else if n < 1_048_576.0 {
        format!("{:.*} KB", decimals, n / 1024.0)
    } else if n < 1_073_741_824.0 {
        format!("{:.*} MB", decimals, n / 1_048_576.0)
    } else {
        format!("{:.*} GB", decimals, n / 1_073_741_824.0)
    }
}

fn fetch_snapshot(known_rev: u64, include_account: bool) -> Option<DaemonSnapshot> {
    let path = format!(
        "/api/status?known_rev={known_rev}&include_account={}",
        u8::from(include_account)
    );
    http_request(
        "GET",
        &path,
        None,
        if include_account { 6000 } else { 2500 },
    )
    .ok()
    .and_then(|v| serde_json::from_value(v).ok())
}

fn run_worker_task(t: WorkerTask, evt_tx: &mpsc::Sender<WorkerEvent>, known_rev: &mut u64) {
    let toast = |msg: String| {
        if !msg.is_empty() {
            let _ = evt_tx.send(WorkerEvent::Toast(msg));
        }
    };
    let resp = http_request("POST", t.path, Some(&t.body), t.timeout_ms);
    if t.wait_ms > 0 {
        thread::sleep(Duration::from_millis(t.wait_ms));
    }
    match (t.check, resp) {
        (CheckMode::None, _) => {
            if let Some(m) = t.ok_toast {
                toast(m);
            }
        }
        (CheckMode::OkBool, Ok(r)) if r["ok"].as_bool() == Some(true) => {
            if let Some(m) = t.ok_toast {
                toast(r["msg"].as_str().map(str::to_string).unwrap_or(m));
            }
        }
        (CheckMode::OkBool, Ok(r)) => toast(r["msg"].as_str().unwrap_or(t.err_toast).to_string()),
        (CheckMode::CodeZero, Ok(r)) if r["code"].as_i64() == Some(0) => {}
        (CheckMode::CodeZero, Ok(r)) => toast(r["msg"].as_str().unwrap_or(t.err_toast).to_string()),
        (CheckMode::StopAcc, Ok(r))
            if r["local_only"].as_bool() == Some(true) || r["code"].as_i64() == Some(0) => {}
        (CheckMode::StopAcc, Ok(r)) => {
            toast(format!(
                "已断开隧道，但暂停时长失败：{}",
                r["msg"].as_str().unwrap_or("请检查账号状态")
            ));
        }
        (CheckMode::SaveToken, Ok(r)) => toast(
            if r["response"]["code"].as_i64() == Some(0) {
                "凭证验证通过，已完成绑定与同步"
            } else {
                "已写入凭证，但官网校验未通过"
            }
            .to_string(),
        ),
        (_, Err(_)) => toast(t.err_toast.to_string()),
    }
    if t.reset_rev {
        *known_rev = 0;
    }
    if t.snapshot_after {
        if let Some(snap) = fetch_snapshot(*known_rev, t.refresh_acct) {
            *known_rev = snap.profiles_rev;
            let _ = evt_tx.send(WorkerEvent::Snapshot(Box::new(snap)));
        }
    }
    if let Some(op) = t.busy {
        let _ = evt_tx.send(WorkerEvent::ClearBusy(op));
    }
}

fn spawn_worker(cmd_rx: mpsc::Receiver<WorkerTask>, evt_tx: mpsc::Sender<WorkerEvent>) {
    thread::spawn(move || {
        let (mut known_rev, mut ticks) = (0u64, 0u64);
        let mut last_poll = Instant::now() - Duration::from_secs(10);
        loop {
            while let Ok(task) = cmd_rx.try_recv() {
                run_worker_task(task, &evt_tx, &mut known_rev);
            }
            if last_poll.elapsed() >= Duration::from_secs(2) {
                if let Some(snap) = fetch_snapshot(known_rev, ticks.is_multiple_of(30)) {
                    known_rev = snap.profiles_rev;
                    let _ = evt_tx.send(WorkerEvent::Snapshot(Box::new(snap)));
                }
                ticks += 1;
                last_poll = Instant::now();
            }
            thread::sleep(Duration::from_millis(60));
        }
    });
}

fn section_card(cx: &Context<AppView>) -> Div {
    v_flex()
        .w_full()
        .p_4()
        .gap(px(2.))
        .rounded_lg()
        .bg(cx.theme().tokens.group_box.background)
        .border_1()
        .border_color(cx.theme().border)
}

fn card_title(title: &'static str, cx: &Context<AppView>) -> impl IntoElement {
    div()
        .pb(px(4.))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().muted_foreground)
        .child(title)
}

fn value_row(title: &'static str, value: String, cx: &Context<AppView>) -> impl IntoElement {
    h_flex()
        .w_full()
        .justify_between()
        .gap_3()
        .py(px(8.))
        .child(div().text_sm().child(title))
        .child(
            div()
                .flex_none()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(value),
        )
}

fn action_row(
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    trailing: impl IntoElement,
    cx: &Context<AppView>,
) -> impl IntoElement {
    let title: SharedString = title.into();
    let subtitle: SharedString = subtitle.into();
    h_flex()
        .w_full()
        .justify_between()
        .gap_3()
        .py(px(8.))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(subtitle),
                ),
        )
        .child(div().flex_none().child(trailing))
}

impl AppView {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        cmd_tx: mpsc::Sender<WorkerTask>,
        evt_tx: mpsc::Sender<WorkerEvent>,
        evt_rx: mpsc::Receiver<WorkerEvent>,
    ) -> Self {
        let region_search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("搜索地区、大洲或缩写（如 jp、hk）…")
        });
        let token_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("粘贴新的 Token")
                .masked(true)
        });
        let dns_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("留空则使用网关 DNS，例如 223.5.5.5:53")
        });

        let search_sub = cx.subscribe_in(
            &region_search,
            window,
            |this: &mut Self, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.region_query = input.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        let token_sub = cx.subscribe_in(
            &token_input,
            window,
            |this: &mut Self, _input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.apply_token(window, cx);
                }
            },
        );
        let dns_sub = cx.subscribe_in(
            &dns_input,
            window,
            |this: &mut Self, _input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.apply_dns(window, cx);
                }
            },
        );
        cx.observe_window_appearance(window, |_this, window, cx| {
            Theme::sync_system_appearance(Some(window), cx);
        })
        .detach();
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        cx.spawn_in(window, async move |this, cx| {
            let mut tick = 0u64;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                tick = tick.wrapping_add(1);
                let mut events = Vec::new();
                while let Ok(evt) = evt_rx.try_recv() {
                    events.push(evt);
                }
                let tick_notify = tick.is_multiple_of(5);
                let updated = this.update_in(cx, |this, window, cx| {
                    let had_events = !events.is_empty();
                    for evt in events {
                        match evt {
                            WorkerEvent::Snapshot(snap) => {
                                this.apply_snapshot(*snap, window, cx);
                            }
                            WorkerEvent::Toast(msg) => {
                                window.push_notification(Notification::info(msg), cx);
                            }
                            WorkerEvent::ClearBusy(op) => this.clear_busy(op),
                        }
                    }
                    if had_events || (tick_notify && this.started_at.is_some()) {
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();

        Self {
            cmd_tx,
            evt_tx,
            _subs: vec![search_sub, token_sub, dns_sub],
            snap: DaemonSnapshot::default(),
            profiles: Vec::new(),
            account: AccountSnapshot::default(),
            connected: false,
            selected_area: String::new(),
            region_search,
            token_input,
            dns_input,
            region_query: String::new(),
            focus_handle,
            page: Page::Main,
            busy: None,
            started_at: None,
            last_sample: None,
            speed_text: "—".into(),
        }
    }

    fn send(&self, task: WorkerTask) {
        let _ = self.cmd_tx.send(task);
    }

    fn is_busy(&self, op: BusyOp) -> bool {
        self.busy.as_ref().is_some_and(|(cur, _)| *cur == op)
    }

    fn busy_label(&self) -> String {
        self.busy
            .as_ref()
            .map(|(_, label)| label.clone())
            .filter(|label| !label.is_empty())
            .unwrap_or_else(|| "节点".into())
    }

    fn set_busy(&mut self, op: BusyOp, label: &str, cx: &mut Context<Self>) {
        self.busy = Some((op, label.to_string()));
        cx.notify();
    }

    fn clear_busy(&mut self, op: BusyOp) {
        if self.is_busy(op) {
            self.busy = None;
        }
    }

    fn apply_snapshot(
        &mut self,
        mut snap: DaemonSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.connected = true;
        if let Some(profiles) = snap.profiles.take() {
            self.profiles = profiles;
        }
        if let Some(account) = snap.account.take() {
            self.account = account;
        }
        self.snap = snap;

        if self.snap.is_accelerating {
            self.started_at.get_or_insert_with(Instant::now);
            let now = Instant::now();
            if let Some((prx, ptx, pts)) = self.last_sample {
                let dt = now.duration_since(pts).as_secs_f64();
                if dt > 0.1 {
                    let rx = self.snap.rx_bytes.saturating_sub(prx) as f64 / dt;
                    let tx = self.snap.tx_bytes.saturating_sub(ptx) as f64 / dt;
                    self.speed_text =
                        format!("↓ {}/s  ↑ {}/s", format_bytes(rx, 0), format_bytes(tx, 0));
                }
            }
            self.last_sample = Some((self.snap.rx_bytes, self.snap.tx_bytes, now));
        } else {
            self.started_at = None;
            self.last_sample = None;
            self.speed_text = "—".into();
        }

        if self.snap.is_accelerating && !self.snap.active_area.is_empty() {
            self.selected_area = self.snap.active_area.clone();
        } else if self.selected_area.is_empty()
            && !self.snap.last_area.is_empty()
            && self.profiles.iter().any(|p| p.area == self.snap.last_area)
        {
            self.selected_area = self.snap.last_area.clone();
        } else if !self.profiles.is_empty()
            && !self.profiles.iter().any(|p| p.area == self.selected_area)
        {
            self.selected_area = self.profiles[0].area.clone();
        }

        let dns_focused = self.dns_input.read(cx).focus_handle(cx).is_focused(window);
        let current_dns = self.dns_input.read(cx).value();
        if !dns_focused && current_dns.as_ref() != self.account.custom_dns.as_str() {
            let custom_dns = self.account.custom_dns.clone();
            self.dns_input
                .update(cx, |state, cx| state.set_value(custom_dns, window, cx));
        }
        cx.notify();
    }

    fn start_area(&mut self, area: String, name: &str, cx: &mut Context<Self>) {
        self.set_busy(BusyOp::Starting, name, cx);
        self.send(
            WorkerTask::post(
                "/api/acc/start",
                json!({"area": area, "recover": true}),
                12000,
            )
            .check(CheckMode::OkBool, "启动加速失败，请检查守护服务状态")
            .busy(BusyOp::Starting)
            .acct(),
        );
    }

    fn stop_acc(&mut self, cx: &mut Context<Self>) {
        self.set_busy(BusyOp::Stopping, "", cx);
        self.send(
            WorkerTask::post("/api/account/pause", json!({}), 8000)
                .check(CheckMode::StopAcc, "停止加速失败")
                .busy(BusyOp::Stopping)
                .acct(),
        );
    }

    fn save_token_task(token: String, auto_pause: bool) -> WorkerTask {
        WorkerTask::post(
            "/api/account/save-token",
            json!({"account_token": token, "auto_pause_on_stop": auto_pause}),
            15000,
        )
        .check(CheckMode::SaveToken, "保存凭证失败")
        .busy(BusyOp::LoginPopup)
        .acct()
    }

    fn start_popup_login(
        &mut self,
        open_settings: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !has_login_browser() {
            if open_settings {
                self.page = Page::Settings;
            }
            window.push_notification(
                Notification::warning("未检测到可用浏览器（Chromium / Firefox），请手动填入 Token"),
                cx,
            );
            cx.notify();
            return;
        }
        let auto_pause = self.account.auto_pause_on_stop;
        let cmd_tx = self.cmd_tx.clone();
        let evt_tx = self.evt_tx.clone();
        self.set_busy(BusyOp::LoginPopup, "", cx);
        thread::spawn(move || match run_browser_login_popup() {
            Ok(token) => {
                let _ = cmd_tx.send(Self::save_token_task(token, auto_pause));
            }
            Err(msg) => {
                let _ = evt_tx.send(WorkerEvent::ClearBusy(BusyOp::LoginPopup));
                let _ = evt_tx.send(WorkerEvent::Toast(msg));
            }
        });
    }

    fn apply_token(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let token = self.token_input.read(cx).value().trim().to_string();
        if token.is_empty() {
            window.push_notification(Notification::warning("请粘贴完整的新 Token"), cx);
            return;
        }
        self.token_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.set_busy(BusyOp::LoginPopup, "", cx);
        let auto_pause = self.account.auto_pause_on_stop;
        self.send(Self::save_token_task(token, auto_pause));
    }

    fn apply_dns(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let dns = self.dns_input.read(cx).value().trim().to_string();
        let msg = if dns.is_empty() {
            "已恢复使用默认网关 DNS".to_string()
        } else {
            format!("已保存直连 DNS：{dns}")
        };
        self.send(
            WorkerTask::post("/api/account/save-token", json!({"custom_dns": dns}), 5000)
                .ok(msg)
                .reset_rev()
                .acct(),
        );
    }

    fn open_region_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.region_query.clear();
        self.region_search
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.page = Page::Regions;
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn select_region(
        &mut self,
        area: &str,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_area = area.to_string();
        let switch = self.snap.is_accelerating && self.snap.active_area != area;
        self.page = Page::Main;
        self.focus_handle.focus(window, cx);
        self.send(
            WorkerTask::post("/api/account/save-token", json!({"last_area": area}), 3000).no_snap(),
        );
        if switch {
            self.start_area(area.to_string(), name, cx);
        }
        cx.notify();
    }

    fn on_main_toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_acc = self.snap.is_accelerating;
        let picked = self
            .profiles
            .iter()
            .find(|p| p.area == self.selected_area)
            .cloned();
        if is_acc {
            self.stop_acc(cx);
        } else if let Some(p) = picked {
            self.start_area(p.area, &p.name, cx);
        } else {
            self.open_region_page(window, cx);
            window.push_notification(Notification::info("请先选择加速区服"), cx);
        }
    }

    fn on_account_toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (cfg, valid, paused, acc) = (
            self.account.configured,
            self.account.valid,
            self.account.paused,
            self.snap.is_accelerating,
        );
        if !cfg || !valid {
            self.start_popup_login(true, window, cx);
        } else if !paused && acc {
            self.stop_acc(cx);
        } else {
            self.set_busy(BusyOp::AccountToggle, "", cx);
            let (ep, err) = if paused {
                ("/api/account/recover", "恢复时长失败")
            } else {
                ("/api/account/pause", "暂停时长失败")
            };
            self.send(
                WorkerTask::post(ep, json!({}), 8000)
                    .check(CheckMode::CodeZero, err)
                    .busy(BusyOp::AccountToggle)
                    .acct(),
            );
        }
    }

    fn switch_node(&mut self, cx: &mut Context<Self>) {
        self.set_busy(BusyOp::SwitchingNode, "", cx);
        self.send(
            WorkerTask::post("/api/acc/switch-node", json!({}), 15000)
                .check(CheckMode::OkBool, "切换节点失败")
                .busy(BusyOp::SwitchingNode),
        );
    }

    fn refresh_nodes(&mut self, cx: &mut Context<Self>) {
        self.set_busy(BusyOp::RefreshNodes, "", cx);
        self.send(
            WorkerTask::post("/api/profiles/refresh", json!({}), 10000)
                .check(CheckMode::OkBool, "同步云端节点失败")
                .busy(BusyOp::RefreshNodes)
                .reset_rev()
                .ok("已同步云端最新节点池"),
        );
    }

    fn restart_service(&mut self, cx: &mut Context<Self>) {
        self.set_busy(BusyOp::RestartService, "", cx);
        self.send(
            WorkerTask::post("/api/service-restart", json!({}), 10000)
                .busy(BusyOp::RestartService)
                .acct()
                .wait(800)
                .ok("加速守护服务已重启"),
        );
    }

    fn repair_device(&mut self) {
        self.send(
            WorkerTask::post("/api/device/repair", json!({}), 6000)
                .ok("已执行设备绑定修复")
                .no_snap(),
        );
    }

    fn cleanup_net(&mut self) {
        self.send(WorkerTask::post("/api/cleanup-net", json!({}), 5000).ok("已清理残留防火墙规则"));
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let title = match self.page {
            Page::Main => "Leinux",
            Page::Regions => "选择加速区服",
            Page::Settings => "首选项",
        };
        h_flex()
            .h(px(54.))
            .flex_none()
            .px(px(16.))
            .gap(px(8.))
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .flex_1()
                    .gap(px(6.))
                    .min_w_0()
                    .when(self.page != Page::Main, |el| {
                        el.child(
                            Button::new("nav-back")
                                .ghost()
                                .icon(IconName::ArrowLeft)
                                .tooltip("返回")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.page = Page::Main;
                                    this.focus_handle.focus(window, cx);
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .when(
                        self.page == Page::Main && self.connected && !self.snap.service_active,
                        |el| {
                            el.child(
                                div()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded_sm()
                                    .bg(cx.theme().danger.opacity(0.15))
                                    .text_color(cx.theme().danger)
                                    .text_xs()
                                    .child("服务异常"),
                            )
                        },
                    ),
            )
            .when(self.page == Page::Main, |el| {
                el.child(
                    Button::new("open-settings")
                        .ghost()
                        .icon(IconName::Settings)
                        .tooltip("首选项")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.page = Page::Settings;
                            this.focus_handle.focus(window, cx);
                            cx.notify();
                        })),
                )
            })
    }

    fn render_hero(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let busy_start = self.is_busy(BusyOp::Starting);
        let busy_stop = self.is_busy(BusyOp::Stopping);
        let can_op = self.connected && self.snap.service_active && !self.profiles.is_empty();

        let (title, sub, active, btn_label, btn_loading, btn_enabled, btn_danger) = if busy_start {
            (
                "正在连接".to_string(),
                format!("正在恢复时长并连接 {}…", self.busy_label()),
                true,
                "连接中…".to_string(),
                true,
                false,
                false,
            )
        } else if busy_stop {
            (
                "正在断开".to_string(),
                "正在断开隧道并暂停时长…".to_string(),
                true,
                "断开中…".to_string(),
                true,
                false,
                true,
            )
        } else if self.snap.is_accelerating {
            let name = self
                .profiles
                .iter()
                .find(|p| p.area == self.snap.active_area)
                .map_or(self.snap.active_area.as_str(), |p| p.name.as_str());
            let secs = self.started_at.map_or(0, |t| t.elapsed().as_secs());
            let hms = format!(
                "{:02}:{:02}:{:02}",
                secs / 3600,
                (secs % 3600) / 60,
                secs % 60
            );
            let sub = if self.snap.scoped_procs > 0 {
                format!("{name} · 进程专享 · {hms}")
            } else {
                format!("{name} · {hms}")
            };
            (
                "已加速".to_string(),
                sub,
                true,
                "停止加速".to_string(),
                false,
                can_op,
                true,
            )
        } else {
            let title = if !self.connected {
                "正在连接服务…"
            } else if self.snap.service_active {
                "未加速"
            } else {
                "服务未运行"
            };
            (
                title.to_string(),
                "非官方的雷神加速器 Linux 客户端".to_string(),
                false,
                "启动加速".to_string(),
                false,
                can_op,
                false,
            )
        };

        let accent = if active {
            cx.theme().primary
        } else {
            cx.theme().muted_foreground
        };
        let mut button = Button::new("main-toggle")
            .label(btn_label)
            .h(px(42.))
            .w(px(220.))
            .rounded_full()
            .loading(btn_loading)
            .disabled(!btn_enabled || btn_loading)
            .on_click(cx.listener(|this, _, window, cx| this.on_main_toggle(window, cx)));
        button = if btn_danger {
            button.danger()
        } else {
            button.primary()
        };

        v_flex()
            .w_full()
            .items_center()
            .gap(px(8.))
            .pt(px(22.))
            .pb(px(10.))
            .child(
                div()
                    .size(px(82.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(accent.opacity(0.12))
                    .child(
                        Icon::new(IconName::Network)
                            .size(px(40.))
                            .text_color(accent),
                    ),
            )
            .child(
                div()
                    .id("hero-title")
                    .test_support()
                    .role(Role::Label)
                    .aria_value(title.clone())
                    .text_2xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                div()
                    .id("hero-subtitle")
                    .test_support()
                    .role(Role::Label)
                    .aria_value(sub.clone())
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(sub),
            )
            .child(div().pt(px(8.)).child(button))
    }

    fn render_region_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (name, sub) = match self.profiles.iter().find(|p| p.area == self.selected_area) {
            Some(p) => (
                p.name.clone(),
                format!("{} · {} 个节点", p.continent, p.node_count),
            ),
            None => ("未选择".to_string(), "点击选择加速区服".to_string()),
        };
        section_card(cx).child(
            h_flex()
                .id("open-regions")
                .test_support()
                .role(Role::Button)
                .aria_label(format!("加速区服：{name}"))
                .aria_description(sub.clone())
                .w_full()
                .gap(px(12.))
                .p(px(2.))
                .rounded_md()
                .cursor_pointer()
                .hover(|style| style.bg(cx.theme().list_hover))
                .on_click(cx.listener(|this, _, window, cx| this.open_region_page(window, cx)))
                .child(
                    div()
                        .size(px(38.))
                        .flex_none()
                        .rounded_md()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(cx.theme().primary.opacity(0.12))
                        .child(
                            Icon::new(IconName::Globe)
                                .size(px(18.))
                                .text_color(cx.theme().primary),
                        ),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(1.))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child("加速区服"),
                        )
                        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(name))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(sub),
                        ),
                )
                .child(
                    Icon::new(IconName::ChevronRight)
                        .size(px(16.))
                        .text_color(cx.theme().muted_foreground),
                ),
        )
    }

    fn render_connection_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let acc = self.snap.is_accelerating;
        let delay = if acc && self.snap.net_delay > 0 {
            format!("{} ms", self.snap.net_delay)
        } else {
            "—".into()
        };
        let loss = if acc {
            format!("{} %", self.snap.loss_rate)
        } else {
            "—".into()
        };
        let node = if acc {
            if self.snap.active_node.is_empty() {
                "已连接".to_string()
            } else {
                self.snap.active_node.clone()
            }
        } else {
            "—".into()
        };
        let speed = if acc {
            self.speed_text.clone()
        } else {
            "—".into()
        };
        let total = format_bytes((self.snap.rx_bytes + self.snap.tx_bytes) as f64, 1);
        let iface = if self.snap.traffic_iface.is_empty() {
            if self.snap.udp_6066.is_empty() {
                "—".to_string()
            } else {
                self.snap.udp_6066.clone()
            }
        } else if self.snap.scoped_procs > 0 {
            format!(
                "进程专享 · {} · {}",
                self.snap.traffic_iface, self.snap.udp_6066
            )
        } else {
            format!("{} · {}", self.snap.traffic_iface, self.snap.udp_6066)
        };

        let sw_busy = self.is_busy(BusyOp::SwitchingNode);
        let can_sw = acc && !self.is_busy(BusyOp::Starting) && !self.is_busy(BusyOp::Stopping);
        let switch_btn = Button::new("switch-node")
            .label(if sw_busy {
                "切换中…"
            } else {
                "切换节点"
            })
            .loading(sw_busy)
            .disabled(!can_sw || sw_busy)
            .on_click(cx.listener(|this, _, _, cx| this.switch_node(cx)));

        section_card(cx)
            .child(card_title("连接", cx))
            .child(value_row("节点延迟", delay, cx))
            .child(value_row("丢包率", loss, cx))
            .child(action_row("当前节点", node, switch_btn, cx))
            .child(value_row("实时速率", speed, cx))
            .child(value_row("累计流量", total, cx))
            .child(value_row("隧道", iface, cx))
    }

    fn render_account_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let a = &self.account;
        let busy_toggle = self.is_busy(BusyOp::AccountToggle);
        let busy_login = self.is_busy(BusyOp::LoginPopup);
        let (title, subtitle, label, loading) = if a.configured && a.valid {
            (
                format!("{} 小时 {} 分", a.hours, a.mins),
                if a.paused {
                    "时长已暂停".to_string()
                } else {
                    "时长计时中".to_string()
                },
                if busy_toggle {
                    "处理中…".to_string()
                } else if a.paused {
                    "恢复时长".to_string()
                } else {
                    "暂停时长".to_string()
                },
                busy_toggle || busy_login,
            )
        } else if a.configured {
            (
                "账号凭证已失效".to_string(),
                "点击右侧重新登录，自动刷新凭证与绑定".to_string(),
                if busy_login {
                    "等待登录…".to_string()
                } else {
                    "重新登录".to_string()
                },
                busy_login,
            )
        } else {
            (
                "未登录雷神账号".to_string(),
                "点击右侧弹出登录小窗口，自动完成绑定与同步".to_string(),
                if busy_login {
                    "等待登录…".to_string()
                } else {
                    "登录账号".to_string()
                },
                busy_login,
            )
        };
        let button = Button::new("account-toggle")
            .label(label)
            .loading(loading)
            .disabled(loading)
            .on_click(cx.listener(|this, _, window, cx| this.on_account_toggle(window, cx)));

        section_card(cx)
            .child(card_title("雷神账号", cx))
            .child(action_row(title, subtitle, button, cx))
    }

    fn render_main(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("main-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(560.))
                    .mx_auto()
                    .p(px(20.))
                    .gap(px(14.))
                    .child(self.render_hero(cx))
                    .child(self.render_region_card(cx))
                    .child(self.render_connection_card(cx))
                    .child(self.render_account_card(cx)),
            )
    }

    fn render_regions(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.region_query.trim().to_ascii_lowercase();
        let mut groups: Vec<(&'static str, Vec<&ProfileSummary>)> = Vec::new();
        let mut total = 0usize;
        for cont in CONTINENT_ORDER {
            let items: Vec<&ProfileSummary> = self
                .profiles
                .iter()
                .filter(|p| {
                    p.continent == cont
                        && (query.is_empty()
                            || p.name.to_ascii_lowercase().contains(&query)
                            || p.area.to_ascii_lowercase().contains(&query)
                            || p.continent.to_ascii_lowercase().contains(&query))
                })
                .collect();
            if !items.is_empty() {
                total += items.len();
                groups.push((cont, items));
            }
        }

        let mut list = v_flex()
            .w_full()
            .max_w(px(560.))
            .mx_auto()
            .px(px(20.))
            .pt(px(8.))
            .pb(px(24.))
            .gap(px(14.));

        if total == 0 {
            list = list.child(
                v_flex()
                    .w_full()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .py(px(64.))
                    .child(
                        Icon::new(IconName::Search)
                            .size(px(36.))
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child("未找到匹配区服"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("可尝试搜索其他地区名称、大洲或区服缩写"),
                    ),
            );
        } else {
            for (cont, items) in groups {
                let mut card = v_flex()
                    .w_full()
                    .rounded_lg()
                    .bg(cx.theme().tokens.group_box.background)
                    .border_1()
                    .border_color(cx.theme().border)
                    .overflow_hidden();
                for (idx, p) in items.iter().enumerate() {
                    if idx > 0 {
                        card = card.child(div().h(px(1.)).w_full().bg(cx.theme().border));
                    }
                    let selected = p.area == self.selected_area;
                    let area = p.area.clone();
                    let name = p.name.clone();
                    let a11y_label = format!(
                        "{}，{}，{} 个节点",
                        p.name,
                        p.area.to_uppercase(),
                        p.node_count
                    );
                    let mut row = h_flex()
                        .id(format!("region-{}", p.area))
                        .test_support()
                        .role(Role::Button)
                        .aria_label(a11y_label)
                        .aria_selected(selected)
                        .w_full()
                        .px(px(14.))
                        .py(px(10.))
                        .gap(px(12.))
                        .cursor_pointer()
                        .hover(|style| style.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.select_region(&area, &name, window, cx);
                        }))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(1.))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(if selected {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .child(p.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!(
                                            "{} · {} 个节点",
                                            p.area.to_uppercase(),
                                            p.node_count
                                        )),
                                ),
                        );
                    if selected {
                        row = row.child(
                            Icon::new(IconName::Check)
                                .size(px(16.))
                                .text_color(cx.theme().primary),
                        );
                    }
                    card = card.child(row);
                }
                list = list.child(
                    v_flex()
                        .gap(px(6.))
                        .child(
                            h_flex()
                                .justify_between()
                                .px(px(2.))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().muted_foreground)
                                        .child(cont),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!("{} 个区服", items.len())),
                                ),
                        )
                        .child(card),
                );
            }
        }

        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                div().flex_none().px(px(20.)).pt(px(14.)).pb(px(6.)).child(
                    div().w_full().max_w(px(560.)).mx_auto().child(
                        Input::new(&self.region_search)
                            .cleanable(true)
                            .aria_label("搜索区服")
                            .prefix(
                                Icon::new(IconName::Search)
                                    .size(px(16.))
                                    .text_color(cx.theme().muted_foreground),
                            ),
                    ),
                ),
            )
            .child(
                div()
                    .id("regions-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .child(list),
            )
    }

    fn render_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let a = &self.account;
        let expired = a.configured && !a.valid;
        let (login_subtitle, login_label) = if a.configured && a.valid {
            (
                format!("已绑定：{}（{}）", a.sub_text, a.token_hint),
                "重新登录".to_string(),
            )
        } else if expired {
            (
                format!("当前凭证已过期（{}），请重新登录", a.token_hint),
                "重新登录".to_string(),
            )
        } else {
            (
                "弹出官方小窗口登录，自动提取凭证并绑定本机".to_string(),
                "打开登录窗".to_string(),
            )
        };
        let auto_pause = a.auto_pause_on_stop;
        let gw = if a.detected_gateway_dns.is_empty() {
            "223.5.5.5:53".to_string()
        } else {
            a.detected_gateway_dns.clone()
        };
        let login_busy = self.is_busy(BusyOp::LoginPopup);
        let refresh_busy = self.is_busy(BusyOp::RefreshNodes);
        let restart_busy = self.is_busy(BusyOp::RestartService);

        let login_btn = Button::new("login-browser")
            .label(if login_busy {
                "等待登录…"
            } else {
                login_label.as_str()
            })
            .loading(login_busy)
            .disabled(login_busy)
            .when(expired || !a.configured, |btn| btn.primary())
            .on_click(cx.listener(|this, _, window, cx| this.start_popup_login(false, window, cx)));

        let token_label = if expired {
            "手动填入 Token（凭证已失效）"
        } else {
            "手动填入 Token（备用）"
        };
        let token_section = v_flex()
            .w_full()
            .gap(px(6.))
            .pt(px(6.))
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if expired {
                        cx.theme().danger
                    } else {
                        cx.theme().muted_foreground
                    })
                    .child(token_label),
            )
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(
                        div().flex_1().child(
                            Input::new(&self.token_input)
                                .cleanable(true)
                                .mask_toggle()
                                .aria_label("手动填入 Token"),
                        ),
                    )
                    .child(
                        Button::new("apply-token")
                            .label("应用")
                            .disabled(login_busy)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.apply_token(window, cx)),
                            ),
                    ),
            );

        let auto_pause_row = action_row(
            "停止加速时暂停时长",
            "关机或停止服务时同样生效",
            Switch::new("auto-pause")
                .checked(auto_pause)
                .accessibility_label("停止加速时暂停时长")
                .on_change(cx.listener(|this, checked, _, cx| {
                    this.account.auto_pause_on_stop = *checked;
                    this.send(
                        WorkerTask::post(
                            "/api/account/save-token",
                            json!({"auto_pause_on_stop": *checked}),
                            4000,
                        )
                        .no_snap(),
                    );
                    cx.notify();
                })),
            cx,
        );

        let dns_section =
            v_flex()
                .w_full()
                .gap(px(6.))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(cx.theme().muted_foreground)
                        .child("直连 DNS"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("留空则使用网关 DNS（{gw}）")),
                )
                .child(
                    h_flex()
                        .gap(px(8.))
                        .child(
                            div().flex_1().child(
                                Input::new(&self.dns_input)
                                    .cleanable(true)
                                    .aria_label("直连 DNS"),
                            ),
                        )
                        .child(Button::new("apply-dns").label("应用").on_click(
                            cx.listener(|this, _, window, cx| this.apply_dns(window, cx)),
                        )),
                );

        let maintenance = section_card(cx)
            .child(card_title("维护", cx))
            .child(action_row(
                "同步云端节点",
                "从雷神云端拉取全部区服最新节点",
                Button::new("refresh-nodes")
                    .label(if refresh_busy {
                        "同步中…"
                    } else {
                        "同步"
                    })
                    .loading(refresh_busy)
                    .disabled(refresh_busy)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_nodes(cx))),
                cx,
            ))
            .child(action_row(
                "重启守护服务",
                "重启 leinux-core 核心服务",
                Button::new("restart-service")
                    .label(if restart_busy {
                        "重启中…"
                    } else {
                        "重启"
                    })
                    .loading(restart_busy)
                    .disabled(restart_busy)
                    .on_click(cx.listener(|this, _, _, cx| this.restart_service(cx))),
                cx,
            ))
            .child(action_row(
                "修复设备绑定",
                "重新向雷神同步本机设备",
                Button::new("repair-device")
                    .label("修复")
                    .on_click(cx.listener(|this, _, _, _| this.repair_device())),
                cx,
            ))
            .child(action_row(
                "清理防火墙规则",
                "移除残留的 iptables 规则",
                Button::new("cleanup-net")
                    .label("清理")
                    .danger()
                    .on_click(cx.listener(|this, _, _, _| this.cleanup_net())),
                cx,
            ));

        let version_text = if self.snap.version.is_empty() {
            format!("Leinux {} · 雷神核心 —", env!("CARGO_PKG_VERSION"))
        } else {
            format!(
                "Leinux {} · 雷神核心 {}",
                env!("CARGO_PKG_VERSION"),
                self.snap.version
            )
        };

        div()
            .id("settings-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(560.))
                    .mx_auto()
                    .p(px(20.))
                    .gap(px(14.))
                    .child(
                        section_card(cx)
                            .child(card_title("雷神账号", cx))
                            .child(action_row("网页一键登录", login_subtitle, login_btn, cx))
                            .child(token_section)
                            .child(auto_pause_row),
                    )
                    .child(
                        section_card(cx)
                            .child(card_title("网络", cx))
                            .child(dns_section),
                    )
                    .child(maintenance)
                    .child(
                        v_flex()
                            .items_center()
                            .gap(px(2.))
                            .py(px(8.))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(version_text),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("非官方 Linux 客户端"),
                            ),
                    ),
            )
    }
}

impl Render for AppView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = cx.theme().background;
        let fg = cx.theme().foreground;
        v_flex()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                this.page = Page::Settings;
                cx.notify();
            }))
            .on_action(|_: &CloseWindow, window, _| {
                window.remove_window();
            })
            .on_action(|_: &Quit, _, cx| {
                cx.quit();
            })
            .child(self.render_header(cx))
            .child(match self.page {
                Page::Main => self.render_main(cx).into_any_element(),
                Page::Regions => self.render_regions(cx).into_any_element(),
                Page::Settings => self.render_settings(cx).into_any_element(),
            })
    }
}

pub fn run_gui() {
    if env::var_os("WAYLAND_DISPLAY").is_none() {
        eprintln!(
            "错误: 当前 gpui-ui 分支仅启用 Wayland 后端，请在 Wayland 会话中运行（未检测到 WAYLAND_DISPLAY）。"
        );
        return;
    }
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let (evt_tx, evt_rx) = mpsc::channel();
    spawn_worker(cmd_rx, evt_tx.clone());

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            gpui_kit::component::set_locale("zh-CN");
            cx.bind_keys([
                KeyBinding::new("ctrl-,", OpenSettings, None),
                KeyBinding::new("ctrl-w", CloseWindow, None),
                KeyBinding::new("ctrl-q", Quit, None),
            ]);
            cx.on_action(|_: &CloseWindow, cx| {
                if let Some(window) = cx.active_window() {
                    let _ = window.update(cx, |_, window, _| window.remove_window());
                }
            });
            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let bounds = Bounds::centered(None, size(px(460.), px(720.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Leinux".into()),
                    ..Default::default()
                }),
                app_id: Some(APP_ID.into()),
                window_min_size: Some(size(px(400.), px(560.))),
                ..Default::default()
            };
            let cmd_tx = cmd_tx.clone();
            let evt_tx = evt_tx.clone();
            gpui_kit::open_window(options, cx, move |window, cx| {
                Theme::sync_system_appearance(Some(window), cx);
                let cmd_tx = cmd_tx.clone();
                let evt_tx = evt_tx.clone();
                cx.new(|cx| AppView::new(window, cx, cmd_tx, evt_tx, evt_rx))
            })
            .detach_and_log_err(cx);
        });
}
