use crate::gui_install::{self, LaunchPlan, RuntimeStatus};
use crate::http_request;
use crate::login::{has_login_browser, run_browser_login_popup};
use crate::types::{AccountSnapshot, DaemonSnapshot, ProfileSummary, RunningApp, CONTINENT_ORDER};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    notification::Notification,
    spinner::Spinner,
    switch::Switch,
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, Theme,
    WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use serde_json::{json, Value};
use std::env;
use std::process::Command;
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
    RuntimeInstall,
    RuntimeUninstall,
    SystemUpdate,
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
    method: &'static str,
    path: &'static str,
    body: Value,
    timeout_ms: u64,
    check: CheckMode,
    busy: Option<BusyOp>,
    refresh_acct: bool,
    reset_rev: bool,
    ok_toast: Option<String>,
    err_toast: &'static str,
    snapshot_after: bool,
    fetch_apps: bool,
    restart_services: bool,
    runtime_install: bool,
    runtime_uninstall: bool,
}

impl WorkerTask {
    fn post(path: &'static str, body: Value, timeout_ms: u64) -> Self {
        Self {
            method: "POST",
            path,
            body,
            timeout_ms,
            check: CheckMode::None,
            busy: None,
            refresh_acct: false,
            reset_rev: false,
            ok_toast: None,
            err_toast: "",
            snapshot_after: true,
            fetch_apps: false,
            restart_services: false,
            runtime_install: false,
            runtime_uninstall: false,
        }
    }

    fn get_apps() -> Self {
        Self {
            method: "GET",
            path: "/api/apps",
            body: Value::Null,
            timeout_ms: 5000,
            check: CheckMode::None,
            busy: None,
            refresh_acct: false,
            reset_rev: false,
            ok_toast: None,
            err_toast: "",
            snapshot_after: false,
            fetch_apps: true,
            restart_services: false,
            runtime_install: false,
            runtime_uninstall: false,
        }
    }

    fn restart_services() -> Self {
        Self {
            method: "",
            path: "",
            body: Value::Null,
            timeout_ms: 0,
            check: CheckMode::None,
            busy: None,
            refresh_acct: false,
            reset_rev: false,
            ok_toast: None,
            err_toast: "",
            snapshot_after: false,
            fetch_apps: false,
            restart_services: true,
            runtime_install: false,
            runtime_uninstall: false,
        }
    }

    fn install_runtime() -> Self {
        Self {
            method: "",
            path: "",
            body: Value::Null,
            timeout_ms: 0,
            check: CheckMode::None,
            busy: None,
            refresh_acct: false,
            reset_rev: false,
            ok_toast: None,
            err_toast: "",
            snapshot_after: false,
            fetch_apps: false,
            restart_services: false,
            runtime_install: true,
            runtime_uninstall: false,
        }
    }

    fn uninstall_runtime() -> Self {
        Self {
            method: "",
            path: "",
            body: Value::Null,
            timeout_ms: 0,
            check: CheckMode::None,
            busy: None,
            refresh_acct: false,
            reset_rev: false,
            ok_toast: None,
            err_toast: "",
            snapshot_after: false,
            fetch_apps: false,
            restart_services: false,
            runtime_install: false,
            runtime_uninstall: true,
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
}

enum WorkerEvent {
    Snapshot(Box<DaemonSnapshot>),
    Toast(String),
    ClearBusy(BusyOp),
    Apps(Box<Value>),
    AppsError(String),
    ServiceRestarted { ok: bool, detail: String },
    RuntimeInstalled { ok: bool, detail: String },
    RuntimeUninstalled { ok: bool, detail: String },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Main,
    Regions,
    Apps,
    Settings,
}

#[derive(Clone, Debug)]
enum LaunchStep {
    SwitchLoading {
        system_version: String,
        system_is_newer: bool,
    },
    UpdateSystem {
        system_version: Option<String>,
    },
    SystemMissing,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AccelScope {
    Global,
    Apps,
}

impl AccelScope {
    fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Apps => "apps",
        }
    }

    fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "apps" => Self::Apps,
            _ => Self::Global,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
struct AppsPayload {
    #[serde(default)]
    scope: String,
    #[serde(default)]
    apps: Vec<String>,
    #[serde(default)]
    running: Vec<RunningApp>,
    #[serde(default)]
    error: String,
}

struct AppView {
    cmd_tx: mpsc::Sender<WorkerTask>,
    evt_tx: mpsc::Sender<WorkerEvent>,
    _subs: Vec<Subscription>,

    snap: DaemonSnapshot,
    profiles: Vec<ProfileSummary>,
    account: AccountSnapshot,
    connected: bool,
    runtime_present: bool,
    runtime_status: Option<RuntimeStatus>,
    runtime_loading: bool,
    runtime_prompt: Option<RuntimeStatus>,
    runtime_prompt_error: Option<String>,
    runtime_uninstall_pending: bool,
    launch_step: Option<LaunchStep>,
    launch_error: Option<String>,
    selected_area: String,

    region_search: Entity<InputState>,
    token_input: Entity<InputState>,
    dns_input: Entity<InputState>,
    region_query: String,
    app_input: Entity<InputState>,
    app_search: Entity<InputState>,
    app_query: String,
    accel_scope: AccelScope,
    selected_apps: Vec<String>,
    running_apps: Vec<RunningApp>,
    apps_loaded: bool,
    apps_error: Option<String>,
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

fn brand_label(theme: &Theme) -> Div {
    let version = format!("v{}", env!("CARGO_PKG_VERSION"));
    h_flex()
        .items_end()
        .gap(px(6.))
        .child(
            div()
                .id("header-title")
                .test_support()
                .role(Role::Label)
                .aria_value("Leinux")
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .child("Leinux"),
        )
        .child(
            div()
                .id("header-version")
                .test_support()
                .role(Role::Label)
                .aria_value(version.clone())
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(version),
        )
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
    if t.runtime_install {
        let (ok, detail) = match gui_install::install_runtime_environment() {
            Ok(()) => (true, String::new()),
            Err(error) => (false, error),
        };
        let _ = evt_tx.send(WorkerEvent::RuntimeInstalled { ok, detail });
        if ok {
            for _ in 0..20 {
                if let Some(snap) = fetch_snapshot(*known_rev, false) {
                    *known_rev = snap.profiles_rev;
                    let _ = evt_tx.send(WorkerEvent::Snapshot(Box::new(snap)));
                    break;
                }
                thread::sleep(Duration::from_millis(150));
            }
        }
        return;
    }
    if t.runtime_uninstall {
        let (ok, detail) = match gui_install::uninstall_runtime_environment() {
            Ok(()) => (true, String::new()),
            Err(error) => (false, error),
        };
        let _ = evt_tx.send(WorkerEvent::RuntimeUninstalled { ok, detail });
        return;
    }
    if t.restart_services {
        let result = Command::new("systemctl")
            .args([
                "--no-ask-password",
                "restart",
                crate::DAEMON_SERVICE,
                crate::CORE_SERVICE,
            ])
            .output();
        let (ok, detail) = match result {
            Ok(out) if out.status.success() => (true, String::new()),
            Ok(out) => (
                false,
                String::from_utf8_lossy(&out.stderr).trim().to_string(),
            ),
            Err(e) => (false, e.to_string()),
        };
        let _ = evt_tx.send(WorkerEvent::ServiceRestarted { ok, detail });
        if ok {
            for _ in 0..20 {
                if let Some(snap) = fetch_snapshot(*known_rev, false) {
                    *known_rev = snap.profiles_rev;
                    let _ = evt_tx.send(WorkerEvent::Snapshot(Box::new(snap)));
                    break;
                }
                thread::sleep(Duration::from_millis(150));
            }
        }
        return;
    }
    let resp = http_request(
        t.method,
        t.path,
        if t.method == "GET" {
            None
        } else {
            Some(&t.body)
        },
        t.timeout_ms,
    );
    if t.fetch_apps {
        match resp {
            Ok(v) => {
                let _ = evt_tx.send(WorkerEvent::Apps(Box::new(v)));
            }
            Err(error) => {
                let _ = evt_tx.send(WorkerEvent::AppsError(error));
            }
        }
        return;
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

fn is_forbidden_app_rule(rule: &str) -> bool {
    let low = rule.trim().to_ascii_lowercase();
    low.len() < 2
        || low.contains("acc-gw.router")
        || matches!(
            low.as_str(),
            "leinux" | "lgd" | "leinux-core" | "leinux.service" | "acc-gw"
        )
}

fn app_rule_matches(rule: &str, app: &RunningApp) -> bool {
    let r = rule.trim().to_ascii_lowercase();
    if r.is_empty() {
        return false;
    }
    app.name.to_ascii_lowercase().contains(&r) || app.cmdline.to_ascii_lowercase().contains(&r)
}

fn short_text(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max).collect();
    out.push('…');
    out
}

impl AppView {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        cmd_tx: mpsc::Sender<WorkerTask>,
        evt_tx: mpsc::Sender<WorkerEvent>,
        evt_rx: mpsc::Receiver<WorkerEvent>,
        initial_launch: Option<LaunchStep>,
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
        let app_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("应用名、路径或关键词，如 WowClassic.exe / capybara")
        });
        let app_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索正在运行的应用…"));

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
        let app_input_sub = cx.subscribe_in(
            &app_input,
            window,
            |this: &mut Self, _input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.apply_app_input(window, cx);
                }
            },
        );
        let app_search_sub = cx.subscribe_in(
            &app_search,
            window,
            |this: &mut Self, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.app_query = input.read(cx).value().to_string();
                    cx.notify();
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
                            WorkerEvent::Apps(v) => this.apply_apps(*v, cx),
                            WorkerEvent::AppsError(error) => this.apply_apps_error(error, cx),
                            WorkerEvent::ServiceRestarted { ok, detail } => {
                                this.clear_busy(BusyOp::RestartService);
                                if ok {
                                    window.push_notification(
                                        Notification::success("Leinux 服务已重启"),
                                        cx,
                                    );
                                    this.send(WorkerTask::get_apps());
                                } else {
                                    let detail = short_text(detail.trim(), 160);
                                    let msg = if detail.is_empty() {
                                        "重启 Leinux 服务失败".to_string()
                                    } else {
                                        format!("重启 Leinux 服务失败：{detail}")
                                    };
                                    window.push_notification(Notification::warning(msg), cx);
                                }
                                cx.notify();
                            }
                            WorkerEvent::RuntimeInstalled { ok, detail } => {
                                this.clear_busy(BusyOp::RuntimeInstall);
                                if ok {
                                    this.runtime_present = true;
                                    this.runtime_status = Some(RuntimeStatus::Current {
                                        version: gui_install::embedded_runtime_version(),
                                    });
                                    this.runtime_loading = false;
                                    this.runtime_prompt = None;
                                    this.runtime_prompt_error = None;
                                    this.runtime_uninstall_pending = false;
                                    window.push_notification(
                                        Notification::success("运行时环境安装完成"),
                                        cx,
                                    );
                                    this.send(WorkerTask::get_apps());
                                } else {
                                    if this.runtime_prompt.is_some() {
                                        this.runtime_prompt_error = Some(detail.clone());
                                    }
                                    let detail = short_text(detail.trim(), 180);
                                    let msg = if detail.is_empty() {
                                        "安装运行时环境失败".to_string()
                                    } else {
                                        format!("安装运行时环境失败：{detail}")
                                    };
                                    window.push_notification(Notification::warning(msg), cx);
                                }
                                cx.notify();
                            }
                            WorkerEvent::RuntimeUninstalled { ok, detail } => {
                                this.clear_busy(BusyOp::RuntimeUninstall);
                                if ok {
                                    this.runtime_present = false;
                                    this.runtime_status = Some(RuntimeStatus::Missing);
                                    this.runtime_loading = false;
                                    this.runtime_prompt = None;
                                    this.runtime_prompt_error = None;
                                    this.runtime_uninstall_pending = false;
                                    this.connected = false;
                                    this.snap.service_active = false;
                                    this.snap.is_accelerating = false;
                                    this.snap.service_state = "未安装".into();
                                    this.snap.version.clear();
                                    this.snap.tun_interface.clear();
                                    this.apps_loaded = false;
                                    window.push_notification(
                                        Notification::success("运行时依赖已卸载"),
                                        cx,
                                    );
                                } else {
                                    let detail = short_text(detail.trim(), 180);
                                    let msg = if detail.is_empty() {
                                        "卸载运行时依赖失败".to_string()
                                    } else {
                                        format!("卸载运行时依赖失败：{detail}")
                                    };
                                    window.push_notification(Notification::warning(msg), cx);
                                }
                                cx.notify();
                            }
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

        let mut view = Self {
            cmd_tx,
            evt_tx,
            _subs: vec![
                search_sub,
                token_sub,
                dns_sub,
                app_input_sub,
                app_search_sub,
            ],
            snap: DaemonSnapshot::default(),
            profiles: Vec::new(),
            account: AccountSnapshot::default(),
            connected: false,
            runtime_present: gui_install::runtime_environment_present(),
            runtime_status: None,
            runtime_loading: false,
            runtime_prompt: None,
            runtime_prompt_error: None,
            runtime_uninstall_pending: false,
            launch_step: initial_launch,
            launch_error: None,
            selected_area: String::new(),
            region_search,
            token_input,
            dns_input,
            region_query: String::new(),
            app_input,
            app_search,
            app_query: String::new(),
            accel_scope: AccelScope::Global,
            selected_apps: Vec::new(),
            running_apps: Vec::new(),
            apps_loaded: false,
            apps_error: None,
            focus_handle,
            page: Page::Main,
            busy: None,
            started_at: None,
            last_sample: None,
            speed_text: "—".into(),
        };
        view.send(WorkerTask::get_apps());
        view.begin_launch_flow(cx);
        view
    }

    fn send(&self, task: WorkerTask) {
        let _ = self.cmd_tx.send(task);
    }

    fn begin_launch_flow(&mut self, cx: &mut Context<Self>) {
        match self.launch_step.clone() {
            None => self.start_runtime_check(cx),
            Some(LaunchStep::SwitchLoading {
                system_is_newer, ..
            }) => {
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(600))
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        if system_is_newer {
                            if let Err(error) = gui_install::exec_system_gui() {
                                this.launch_error = Some(error);
                                cx.notify();
                            }
                        } else {
                            this.launch_step = None;
                            this.launch_error = None;
                            this.start_runtime_check(cx);
                        }
                    });
                })
                .detach();
            }
            Some(LaunchStep::UpdateSystem { .. } | LaunchStep::SystemMissing) => {}
        }
    }

    fn start_runtime_check(&mut self, cx: &mut Context<Self>) {
        self.runtime_loading = true;
        self.runtime_prompt = None;
        self.runtime_prompt_error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let status = cx
                .background_executor()
                .spawn(async { gui_install::runtime_environment_status() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.runtime_loading = false;
                this.runtime_present = !matches!(&status, RuntimeStatus::Missing);
                this.runtime_status = Some(status.clone());
                if !matches!(&status, RuntimeStatus::Current { .. }) {
                    this.runtime_prompt = Some(status);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_system_update(&mut self, cx: &mut Context<Self>) {
        if self.is_busy(BusyOp::SystemUpdate) {
            return;
        }
        self.launch_error = None;
        self.set_busy(BusyOp::SystemUpdate, "系统授权", cx);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async { gui_install::update_system_daemon() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.clear_busy(BusyOp::SystemUpdate);
                match result {
                    Ok(()) => {
                        this.launch_step = None;
                        this.launch_error = None;
                        this.start_runtime_check(cx);
                    }
                    Err(error) => {
                        this.launch_error = Some(error);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn open_system_now(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = gui_install::exec_system_gui() {
            self.launch_error = Some(error);
            cx.notify();
        }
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

    fn apply_apps(&mut self, value: Value, cx: &mut Context<Self>) {
        if let Ok(payload) = serde_json::from_value::<AppsPayload>(value) {
            if !payload.error.trim().is_empty() {
                self.apps_loaded = true;
                self.apps_error = Some(format!(
                    "后台服务不支持应用列表（{}）。请从新版 Leinux 启动以更新系统服务。",
                    short_text(payload.error.trim(), 120)
                ));
                cx.notify();
                return;
            }
            self.accel_scope = AccelScope::from_str(&payload.scope);
            self.selected_apps = payload.apps;
            self.running_apps = payload.running;
            self.apps_loaded = true;
            self.apps_error = None;
            self.refresh_running_selection();
            cx.notify();
        }
    }

    fn apply_apps_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.apps_loaded = true;
        self.apps_error = Some(format!(
            "无法读取应用列表：{}。请确认 Leinux 服务正在运行，且系统 Leinux 已更新。",
            short_text(error.trim(), 120)
        ));
        cx.notify();
    }

    fn refresh_running_selection(&mut self) {
        for app in &mut self.running_apps {
            app.selected = self
                .selected_apps
                .iter()
                .any(|rule| app_rule_matches(rule, app));
        }
    }

    fn save_app_settings(&self) {
        self.send(
            WorkerTask::post(
                "/api/account/save-token",
                json!({
                    "accel_scope": self.accel_scope.as_str(),
                    "accelerated_apps": self.selected_apps.clone(),
                }),
                5000,
            )
            .no_snap(),
        );
    }

    fn apply_app_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rule = self.app_input.read(cx).value().trim().to_string();
        self.app_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        if rule.len() < 2 {
            window.push_notification(
                Notification::warning("请输入至少 2 个字符的应用名或关键词"),
                cx,
            );
            return;
        }
        if is_forbidden_app_rule(&rule) {
            window.push_notification(
                Notification::warning("不能把 leinux / lgd 自身加入加速列表"),
                cx,
            );
            return;
        }
        if self
            .selected_apps
            .iter()
            .any(|r| r.eq_ignore_ascii_case(&rule))
        {
            window.push_notification(Notification::info("该应用已在列表中"), cx);
            return;
        }
        self.selected_apps.push(rule);
        self.refresh_running_selection();
        self.save_app_settings();
        cx.notify();
    }

    fn toggle_running_app(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(app) = self.running_apps.iter().find(|a| a.name == name).cloned() else {
            return;
        };
        if let Some(idx) = self
            .selected_apps
            .iter()
            .position(|r| r.eq_ignore_ascii_case(&app.name))
        {
            self.selected_apps.remove(idx);
        } else if let Some(idx) = self
            .selected_apps
            .iter()
            .position(|r| app_rule_matches(r, &app))
        {
            self.selected_apps.remove(idx);
        } else {
            self.selected_apps.push(app.name.clone());
        }
        self.refresh_running_selection();
        self.save_app_settings();
        cx.notify();
    }

    fn remove_app_rule(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx < self.selected_apps.len() {
            self.selected_apps.remove(idx);
            self.refresh_running_selection();
            self.save_app_settings();
            cx.notify();
        }
    }

    fn open_apps_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.app_query.clear();
        self.app_search
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.apps_loaded = false;
        self.page = Page::Apps;
        self.focus_handle.focus(window, cx);
        self.send(WorkerTask::get_apps());
        cx.notify();
    }

    fn switch_accel_scope(
        &mut self,
        scope: AccelScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.accel_scope == scope {
            return;
        }
        if scope == AccelScope::Apps && self.selected_apps.is_empty() {
            self.page = Page::Apps;
            self.apps_loaded = false;
            self.focus_handle.focus(window, cx);
            self.send(WorkerTask::get_apps());
            window.push_notification(Notification::info("请先添加要加速的应用"), cx);
            cx.notify();
            return;
        }
        self.accel_scope = scope;
        self.save_app_settings();
        if self.snap.is_accelerating && !self.snap.active_area.is_empty() {
            self.send(
                WorkerTask::post(
                    "/api/acc/start",
                    json!({
                        "area": self.snap.active_area,
                        "recover": false,
                        "scope": scope.as_str(),
                    }),
                    8000,
                )
                .check(CheckMode::OkBool, "切换加速范围失败"),
            );
        }
        cx.notify();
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
        let scope = self.accel_scope.as_str();
        self.send(
            WorkerTask::post(
                "/api/acc/start",
                json!({"area": area, "recover": true, "scope": scope}),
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
        if self.is_busy(BusyOp::RestartService) {
            return;
        }
        if !is_acc && self.accel_scope == AccelScope::Apps && self.selected_apps.is_empty() {
            self.open_apps_page(window, cx);
            window.push_notification(Notification::info("请先选择要加速的应用"), cx);
            return;
        }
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
        if self.is_busy(BusyOp::RestartService) {
            return;
        }
        self.set_busy(BusyOp::RestartService, "", cx);
        // Persist any pending whitelist/scope change before the daemon goes down.
        self.save_app_settings();
        self.send(WorkerTask::restart_services());
    }

    fn install_runtime(&mut self, cx: &mut Context<Self>) {
        if self.is_busy(BusyOp::RuntimeInstall) || self.is_busy(BusyOp::RuntimeUninstall) {
            return;
        }
        self.runtime_uninstall_pending = false;
        self.set_busy(BusyOp::RuntimeInstall, "运行时环境", cx);
        self.save_app_settings();
        self.send(WorkerTask::install_runtime());
    }

    fn uninstall_runtime(&mut self, cx: &mut Context<Self>) {
        if self.is_busy(BusyOp::RuntimeInstall)
            || self.is_busy(BusyOp::RuntimeUninstall)
            || !self.runtime_present
        {
            return;
        }
        self.runtime_uninstall_pending = false;
        self.set_busy(BusyOp::RuntimeUninstall, "卸载运行时", cx);
        self.save_app_settings();
        self.send(WorkerTask::uninstall_runtime());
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
            Page::Apps => "加速应用",
            Page::Settings => "首选项",
        };
        let startup_active =
            self.launch_step.is_some() || self.runtime_loading || self.runtime_prompt.is_some();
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
                    .child(if self.page == Page::Main {
                        brand_label(cx.theme()).into_any_element()
                    } else {
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title)
                            .into_any_element()
                    })
                    .when(
                        self.page == Page::Main
                            && self.connected
                            && !self.snap.service_active
                            && !startup_active,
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
            .when(self.page == Page::Main && !startup_active, |el| {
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
        let can_op = self.connected
            && self.snap.service_active
            && !self.profiles.is_empty()
            && !self.is_busy(BusyOp::RestartService)
            && !self.is_busy(BusyOp::RuntimeInstall)
            && !self.is_busy(BusyOp::RuntimeUninstall)
            && !self.is_busy(BusyOp::SystemUpdate);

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
            let mode = match self.snap.accel_scope.as_str() {
                "apps" => "仅所选应用",
                "process" => "进程专享",
                "global" => "全局",
                _ => "",
            };
            let sub = if mode.is_empty() {
                format!("{name} · {hms}")
            } else {
                format!("{name} · {mode} · {hms}")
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
            let (title, sub) = if !self.runtime_present {
                ("运行时未安装", "请在首选项 → 运行时环境中安装依赖")
            } else if matches!(self.runtime_status, Some(RuntimeStatus::Outdated { .. })) {
                ("运行时需更新", "可在首选项 → 运行时环境中更新依赖")
            } else if !self.connected {
                ("正在连接服务…", "非官方的雷神加速器 Linux 客户端")
            } else if self.snap.service_active {
                ("未加速", "非官方的雷神加速器 Linux 客户端")
            } else {
                ("服务未运行", "非官方的雷神加速器 Linux 客户端")
            };
            (
                title.to_string(),
                sub.to_string(),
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
            let scoped_label = if self.snap.accel_scope == "apps" {
                "仅所选应用"
            } else {
                "进程专享"
            };
            format!(
                "{scoped_label} · {} · {}",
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
                    .child(self.render_scope_card(cx))
                    .child(self.render_connection_card(cx))
                    .child(self.render_account_card(cx)),
            )
    }

    fn render_scope_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let app_mode = self.accel_scope == AccelScope::Apps;
        let count = self.selected_apps.len();
        let subtitle = if app_mode {
            "开启：列表内的进程树走加速，其它应用直连"
        } else {
            "关闭：全局加速，所有符合条件的流量走加速"
        };
        section_card(cx)
            .child(card_title("加速范围", cx))
            .child(action_row(
                "仅加速所选应用",
                subtitle,
                Switch::new("app-scope-switch")
                    .checked(app_mode)
                    .accessibility_label("仅加速所选应用")
                    .on_change(cx.listener(|this, checked, window, cx| {
                        let scope = if *checked {
                            AccelScope::Apps
                        } else {
                            AccelScope::Global
                        };
                        this.switch_accel_scope(scope, window, cx);
                    })),
                cx,
            ))
            .child(
                h_flex()
                    .id("open-apps")
                    .test_support()
                    .role(Role::Button)
                    .aria_label(format!("应用列表，已选 {count} 个应用"))
                    .w_full()
                    .gap(px(12.))
                    .p(px(2.))
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|style| style.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|this, _, window, cx| this.open_apps_page(window, cx)))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(1.))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("应用列表"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("已选 {count} 个 · 点击管理")),
                            ),
                    )
                    .child(
                        Icon::new(IconName::ChevronRight)
                            .size(px(16.))
                            .text_color(cx.theme().muted_foreground),
                    ),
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

    fn render_apps(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.app_query.trim().to_ascii_lowercase();
        let filtered: Vec<&RunningApp> = self
            .running_apps
            .iter()
            .filter(|a| {
                query.is_empty()
                    || a.name.to_ascii_lowercase().contains(&query)
                    || a.cmdline.to_ascii_lowercase().contains(&query)
            })
            .collect();

        let mut selected_card = section_card(cx).child(card_title("已选应用", cx));
        if self.selected_apps.is_empty() {
            selected_card = selected_card.child(
                div()
                    .py(px(8.))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("还没有选择应用。可以勾选下方运行中的应用，或手动添加进程名/关键词。"),
            );
        } else {
            for (idx, rule) in self.selected_apps.iter().enumerate() {
                selected_card =
                    selected_card.child(
                        h_flex()
                            .id(format!("selected-app-{idx}"))
                            .test_support()
                            .role(Role::Label)
                            .aria_value(rule.clone())
                            .w_full()
                            .justify_between()
                            .gap_3()
                            .py(px(6.))
                            .child(
                                v_flex().flex_1().min_w_0().gap(px(1.)).child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(rule.clone()),
                                ),
                            )
                            .child(
                                Button::new(format!("remove-app-{idx}"))
                                    .ghost()
                                    .icon(IconName::Close)
                                    .tooltip("移除")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.remove_app_rule(idx, cx)
                                    })),
                            ),
                    );
            }
        }

        let mut running_card = section_card(cx)
            .child(card_title("正在运行的应用", cx))
            .child(
                h_flex()
                    .gap_2()
                    .pb(px(6.))
                    .child(
                        div().flex_1().child(
                            Input::new(&self.app_search)
                                .cleanable(true)
                                .aria_label("搜索运行中的应用"),
                        ),
                    )
                    .child(
                        Button::new("refresh-apps")
                            .ghost()
                            .icon(IconName::RefreshCw)
                            .tooltip("刷新")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.apps_loaded = false;
                                this.send(WorkerTask::get_apps());
                                cx.notify();
                            })),
                    ),
            );
        if !self.apps_loaded {
            running_card = running_card.child(
                div()
                    .py(px(16.))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("正在读取运行中的应用…"),
            );
        } else if self.apps_error.is_some() {
            running_card = running_card.child(
                div()
                    .py(px(16.))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("应用列表暂不可用"),
            );
        } else if filtered.is_empty() {
            running_card = running_card.child(
                div()
                    .py(px(16.))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("没有匹配的运行中应用"),
            );
        } else {
            for app in filtered {
                let selected = app.selected;
                let name = app.name.clone();
                let short_cmd = short_text(&app.cmdline, 90);
                running_card = running_card.child(
                    h_flex()
                        .id(format!("running-app-{}", app.name))
                        .test_support()
                        .role(Role::Button)
                        .aria_label(format!(
                            "{}，{}",
                            app.name,
                            if selected { "已选" } else { "未选" }
                        ))
                        .w_full()
                        .justify_between()
                        .gap(px(10.))
                        .px(px(8.))
                        .py(px(8.))
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|style| style.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_running_app(name.clone(), cx)
                        }))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(1.))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(app.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .text_ellipsis()
                                        .overflow_hidden()
                                        .child(short_cmd),
                                ),
                        )
                        .child(
                            Icon::new(if selected {
                                IconName::Check
                            } else {
                                IconName::Plus
                            })
                            .size(px(16.))
                            .text_color(if selected {
                                cx.theme().primary
                            } else {
                                cx.theme().muted_foreground
                            }),
                        ),
                );
            }
        }

        div()
            .id("apps-scroll")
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
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("列表中的进程及其子进程走加速，其它应用直连。支持进程名、可执行文件或命令行关键词；Steam/Proton 游戏建议添加 WowClassic.exe、capy-launcher.exe 或关键词 capybara。"),
                    )
                    .when_some(self.apps_error.as_ref(), |el, error| {
                        el.child(
                            section_card(cx)
                                .id("apps-error")
                                .test_support()
                                .role(Role::Label)
                                .aria_value(error.clone())
                                .border_color(cx.theme().danger)
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().danger)
                                        .child(error.clone()),
                                ),
                        )
                    })
                    .child(
                        section_card(cx)
                            .child(card_title("手动添加", cx))
                            .child(
                                h_flex()
                                    .gap(px(8.))
                                    .child(
                                        div().flex_1().child(
                                            Input::new(&self.app_input)
                                                .cleanable(true)
                                                .aria_label("添加应用"),
                                        ),
                                    )
                                    .child(
                                        Button::new("apply-app-input")
                                            .label("添加")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.apply_app_input(window, cx)
                                            })),
                                    ),
                            ),
                    )
                    .child(selected_card)
                    .child(running_card),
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
        let runtime_busy = self.is_busy(BusyOp::RuntimeInstall);
        let runtime_uninstall_busy = self.is_busy(BusyOp::RuntimeUninstall);
        let runtime_present = self.runtime_present;
        let runtime_subtitle = match &self.runtime_status {
            Some(RuntimeStatus::Outdated {
                installed,
                available,
            }) => format!(
                "当前运行时版本 {installed} 可更新到 {available}；点击“系统授权安装”下载更新并修复服务"
            ),
            _ if runtime_present => "已检测到 /opt/leigod 与系统服务；可重新安装或修复雷神核心、systemd 服务、Polkit 规则和系统库（会短暂断开当前加速）".to_string(),
            _ => "安装 /opt/leigod 核心组件、systemd 服务、Polkit 规则和所需系统库（需要网络与管理员授权）".to_string(),
        };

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
                "重启 Leinux 服务",
                "重启守护 daemon 与核心服务，无需重启系统（会断开当前加速）",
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

        let runtime_section =
            section_card(cx)
                .child(card_title("运行时环境", cx))
                .when(self.runtime_uninstall_pending, |el| {
                    el.child(
                        h_flex()
                            .w_full()
                            .items_start()
                            .gap_3()
                            .p_3()
                            .rounded_lg()
                            .bg(cx.theme().danger.opacity(0.10))
                            .border_1()
                            .border_color(cx.theme().danger.opacity(0.35))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(cx.theme().danger)
                                    .child("确定卸载运行时依赖？将停止并移除 systemd 服务、/opt/leigod、Polkit 规则和 /etc/default/leinux。应用可执行文件、桌面入口和 /var/lib/leigod 用户配置会保留。"),
                            )
                            .child(
                                h_flex()
                                    .flex_none()
                                    .gap_2()
                                    .child(
                                        Button::new("cancel-runtime-uninstall")
                                            .label("取消")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.runtime_uninstall_pending = false;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("confirm-runtime-uninstall")
                                            .label("确认卸载")
                                            .danger()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.uninstall_runtime(cx)
                                            })),
                                    ),
                            ),
                    )
                })
                .child(action_row(
                    "安装 / 修复运行时依赖",
                    runtime_subtitle,
                    Button::new("install-runtime-env")
                        .label(if runtime_busy {
                            "安装中…"
                        } else {
                            "系统授权安装"
                        })
                        .loading(runtime_busy)
                        .disabled(runtime_busy || runtime_uninstall_busy)
                        .on_click(cx.listener(|this, _, _, cx| this.install_runtime(cx))),
                    cx,
                ))
                .child(action_row(
                    "卸载运行时依赖",
                    "停止并移除 /opt/leigod、systemd 服务、Polkit 规则和 /etc/default/leinux；保留应用可执行文件与 /var/lib/leigod 用户配置",
                    Button::new("uninstall-runtime-env")
                        .label(if runtime_uninstall_busy {
                            "卸载中…"
                        } else if !runtime_present {
                            "未安装"
                        } else {
                            "卸载"
                        })
                        .danger()
                        .loading(runtime_uninstall_busy)
                        .disabled(runtime_busy || runtime_uninstall_busy || !runtime_present)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.runtime_uninstall_pending = true;
                            cx.notify();
                        })),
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
                    .child(runtime_section)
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

    fn render_launch_step(&self, step: &LaunchStep, cx: &mut Context<Self>) -> AnyElement {
        let error = self.launch_error.as_deref();
        match step {
            LaunchStep::SwitchLoading {
                system_version,
                system_is_newer,
            } => {
                let status = if error.is_some() {
                    "无法打开系统 Leinux"
                } else if *system_is_newer {
                    "正在打开较新的系统版本…"
                } else {
                    "正在打开系统 Leinux…"
                };
                let subtitle = if *system_is_newer {
                    format!(
                        "系统已安装较新的 Leinux {system_version}，正在切换到系统版本（当前 {}）",
                        env!("CARGO_PKG_VERSION")
                    )
                } else {
                    format!(
                        "系统已安装 Leinux {system_version}，正在切换到系统版本（当前 {}）",
                        env!("CARGO_PKG_VERSION")
                    )
                };
                h_flex()
                    .id("launch-switch-loading")
                    .test_support()
                    .role(Role::Label)
                    .aria_label(status.to_string())
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .items_center()
                    .justify_center()
                    .p(px(24.))
                    .child(
                        v_flex()
                            .items_center()
                            .gap(px(12.))
                            .when(error.is_none(), |el| {
                                el.child(
                                    h_flex()
                                        .size(px(44.))
                                        .items_center()
                                        .justify_center()
                                        .rounded_lg()
                                        .bg(cx.theme().primary.opacity(0.12))
                                        .child(
                                            Spinner::new()
                                                .with_size(px(26.))
                                                .color(cx.theme().primary),
                                        ),
                                )
                            })
                            .when(error.is_some(), |el| {
                                el.child(
                                    Icon::new(IconName::CircleAlert)
                                        .size(px(30.))
                                        .text_color(cx.theme().danger),
                                )
                            })
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(status),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(subtitle),
                            )
                            .when_some(error, |el, error| {
                                el.child(
                                    v_flex()
                                        .w_full()
                                        .max_w(px(420.))
                                        .gap(px(10.))
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .items_start()
                                                .gap(px(8.))
                                                .p_3()
                                                .rounded_lg()
                                                .bg(cx.theme().danger.opacity(0.12))
                                                .border_1()
                                                .border_color(cx.theme().danger.opacity(0.45))
                                                .child(
                                                    Icon::new(IconName::CircleAlert)
                                                        .flex_none()
                                                        .size(px(18.))
                                                        .text_color(cx.theme().danger),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .text_xs()
                                                        .text_color(cx.theme().danger)
                                                        .child(short_text(error, 280)),
                                                ),
                                        )
                                        .child(
                                            h_flex()
                                                .justify_center()
                                                .gap_2()
                                                .child(
                                                    Button::new("launch-system-version")
                                                        .label("重试打开系统版本")
                                                        .primary()
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.open_system_now(cx)
                                                        })),
                                                )
                                                .child(
                                                    Button::new("close-launch-view")
                                                        .label("退出")
                                                        .on_click(cx.listener(|_, _, _, cx| {
                                                            cx.quit()
                                                        })),
                                                ),
                                        ),
                                )
                            }),
                    )
                    .into_any_element()
            }
            LaunchStep::UpdateSystem { system_version } => {
                let busy = self.is_busy(BusyOp::SystemUpdate);
                let title = "更新系统 Leinux";
                let description = match system_version {
                    Some(system_version) => format!(
                        "系统已安装 Leinux {system_version}，当前程序为 {}。点击“系统授权更新并启动”后将通过系统授权更新 /usr/bin/leinux 并重启服务；也可以跳过更新，直接启动当前系统版本。",
                        env!("CARGO_PKG_VERSION")
                    ),
                    None => format!(
                        "无法读取系统 Leinux 版本。点击“系统授权更新并启动”后将重新安装 /usr/bin/leinux；也可以跳过更新，直接启动当前系统版本。当前程序版本为 {}。",
                        env!("CARGO_PKG_VERSION")
                    ),
                };
                let action_label = if busy {
                    "等待系统授权…"
                } else if error.is_some() {
                    "重试系统授权更新"
                } else {
                    "系统授权更新并启动"
                };
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .items_center()
                    .justify_center()
                    .p(px(24.))
                    .child(
                        v_flex()
                            .id("system-update-prompt")
                            .test_support()
                            .role(Role::Dialog)
                            .aria_label(title)
                            .w_full()
                            .max_w(px(520.))
                            .p_5()
                            .gap(px(12.))
                            .rounded_lg()
                            .bg(cx.theme().tokens.group_box.background)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                h_flex()
                                    .items_start()
                                    .gap(px(10.))
                                    .child(
                                        h_flex()
                                            .flex_none()
                                            .size(px(38.))
                                            .items_center()
                                            .justify_center()
                                            .rounded_lg()
                                            .bg(cx.theme().primary.opacity(0.14))
                                            .child(
                                                Icon::new(IconName::HardDrive)
                                                    .size(px(20.))
                                                    .text_color(cx.theme().primary),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .text_lg()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(title),
                                            )
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(description),
                                            ),
                                    ),
                            )
                            .when(busy, |el| {
                                el.child(
                                    h_flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .child(
                                            Spinner::new()
                                                .with_size(px(18.))
                                                .color(cx.theme().primary),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(
                                                    "请在系统授权窗口中完成验证；取消授权后可重试或跳过更新。",
                                                ),
                                        ),
                                )
                            })
                            .when_some(error, |el, error| {
                                el.child(
                                    h_flex()
                                        .w_full()
                                        .items_start()
                                        .gap(px(8.))
                                        .p_3()
                                        .rounded_lg()
                                        .bg(cx.theme().danger.opacity(0.12))
                                        .border_1()
                                        .border_color(cx.theme().danger.opacity(0.45))
                                        .child(
                                            Icon::new(IconName::CircleAlert)
                                                .flex_none()
                                                .size(px(18.))
                                                .text_color(cx.theme().danger),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_xs()
                                                .text_color(cx.theme().danger)
                                                .child(short_text(error, 300)),
                                        ),
                                )
                            })
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_end()
                                    .gap_2()
                                    .when(!busy, |el| {
                                        el.child(
                                            Button::new("skip-system-update")
                                                .label("跳过更新")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.open_system_now(cx)
                                                })),
                                        )
                                    })
                                    .child(
                                        Button::new("start-system-update")
                                            .label(action_label)
                                            .primary()
                                            .loading(busy)
                                            .disabled(busy)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.start_system_update(cx)
                                            })),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
            LaunchStep::SystemMissing => h_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .items_center()
                .justify_center()
                .p(px(24.))
                .child(
                    v_flex()
                        .id("system-missing-prompt")
                        .test_support()
                        .role(Role::Dialog)
                        .aria_label("未找到系统 Leinux")
                        .w_full()
                        .max_w(px(520.))
                        .p_5()
                        .gap(px(12.))
                        .rounded_lg()
                        .bg(cx.theme().tokens.group_box.background)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(
                            h_flex()
                                .items_start()
                                .gap(px(10.))
                                .child(
                                    Icon::new(IconName::CircleAlert)
                                        .flex_none()
                                        .size(px(28.))
                                        .text_color(cx.theme().danger),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .text_lg()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child("未找到系统 Leinux"),
                                        )
                                        .child(
                                            div()
                                                .text_sm()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(
                                                    "未检测到 /usr/bin/leinux。请先运行项目中的 install.sh 完成系统安装，再重新打开 Leinux。",
                                                ),
                                        ),
                                ),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .justify_end()
                                .child(
                                    Button::new("close-launch-view")
                                        .label("退出")
                                        .on_click(cx.listener(|_, _, _, cx| cx.quit())),
                                ),
                        ),
                )
                .into_any_element(),
        }
    }

    fn render_runtime_checking(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .id("runtime-checking-overlay")
            .test_support()
            .role(Role::Label)
            .aria_label("正在检查运行时环境")
            .flex_1()
            .min_h_0()
            .w_full()
            .items_center()
            .justify_center()
            .child(
                v_flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        h_flex()
                            .size(px(44.))
                            .items_center()
                            .justify_center()
                            .rounded_lg()
                            .bg(cx.theme().primary.opacity(0.12))
                            .child(Spinner::new().with_size(px(26.)).color(cx.theme().primary)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child("正在检查运行时环境…"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("正在确认 /opt/leigod 与系统服务状态"),
                    ),
            )
    }

    fn render_runtime_prompt(
        &self,
        status: &RuntimeStatus,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let busy = self.is_busy(BusyOp::RuntimeInstall);
        let (title, description, action_label) = match status {
            RuntimeStatus::Missing => (
                "运行时环境未安装",
                "未检测到完整的 /opt/leigod 运行时环境。是否现在下载并安装？安装需要网络和管理员授权。".to_string(),
                "下载并安装",
            ),
            RuntimeStatus::Outdated {
                installed,
                available,
            } => (
                "发现新版运行时环境",
                format!(
                    "当前运行时版本为 {installed}，Leinux {} 内置的运行时版本为 {available}。是否现在下载并更新？更新需要网络和管理员授权。",
                    env!("CARGO_PKG_VERSION")
                ),
                "下载并更新",
            ),
            RuntimeStatus::Current { .. } => unreachable!(),
        };
        let error = self.runtime_prompt_error.as_deref();
        let button_label = if busy {
            "正在下载安装…"
        } else {
            action_label
        };

        h_flex()
            .id("runtime-startup-prompt")
            .test_support()
            .role(Role::Dialog)
            .aria_label(title.to_string())
            .flex_1()
            .min_h_0()
            .w_full()
            .items_center()
            .justify_center()
            .p(px(24.))
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(520.))
                    .p_5()
                    .gap(px(12.))
                    .rounded_lg()
                    .bg(cx.theme().tokens.group_box.background)
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_flex()
                            .items_start()
                            .gap(px(10.))
                            .child(
                                h_flex()
                                    .flex_none()
                                    .size(px(38.))
                                    .items_center()
                                    .justify_center()
                                    .rounded_lg()
                                    .bg(cx.theme().primary.opacity(0.14))
                                    .child(
                                        Icon::new(IconName::HardDrive)
                                            .size(px(20.))
                                            .text_color(cx.theme().primary),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .text_lg()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(description),
                                    ),
                            ),
                    )
                    .when(busy, |el| {
                        el.child(
                            h_flex()
                                .items_center()
                                .gap(px(8.))
                                .child(Spinner::new().with_size(px(18.)).color(cx.theme().primary))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child("正在等待系统授权并下载安装运行时环境…"),
                                ),
                        )
                    })
                    .when_some(error, |el, error| {
                        el.child(
                            h_flex()
                                .w_full()
                                .items_start()
                                .gap(px(8.))
                                .p_3()
                                .rounded_lg()
                                .bg(cx.theme().danger.opacity(0.12))
                                .border_1()
                                .border_color(cx.theme().danger.opacity(0.45))
                                .child(
                                    Icon::new(IconName::CircleAlert)
                                        .flex_none()
                                        .size(px(18.))
                                        .text_color(cx.theme().danger),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .text_color(cx.theme().danger)
                                        .child(short_text(error, 300)),
                                ),
                        )
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("skip-runtime-startup")
                                    .label("跳过更新")
                                    .disabled(busy)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.runtime_prompt = None;
                                        this.runtime_prompt_error = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("install-runtime-startup")
                                    .label(button_label)
                                    .primary()
                                    .loading(busy)
                                    .disabled(busy)
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.install_runtime(cx)),
                                    ),
                            ),
                    ),
            )
    }
}

impl Render for AppView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = cx.theme().background;
        let fg = cx.theme().foreground;
        let content = if let Some(step) = self.launch_step.clone() {
            self.render_launch_step(&step, cx).into_any_element()
        } else if self.runtime_loading {
            self.render_runtime_checking(cx).into_any_element()
        } else if let Some(status) = self.runtime_prompt.clone() {
            self.render_runtime_prompt(&status, cx).into_any_element()
        } else {
            match self.page {
                Page::Main => self.render_main(cx).into_any_element(),
                Page::Regions => self.render_regions(cx).into_any_element(),
                Page::Apps => self.render_apps(cx).into_any_element(),
                Page::Settings => self.render_settings(cx).into_any_element(),
            }
        };
        v_flex()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                if this.launch_step.is_none()
                    && !this.runtime_loading
                    && this.runtime_prompt.is_none()
                {
                    this.page = Page::Settings;
                    cx.notify();
                }
            }))
            .on_action(|_: &CloseWindow, window, _| {
                window.remove_window();
            })
            .on_action(|_: &Quit, _, cx| {
                cx.quit();
            })
            .child(self.render_header(cx))
            .child(content)
    }
}

fn configure_gpui(cx: &mut App, with_settings_shortcut: bool) {
    gpui_kit::init(cx);
    gpui_kit::component::set_locale("zh-CN");
    if with_settings_shortcut {
        cx.bind_keys([
            KeyBinding::new("ctrl-,", OpenSettings, None),
            KeyBinding::new("ctrl-w", CloseWindow, None),
            KeyBinding::new("ctrl-q", Quit, None),
        ]);
    } else {
        cx.bind_keys([
            KeyBinding::new("ctrl-w", CloseWindow, None),
            KeyBinding::new("ctrl-q", Quit, None),
        ]);
    }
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
}

pub fn run_gui() {
    if env::var_os("WAYLAND_DISPLAY").is_none() {
        eprintln!(
            "错误: 当前 gpui-ui 分支仅启用 Wayland 后端，请在 Wayland 会话中运行（未检测到 WAYLAND_DISPLAY）。"
        );
        return;
    }
    let current_version = env!("CARGO_PKG_VERSION");
    let current_exe = match env::current_exe() {
        Ok(path) => path,
        Err(error) => {
            eprintln!("错误: 无法确定当前程序位置：{error}");
            return;
        }
    };

    let initial_launch = match gui_install::plan_launch(&current_exe, current_version) {
        LaunchPlan::RunSystem => None,
        LaunchPlan::SystemMissing => Some(LaunchStep::SystemMissing),
        LaunchPlan::UseSystem {
            system_version,
            system_is_newer,
        } => Some(LaunchStep::SwitchLoading {
            system_version,
            system_is_newer,
        }),
        LaunchPlan::UpdateSystem { system_version } => {
            Some(LaunchStep::UpdateSystem { system_version })
        }
    };
    open_main_gui(initial_launch);
}

fn open_main_gui(initial_launch: Option<LaunchStep>) {
    if gui_install::runtime_environment_present() {
        thread::spawn(crate::ensure_services);
    }
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let (evt_tx, evt_rx) = mpsc::channel();
    spawn_worker(cmd_rx, evt_tx.clone());

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            configure_gpui(cx, true);

            let bounds = Bounds::centered(None, size(px(460.), px(720.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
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
                cx.new(|cx| AppView::new(window, cx, cmd_tx, evt_tx, evt_rx, initial_launch))
            })
            .detach_and_log_err(cx);
        });
}
