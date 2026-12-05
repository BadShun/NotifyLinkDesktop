use crate::{
    autostart, ble,
    receiver::{Identity, Receiver},
    state::{self, Pairing, Snapshot, State},
    tray::{self, Action, Health, Tray},
};
use iced::{
    Color, Element, Fill, Font, Length, Pixels, Size, Subscription, Task, Theme,
    alignment::{Horizontal, Vertical},
    border, clipboard, font, padding, time,
    widget::{
        Space, button, column, container, qr_code, row, rule, scrollable, svg, text, text_input,
        toggler,
    },
    window,
};
use std::{
    net::Ipv4Addr,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::AtomicBool,
    },
    thread,
    time::{Duration, Instant},
};

// 设计令牌：现代浅色主题，靛蓝主色（参考 Linear / Vercel 风格）
const BG: Color = rgb(247, 248, 250);
const SURFACE: Color = rgb(255, 255, 255);
const BORDER: Color = rgb(229, 231, 235);
const BORDER_STRONG: Color = rgb(209, 213, 219);
const TEXT: Color = rgb(17, 24, 39);
const SECONDARY: Color = rgb(75, 85, 99);
const MUTED: Color = rgb(107, 114, 128);
const FAINT: Color = rgb(156, 163, 175);
const HOVER: Color = rgb(243, 244, 246);
const PRESSED: Color = rgb(229, 231, 235);
const ACCENT: Color = rgb(79, 70, 229);
const ACCENT_HOVER: Color = rgb(67, 56, 202);
const ACCENT_PRESSED: Color = rgb(55, 48, 163);
const ACCENT_SOFT: Color = rgb(238, 242, 255);
const ACCENT_BORDER: Color = rgb(199, 210, 254);
const GREEN: Color = rgb(5, 150, 105);
const GREEN_SOFT: Color = rgb(236, 253, 245);
const GREEN_BORDER: Color = rgb(167, 243, 208);
const AMBER: Color = rgb(217, 119, 6);
const AMBER_SOFT: Color = rgb(255, 251, 235);
const RED: Color = rgb(220, 38, 38);
const RED_HOVER: Color = rgb(185, 28, 28);
const RED_SOFT: Color = rgb(254, 242, 242);
const RED_BORDER: Color = rgb(254, 202, 202);

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: 1.0,
    }
}

// Lucide 线性图标（assets/icons/*.svg，随程序内嵌）
mod glyph {
    pub const BELL: &[u8] = include_bytes!("../assets/icons/bell-ring.svg");
    pub const DASHBOARD: &[u8] = include_bytes!("../assets/icons/layout-dashboard.svg");
    pub const SMARTPHONE: &[u8] = include_bytes!("../assets/icons/smartphone.svg");
    pub const FILTER: &[u8] = include_bytes!("../assets/icons/list-filter.svg");
    pub const SHIELD: &[u8] = include_bytes!("../assets/icons/shield-check.svg");
    pub const SETTINGS: &[u8] = include_bytes!("../assets/icons/settings.svg");
    pub const QR: &[u8] = include_bytes!("../assets/icons/qr-code.svg");
    pub const PLUS: &[u8] = include_bytes!("../assets/icons/plus.svg");
    pub const COPY: &[u8] = include_bytes!("../assets/icons/copy.svg");
    pub const REFRESH: &[u8] = include_bytes!("../assets/icons/refresh-cw.svg");
    pub const EYE: &[u8] = include_bytes!("../assets/icons/eye.svg");
    pub const EYE_OFF: &[u8] = include_bytes!("../assets/icons/eye-off.svg");
    pub const TRASH: &[u8] = include_bytes!("../assets/icons/trash-2.svg");
    pub const ROTATE: &[u8] = include_bytes!("../assets/icons/rotate-cw.svg");
    pub const ACTIVITY: &[u8] = include_bytes!("../assets/icons/activity.svg");
    pub const INBOX: &[u8] = include_bytes!("../assets/icons/inbox.svg");
    pub const SEND: &[u8] = include_bytes!("../assets/icons/send.svg");
    pub const ALERT: &[u8] = include_bytes!("../assets/icons/circle-alert.svg");
    pub const CHECK_CIRCLE: &[u8] = include_bytes!("../assets/icons/circle-check.svg");
    pub const CHECK: &[u8] = include_bytes!("../assets/icons/check.svg");
    pub const CLOCK: &[u8] = include_bytes!("../assets/icons/clock.svg");
    pub const WIFI: &[u8] = include_bytes!("../assets/icons/wifi.svg");
    pub const MONITOR: &[u8] = include_bytes!("../assets/icons/monitor.svg");
    pub const MINIMIZE: &[u8] = include_bytes!("../assets/icons/minimize-2.svg");
    pub const POWER: &[u8] = include_bytes!("../assets/icons/power.svg");
    pub const INFO: &[u8] = include_bytes!("../assets/icons/info.svg");
    pub const TIMER: &[u8] = include_bytes!("../assets/icons/timer.svg");
    pub const LOCK: &[u8] = include_bytes!("../assets/icons/lock.svg");
    pub const APP: &[u8] = include_bytes!("../assets/icons/app-window.svg");
    pub const SERVER: &[u8] = include_bytes!("../assets/icons/server.svg");
    pub const CROSS_CIRCLE: &[u8] = include_bytes!("../assets/icons/circle-x.svg");
}

static BASE_FONT: OnceLock<Font> = OnceLock::new();

fn base_font() -> Font {
    *BASE_FONT.get_or_init(chinese_font)
}

fn medium() -> Font {
    Font {
        weight: font::Weight::Medium,
        ..base_font()
    }
}

fn semibold() -> Font {
    Font {
        weight: font::Weight::Semibold,
        ..base_font()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Overview,
    Devices,
    Rules,
    Privacy,
    Settings,
    Pair,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::Overview => "运行概览",
            Self::Devices => "设备管理",
            Self::Rules => "转发规则",
            Self::Privacy => "隐私设置",
            Self::Settings => "通用设置",
            Self::Pair => "配对手机",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Self::Overview => "查看手机连接与系统通知转发",
            Self::Devices => "管理已配对的手机和连接",
            Self::Rules => "选择哪些应用可以推送到这台电脑",
            Self::Privacy => "控制桌面通知显示的内容",
            Self::Settings => "配置接收服务和登录启动",
            Self::Pair => "通过局域网或蓝牙连接手机",
        }
    }

    fn icon(self) -> &'static [u8] {
        match self {
            Self::Overview => glyph::DASHBOARD,
            Self::Devices | Self::Pair => glyph::SMARTPHONE,
            Self::Rules => glyph::FILTER,
            Self::Privacy => glyph::SHIELD,
            Self::Settings => glyph::SETTINGS,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    Tick,
    Opened,
    Close(window::Id),
    Shutdown,
    Minimize,
    Navigate(Page),
    RotatePairing,
    RefreshAddresses,
    ChooseAddress(Ipv4Addr),
    CopyCode,
    RevealCode,
    CopyAddress,
    TogglePause,
    OnlyAllowed(bool),
    HidePreview(bool),
    Sound(bool),
    AutoStart(bool),
    RuleInput(String),
    RuleSet(String, bool),
    AddRule,
    NameInput(String),
    PortInput(String),
    SaveService,
    RestartService,
    Reconnect(String),
    StartBlePair,
    ConfirmRemove(String),
    CancelRemove,
    Remove(String),
}

struct PairDisplay {
    code: String,
    deadline: Instant,
    qr: Option<qr_code::Data>,
    ble_qr: Option<qr_code::Data>,
    address: Ipv4Addr,
    port: u16,
}

type BleOutcome = std::result::Result<(ble::BleLink, Arc<AtomicBool>), String>;

pub struct Desktop {
    state: Arc<State>,
    identity: Arc<Identity>,
    server: Option<Arc<Receiver>>,
    ble_result: Arc<Mutex<Option<BleOutcome>>>,
    ble_busy: bool,
    snapshot: Snapshot,
    bind: Ipv4Addr,
    active_port: u16,
    window: Option<window::Id>,
    tray: Option<Tray>,
    tray_checked: bool,
    page: Page,
    first_pairing: bool,
    addresses: Vec<Ipv4Addr>,
    chosen_address: Option<Ipv4Addr>,
    pair: Option<PairDisplay>,
    reveal_code: bool,
    confirmation: Option<String>,
    feedback: Option<(String, bool)>,
    name_input: String,
    port_input: String,
    rule_input: String,
    start_with_system: bool,
}

pub fn run(
    state: Arc<State>,
    identity: Arc<Identity>,
    bind: Ipv4Addr,
    port: u16,
    background: bool,
) -> iced::Result {
    let font = chinese_font();
    let _ = BASE_FONT.set(font);
    iced::daemon(
        move || Desktop::new(state.clone(), identity.clone(), bind, port, background),
        Desktop::update,
        Desktop::view,
    )
    .settings(iced::Settings {
        id: Some("io.notifylink.Desktop".into()),
        ..iced::Settings::default()
    })
    .title("NotifyLink Desktop")
    .theme(|_: &Desktop, _: window::Id| Theme::Light)
    .default_font(font)
    .subscription(|_: &Desktop| {
        Subscription::batch([
            time::every(Duration::from_millis(450)).map(|_| Message::Tick),
            window::close_requests().map(Message::Close),
        ])
    })
    .run()
}

impl Desktop {
    fn new(
        state: Arc<State>,
        identity: Arc<Identity>,
        bind: Ipv4Addr,
        port: u16,
        background: bool,
    ) -> (Self, Task<Message>) {
        let server = Receiver::start(state.clone(), &identity, bind, port).ok().map(Arc::new);
        let snapshot = state.snapshot();
        let first_pairing = snapshot.devices.is_empty();
        let mut app = Self {
            name_input: snapshot.settings.name.clone(),
            port_input: snapshot.port.unwrap_or(port).to_string(),
            state,
            identity,
            server,
            ble_result: Arc::new(Mutex::new(None)),
            ble_busy: false,
            snapshot,
            bind,
            active_port: port,
            window: None,
            tray: None,
            tray_checked: false,
            page: if first_pairing {
                Page::Pair
            } else {
                Page::Overview
            },
            first_pairing,
            addresses: vec![],
            chosen_address: None,
            pair: None,
            reveal_code: false,
            confirmation: None,
            feedback: None,
            rule_input: String::new(),
            start_with_system: autostart::enabled(),
        };
        app.refresh_addresses();
        if app.first_pairing && app.snapshot.port.is_some() {
            app.generate_pairing();
        }
        let task = if background && !first_pairing {
            Task::none()
        } else {
            app.show_window()
        };
        (app, task)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Tick => {
                if let Some(outcome) = self.ble_result.lock().ok().and_then(|mut slot| slot.take()) {
                    self.ble_busy = false;
                    match outcome {
                        Ok((link, flag)) => {
                            match self.server.as_ref().map(|server| server.attach_ble(link, flag)) {
                                Some(Ok(())) => {
                                    self.feedback = Some(("蓝牙已连接，正在校验配对…".into(), false))
                                }
                                Some(Err(error)) => {
                                    self.feedback = Some((format!("{error:#}"), true))
                                }
                                None => self.feedback =
                                    Some(("接收服务未启动，无法接受蓝牙连接".into(), true)),
                            }
                        }
                        Err(message) => self.feedback = Some((message, true)),
                    }
                }
                self.snapshot = self.state.snapshot();
                if self.first_pairing && !self.snapshot.devices.is_empty() {
                    self.first_pairing = false;
                    if self.page == Page::Pair {
                        self.page = Page::Overview;
                        self.pair = None;
                    }
                }
                if self
                    .pair
                    .as_ref()
                    .is_some_and(|pair| pair.deadline > Instant::now())
                    && self.state.pairing().is_none()
                {
                    self.pair = None;
                    self.reveal_code = false;
                    if self.page == Page::Pair {
                        self.page = Page::Devices;
                    }
                }
                if !self.tray_checked {
                    self.tray_checked = true;
                    if tray::host_available() {
                        self.tray = Tray::new().ok();
                    }
                    if self.tray.is_none() && self.window.is_none() {
                        return self.show_window();
                    }
                }
                let actions = if let Some(tray) = self.tray.as_mut() {
                    tray.update(&self.snapshot);
                    tray.events()
                } else {
                    vec![]
                };
                return Task::batch(
                    actions
                        .into_iter()
                        .map(|action| self.tray_action(action))
                        .collect::<Vec<_>>(),
                );
            }
            Message::Opened => {}
            Message::Close(id) => {
                if self.tray.is_some() && tray::host_available() {
                    self.window = None;
                    return window::close(id);
                }
                return iced::exit();
            }
            Message::Shutdown => return iced::exit(),
            Message::Minimize => {
                if let Some(id) = self.window {
                    return self.update(Message::Close(id));
                }
            }
            Message::Navigate(page) => {
                self.page = page;
                self.confirmation = None;
                self.feedback = None;
                if page == Page::Pair {
                    self.refresh_addresses();
                    if self.state.pairing().is_none() {
                        self.generate_pairing();
                    } else {
                        self.refresh_pair();
                    }
                }
            }
            Message::RotatePairing => {
                self.generate_pairing();
            }
            Message::StartBlePair => {
                if let Some(pair) = self.state.pairing() {
                    let id = state::hash(pair.token.as_bytes());
                    let slot = self.ble_result.clone();
                    self.ble_busy = true;
                    self.feedback = Some(("正在搜索手机的蓝牙广播…".into(), false));
                    thread::spawn(move || {
                        let flag = Arc::new(AtomicBool::new(false));
                        let outcome = ble::connect(&id, Duration::from_secs(75), flag.clone())
                            .map(|link| (link, flag))
                            .map_err(|error| format!("{error:#}"));
                        if let Ok(mut slot) = slot.lock() {
                            *slot = Some(outcome);
                        }
                    });
                } else {
                    self.feedback = Some(("配对码已过期，请重新生成".into(), true));
                }
            }
            Message::RefreshAddresses => {
                self.refresh_addresses();
                self.refresh_pair();
            }
            Message::ChooseAddress(address) => {
                self.chosen_address = Some(address);
                self.refresh_pair();
            }
            Message::RevealCode => self.reveal_code = !self.reveal_code,
            Message::CopyCode => {
                if let Some(pair) = self
                    .pair
                    .as_ref()
                    .filter(|pair| pair.deadline > Instant::now())
                {
                    self.feedback = Some(("配对码已复制".into(), false));
                    return clipboard::write(pair.code.clone());
                }
            }
            Message::CopyAddress => {
                if let Some(pair) = &self.pair {
                    self.feedback = Some(("连接地址已复制".into(), false));
                    return clipboard::write(format!("{}:{}", pair.address, pair.port));
                }
            }
            Message::TogglePause => {
                self.state
                    .edit(|settings| settings.paused = !settings.paused);
            }
            Message::OnlyAllowed(value) => {
                self.state.edit(|settings| settings.only_allowed = value)
            }
            Message::HidePreview(value) => {
                self.state.edit(|settings| settings.hide_preview = value)
            }
            Message::Sound(value) => self.state.edit(|settings| settings.sound = value),
            Message::AutoStart(value) => {
                self.feedback = autostart::set(value, &self.state.directory)
                    .err()
                    .map(|error| (format!("无法更新登录启动：{error}"), true));
                self.start_with_system = autostart::enabled();
            }
            Message::RuleInput(value) => self.rule_input = value,
            Message::RuleSet(package, value) => self.state.set_rule(&package, value),
            Message::AddRule => {
                if state::valid_package(self.rule_input.trim()) {
                    self.state.set_rule(&self.rule_input, true);
                    self.rule_input.clear();
                    self.feedback = None;
                } else {
                    self.feedback = Some(("请输入有效的 Android 应用包名".into(), true));
                }
            }
            Message::NameInput(value) => self.name_input = value,
            Message::PortInput(value) => self.port_input = value,
            Message::SaveService => {
                let name = state::clean(&self.name_input, 80).replace('\n', " ");
                if let (false, Some(port)) = (
                    name.is_empty(),
                    self.port_input
                        .trim()
                        .parse::<u16>()
                        .ok()
                        .filter(|port| *port > 0),
                ) {
                    if self.server.is_some()
                        && self.snapshot.port != Some(port)
                        && let Err(error) = std::net::TcpListener::bind((self.bind, port))
                    {
                        self.feedback = Some((format!("无法使用该端口：{error}"), true));
                        return Task::none();
                    }
                    self.state.edit(|settings| {
                        settings.name = name;
                        settings.port = port;
                    });
                    self.active_port = port;
                    if self.snapshot.port != Some(port) || self.server.is_none() {
                        self.start_server();
                    }
                    self.feedback = Some(("设置已保存".into(), false));
                } else {
                    self.feedback = Some(("请输入电脑名称和 1–65535 范围内的端口".into(), true));
                }
            }
            Message::RestartService => self.start_server(),
            Message::Reconnect(id) => self.state.disconnect(&id),
            Message::ConfirmRemove(id) => self.confirmation = Some(id),
            Message::CancelRemove => self.confirmation = None,
            Message::Remove(id) => {
                self.state.remove_device(&id);
                self.confirmation = None;
            }
        }
        self.snapshot = self.state.snapshot();
        Task::none()
    }

    fn tray_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Show => self.show_window(),
            Action::Pause => self.update(Message::TogglePause),
            Action::Devices => {
                let _ = self.update(Message::Navigate(Page::Devices));
                self.show_window()
            }
            Action::Settings => {
                let _ = self.update(Message::Navigate(Page::Settings));
                self.show_window()
            }
            Action::Exit => iced::exit(),
        }
    }

    fn show_window(&mut self) -> Task<Message> {
        if let Some(id) = self.window {
            return window::gain_focus(id);
        }
        let icon = window::icon::from_rgba(tray::icon_pixels(Health::Online), 32, 32).ok();
        let (id, open) = window::open(window::Settings {
            size: Size::new(900.0, 600.0),
            min_size: Some(Size::new(760.0, 500.0)),
            icon,
            exit_on_close_request: false,
            #[cfg(target_os = "linux")]
            platform_specific: window::settings::PlatformSpecific {
                application_id: "io.notifylink.Desktop".into(),
                ..window::settings::PlatformSpecific::default()
            },
            ..window::Settings::default()
        });
        self.window = Some(id);
        open.map(|_| Message::Opened)
    }

    fn start_server(&mut self) {
        drop(self.server.take());
        self.server = Receiver::start(
            self.state.clone(),
            &self.identity,
            self.bind,
            self.active_port,
        )
        .ok()
        .map(Arc::new);
        self.snapshot = self.state.snapshot();
        self.refresh_pair();
    }

    fn refresh_addresses(&mut self) {
        self.addresses = addresses(self.bind);
        if !self
            .chosen_address
            .is_some_and(|ip| self.addresses.contains(&ip))
        {
            self.chosen_address = self.addresses.first().copied();
        }
    }

    fn generate_pairing(&mut self) {
        self.reveal_code = false;
        match self.state.new_pairing() {
            Ok(_) => {
                self.feedback = None;
                self.refresh_pair();
            }
            Err(error) => {
                self.feedback = Some((error.to_string(), true));
            }
        }
    }

    fn refresh_pair(&mut self) {
        self.pair = match (
            self.state.pairing(),
            self.chosen_address,
            self.state.snapshot().port,
        ) {
            (Some(Pairing { token, deadline }), Some(address), Some(port)) => {
                let code = format!("{}-{token}", self.identity.fingerprint);
                let payload = format!("notifylink://pair?ip={address}&port={port}&code={code}");
                let qr = qr_code::Data::new(payload).ok();
                let ble_qr = qr_code::Data::new(format!("notifylink://ble?code={code}")).ok();
                Some(PairDisplay {
                    code,
                    deadline,
                    qr,
                    ble_qr,
                    address,
                    port,
                })
            }
            _ => None,
        };
    }

    fn view(&self, _: window::Id) -> Element<'_, Message> {
        let (status, status_color, status_soft) = self.service_status();

        let brand = row![
            container(icon(glyph::BELL, 16, SURFACE))
                .width(32)
                .height(32)
                .align_x(Horizontal::Center)
                .align_y(Vertical::Center)
                .style(|_| {
                    container::Style::default()
                        .background(ACCENT)
                        .border(border::rounded(9))
                }),
            column![
                text("NotifyLink").size(15).color(TEXT).font(semibold()),
                text("桌面通知同步").size(11).color(MUTED),
            ]
            .spacing(1),
        ]
        .spacing(10)
        .align_y(Vertical::Center);

        let mut nav = column![].spacing(3);
        for page in [
            Page::Overview,
            Page::Devices,
            Page::Rules,
            Page::Privacy,
            Page::Settings,
        ] {
            let active = if self.page == Page::Pair {
                page == Page::Devices
            } else {
                page == self.page
            };
            nav = nav.push(
                nav_item(page.icon(), page.title(), active).on_press(Message::Navigate(page)),
            );
        }

        let tray_control: Element<'_, Message> = if self.tray.is_some() {
            ghost_button("隐藏到托盘", Some(glyph::MINIMIZE))
                .width(Fill)
                .on_press(Message::Minimize)
                .into()
        } else {
            ghost_button("退出 NotifyLink", Some(glyph::POWER))
                .width(Fill)
                .on_press(Message::Shutdown)
                .into()
        };

        let sidebar = container(
            column![
                brand,
                Space::new().height(16),
                nav,
                Space::new().height(Fill),
                divider(),
                row![dot(status_color, 7), text(status).size(12).color(MUTED)]
                    .spacing(7)
                    .align_y(Vertical::Center),
                tray_control,
            ]
            .spacing(10),
        )
        .width(216)
        .height(Fill)
        .padding([18, 14])
        .style(|_| container::Style::default().background(SURFACE));

        let heading = row![
            column![
                text(self.page.title()).size(22).color(TEXT).font(semibold()),
                text(self.page.subtitle()).size(13).color(MUTED),
            ]
            .spacing(5)
            .width(Fill),
            badge(status, status_color, status_soft),
        ]
        .spacing(12)
        .align_y(Vertical::Center);

        let page = match self.page {
            Page::Overview => self.overview(),
            Page::Devices => self.devices(),
            Page::Rules => self.rules(),
            Page::Privacy => self.privacy(),
            Page::Settings => self.settings(),
            Page::Pair => self.pairing(),
        };

        let mut content = column![heading].spacing(16).width(Fill);
        if let Some(error) = self.snapshot.error.as_deref() {
            content = content.push(
                container(
                    column![
                        row![
                            icon(glyph::ALERT, 16, RED),
                            text("接收服务无法启动").size(14).color(RED).font(semibold()),
                        ]
                        .spacing(8)
                        .align_y(Vertical::Center),
                        text(error).size(12).color(MUTED),
                        secondary_button("前往通用设置", Some(glyph::SETTINGS))
                            .on_press(Message::Navigate(Page::Settings)),
                    ]
                    .spacing(10),
                )
                .padding(16)
                .width(Fill)
                .style(|_| {
                    container::Style::default()
                        .background(RED_SOFT)
                        .border(border::rounded(12).width(1).color(RED_BORDER))
                }),
            );
        }
        if let Some(error) = self.snapshot.storage_error.as_deref() {
            content = content.push(banner(error, true));
        }
        if let Some((message, error)) = &self.feedback {
            content = content.push(banner(message, *error));
        }
        content = content.push(page);

        // 让背景随页面高度重绘，并在滚动视口和侧栏分隔线之间保留固定留白。
        let main = container(
            scrollable(
                container(content)
                    .padding(padding::vertical(24).left(20).right(28))
                    .width(Fill)
                    .style(|_| container::Style::default().background(BG)),
            )
            .width(Fill)
            .height(Fill),
        )
        .padding(padding::left(8))
        .width(Fill)
        .height(Fill);

        container(row![
            sidebar,
            rule::vertical(1).style(|_| rule::Style {
                color: BORDER,
                radius: border::Radius::default(),
                fill_mode: rule::FillMode::Full,
                snap: true,
            }),
            main,
        ])
        .height(Fill)
        .width(Fill)
        .style(|_| container::Style::default().background(BG).color(TEXT))
        .into()
    }

    fn service_status(&self) -> (&'static str, Color, Color) {
        if self.snapshot.port.is_none() {
            ("服务未启动", RED, RED_SOFT)
        } else if self.snapshot.settings.paused {
            ("转发已暂停", AMBER, AMBER_SOFT)
        } else {
            ("服务运行中", GREEN, GREEN_SOFT)
        }
    }

    fn overview(&self) -> Element<'_, Message> {
        let peer = self
            .snapshot
            .devices
            .iter()
            .find(|peer| peer.online)
            .or_else(|| self.snapshot.devices.first());
        let (name, line, badge_label, ink, soft, online) = if let Some(peer) = peer {
            let (label, ink, soft) = if peer.online {
                ("已连接", GREEN, GREEN_SOFT)
            } else {
                ("等待重连", AMBER, AMBER_SOFT)
            };
            (
                peer.device.name.as_str(),
                format!("{} · 已配对", channel_label(&peer.device)),
                label,
                ink,
                soft,
                peer.online,
            )
        } else {
            (
                "等待连接手机",
                "通过局域网添加 Android 设备".into(),
                "未连接",
                RED,
                RED_SOFT,
                false,
            )
        };
        let connection = card(
            column![
                row![
                    chip(
                        glyph::SMARTPHONE,
                        if online { ACCENT } else { MUTED },
                        if online { ACCENT_SOFT } else { HOVER },
                        44,
                    ),
                    column![
                        text(name).size(16).color(TEXT).font(semibold()),
                        text(line).size(12).color(MUTED),
                    ]
                    .spacing(3)
                    .width(Fill),
                    badge(badge_label, ink, soft),
                ]
                .spacing(14)
                .align_y(Vertical::Center),
                divider(),
                row![
                    row![
                        icon(glyph::CLOCK, 13, FAINT),
                        text(format!(
                            "最近接收  {}",
                            if self.snapshot.last_received.is_empty() {
                                "暂无"
                            } else {
                                &self.snapshot.last_received
                            }
                        ))
                        .size(12)
                        .color(MUTED),
                    ]
                    .spacing(6)
                    .align_y(Vertical::Center),
                    Space::new().width(Fill),
                    row![
                        icon(glyph::WIFI, 13, FAINT),
                        text(self.snapshot.port.map_or_else(
                            || "监听未启动".into(),
                            |port| format!("TLS · {port}")
                        ))
                        .size(12)
                        .color(MUTED),
                    ]
                    .spacing(6)
                    .align_y(Vertical::Center),
                ],
            ]
            .spacing(14),
        );

        let stats = row![
            stat_card(
                "收到通知",
                self.snapshot.stats.received,
                glyph::INBOX,
                ACCENT,
                ACCENT_SOFT,
                TEXT,
            ),
            stat_card(
                "成功推送",
                self.snapshot.stats.sent,
                glyph::SEND,
                GREEN,
                GREEN_SOFT,
                if self.snapshot.stats.sent > 0 { GREEN } else { MUTED },
            ),
            stat_card(
                "推送失败",
                self.snapshot.stats.failed,
                glyph::ALERT,
                RED,
                RED_SOFT,
                if self.snapshot.stats.failed > 0 { RED } else { MUTED },
            ),
        ]
        .spacing(12);

        let mut activity = column![].spacing(10);
        if self.snapshot.activity.is_empty() {
            activity = activity.push(
                column![
                    icon(glyph::INBOX, 22, FAINT),
                    text("暂无活动").size(13).color(MUTED),
                ]
                .spacing(8)
                .align_x(Horizontal::Center)
                .width(Fill),
            );
        }
        for event in self.snapshot.activity.iter().take(6) {
            activity = activity.push(
                row![
                    icon(
                        if event.failed {
                            glyph::CROSS_CIRCLE
                        } else {
                            glyph::CHECK_CIRCLE
                        },
                        14,
                        if event.failed { RED } else { GREEN },
                    ),
                    text(&event.text).size(13).color(TEXT).width(Fill),
                    text(&event.time).size(12).color(MUTED),
                ]
                .spacing(9)
                .align_y(Vertical::Center),
            );
        }
        let activity_card = card(
            column![
                row![
                    icon(glyph::ACTIVITY, 15, MUTED),
                    text("最近活动").size(14).color(TEXT).font(semibold()),
                ]
                .spacing(8)
                .align_y(Vertical::Center),
                divider(),
                activity,
            ]
            .spacing(12),
        );

        column![
            connection,
            text("今日转发统计").size(13).color(MUTED).font(medium()),
            stats,
            activity_card,
        ]
        .spacing(12)
        .into()
    }

    fn devices(&self) -> Element<'_, Message> {
        let header = row![
            text(format!("已配对 {} 台设备", self.snapshot.devices.len()))
                .size(13)
                .color(MUTED),
            Space::new().width(Fill),
            primary_button("添加手机", Some(glyph::PLUS)).on_press(Message::Navigate(Page::Pair)),
        ]
        .align_y(Vertical::Center);

        let mut peers = column![header].spacing(12);
        if self.snapshot.devices.is_empty() {
            return peers
                .push(
                    container(
                        column![
                            chip(glyph::SMARTPHONE, MUTED, HOVER, 48),
                            text("尚未配对设备").size(15).color(TEXT).font(semibold()),
                            text("点击「添加手机」，让手机和电脑连接到同一局域网。")
                                .size(13)
                                .color(MUTED),
                        ]
                        .spacing(10)
                        .align_x(Horizontal::Center)
                        .width(Fill),
                    )
                    .padding([30, 18])
                    .width(Fill)
                    .style(|_| {
                        container::Style::default()
                            .background(SURFACE)
                            .border(border::rounded(12).width(1).color(BORDER))
                    }),
                )
                .into();
        }
        for peer in &self.snapshot.devices {
            let device = &peer.device;
            let (badge_label, ink, soft) = if peer.online {
                ("已连接", GREEN, GREEN_SOFT)
            } else {
                ("等待重连", AMBER, AMBER_SOFT)
            };
            let mut item = column![
                row![
                    chip(
                        glyph::SMARTPHONE,
                        if peer.online { ACCENT } else { MUTED },
                        if peer.online { ACCENT_SOFT } else { HOVER },
                        40,
                    ),
                    column![
                        text(&device.name).size(15).color(TEXT).font(semibold()),
                        text(format!(
                            "{} · 上次连接 {}",
                            channel_label(device),
                            device.last_seen
                        ))
                        .size(12)
                        .color(MUTED),
                    ]
                    .spacing(3)
                    .width(Fill),
                    badge(badge_label, ink, soft),
                ]
                .spacing(12)
                .align_y(Vertical::Center),
            ]
            .spacing(12);
            if self.confirmation.as_deref() == Some(device.id.as_str()) {
                item = item.push(
                    container(
                        column![
                            text("移除后，这台手机需要再次配对。").size(13).color(RED),
                            row![
                                danger_solid_button("确认移除")
                                    .on_press(Message::Remove(device.id.clone())),
                                secondary_button("取消", None).on_press(Message::CancelRemove),
                            ]
                            .spacing(8),
                        ]
                        .spacing(10),
                    )
                    .padding(12)
                    .width(Fill)
                    .style(|_| {
                        container::Style::default()
                            .background(RED_SOFT)
                            .border(border::rounded(10))
                    }),
                );
            } else {
                let mut actions = row![Space::new().width(Fill)].spacing(8);
                if peer.online {
                    actions = actions.push(
                        secondary_button("重新连接", Some(glyph::ROTATE))
                            .on_press(Message::Reconnect(device.id.clone())),
                    );
                }
                actions = actions.push(
                    danger_button("移除", Some(glyph::TRASH))
                        .on_press(Message::ConfirmRemove(device.id.clone())),
                );
                item = item.push(actions);
            }
            peers = peers.push(card(item));
        }
        peers.into()
    }

    fn rules(&self) -> Element<'_, Message> {
        let mode = card(switch_row(
            "仅接收允许的应用",
            "已有应用的开关独立生效；开启后，新应用需要手动允许。",
            self.snapshot.settings.only_allowed,
            Message::OnlyAllowed,
        ));
        let input = row![
            text_input(
                "Android 应用包名，例如 com.tencent.mobileqq",
                &self.rule_input
            )
            .on_input(Message::RuleInput)
            .on_submit(Message::AddRule)
            .padding([9, 12])
            .style(input_style)
            .width(Fill),
            primary_button("添加", Some(glyph::PLUS)).on_press(Message::AddRule),
        ]
        .spacing(10)
        .align_y(Vertical::Center);

        let mut list = column![].spacing(12);
        if self.snapshot.rules.is_empty() {
            list = list.push(
                column![
                    icon(glyph::APP, 22, FAINT),
                    text("收到通知后，来源应用会出现在这里。")
                        .size(13)
                        .color(MUTED),
                ]
                .spacing(8)
                .align_x(Horizontal::Center)
                .width(Fill),
            );
        }
        for (index, (package, rule)) in self.snapshot.rules.iter().enumerate() {
            if index > 0 {
                list = list.push(divider());
            }
            let id = package.clone();
            list = list.push(
                row![
                    chip(glyph::APP, MUTED, HOVER, 36),
                    column![
                        text(&rule.name).size(14).color(TEXT).font(medium()),
                        text(package).size(12).color(MUTED),
                    ]
                    .spacing(2)
                    .width(Fill),
                    styled_toggler(rule.allowed, move |value| Message::RuleSet(id.clone(), value)),
                ]
                .spacing(12)
                .align_y(Vertical::Center),
            );
        }
        column![mode, input, card(list)].spacing(14).into()
    }

    fn privacy(&self) -> Element<'_, Message> {
        column![
            card(
                column![
                    switch_row(
                        "隐藏发送人和消息正文",
                        "原生通知以应用图标和「新通知」提示展示。",
                        self.snapshot.settings.hide_preview,
                        Message::HidePreview,
                    ),
                    divider(),
                    switch_row(
                        "播放通知提示音",
                        "声音由操作系统的通知设置决定。",
                        self.snapshot.settings.sound,
                        Message::Sound,
                    ),
                ]
                .spacing(14),
            ),
            row![
                icon(glyph::LOCK, 13, FAINT),
                text("NotifyLink 不将消息正文写入磁盘。")
                    .size(12)
                    .color(MUTED),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
        ]
        .spacing(14)
        .into()
    }

    fn settings(&self) -> Element<'_, Message> {
        column![
            card(
                column![
                    section_header(glyph::SERVER, "接收服务"),
                    row![
                        column![
                            text("电脑名称").size(12).color(SECONDARY).font(medium()),
                            text_input("电脑名称", &self.name_input)
                                .on_input(Message::NameInput)
                                .padding([9, 12])
                                .style(input_style),
                        ]
                        .spacing(6)
                        .width(Fill),
                        column![
                            text("监听端口").size(12).color(SECONDARY).font(medium()),
                            text_input("8765", &self.port_input)
                                .on_input(Message::PortInput)
                                .on_submit(Message::SaveService)
                                .padding([9, 12])
                                .style(input_style)
                                .width(140),
                        ]
                        .spacing(6),
                    ]
                    .spacing(14),
                    row![
                        primary_button("保存", Some(glyph::CHECK)).on_press(Message::SaveService),
                        secondary_button("重启接收服务", Some(glyph::REFRESH))
                            .on_press(Message::RestartService),
                    ]
                    .spacing(10),
                ]
                .spacing(14),
            ),
            card(
                column![
                    switch_row(
                        "登录系统时启动 NotifyLink",
                        "登录系统后自动运行，随时接收手机通知。",
                        self.start_with_system,
                        Message::AutoStart,
                    ),
                    divider(),
                    switch_row(
                        "暂停桌面消息转发",
                        "暂停后，手机通知不再推送到这台电脑。",
                        self.snapshot.settings.paused,
                        |_| Message::TogglePause,
                    ),
                ]
                .spacing(14),
            ),
            row![
                icon(glyph::INFO, 13, FAINT),
                text(format!(
                    "配置及图标缓存  {}",
                    self.state.directory.display()
                ))
                .size(12)
                .color(MUTED),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
        ]
        .spacing(14)
        .into()
    }

    fn pairing(&self) -> Element<'_, Message> {
        let Some(pair) = &self.pair else {
            let message = if self.snapshot.port.is_none() {
                "启动接收服务后即可配对手机。"
            } else if self.addresses.is_empty() {
                "未发现可用的局域网 IPv4 地址。"
            } else {
                "生成配对码后可连接手机。"
            };
            return empty_pair_card(
                glyph::QR,
                MUTED,
                HOVER,
                message,
                row![
                    secondary_button("刷新地址", Some(glyph::REFRESH))
                        .on_press(Message::RefreshAddresses),
                    primary_button("生成配对码", Some(glyph::PLUS))
                        .on_press(Message::RotatePairing),
                ]
                .spacing(10)
                .into(),
            );
        };
        let seconds = pair
            .deadline
            .saturating_duration_since(Instant::now())
            .as_secs();
        if seconds == 0 {
            return empty_pair_card(
                glyph::TIMER,
                AMBER,
                AMBER_SOFT,
                "配对码已到期",
                primary_button("生成新配对码", Some(glyph::PLUS))
                    .on_press(Message::RotatePairing)
                    .into(),
            );
        }

        let qr: Element<'_, Message> = if let Some(qr) = pair.qr.as_ref() {
            container(qr_code(qr).cell_size(3))
                .padding(10)
                .style(|_| {
                    container::Style::default()
                        .background(SURFACE)
                        .border(border::rounded(10).width(1).color(BORDER))
                })
                .into()
        } else {
            text("二维码不可用").color(MUTED).into()
        };

        let urgent = seconds < 60;
        let countdown = container(
            row![
                icon(
                    glyph::TIMER,
                    13,
                    if urgent { AMBER } else { MUTED },
                ),
                text(format!("配对凭证剩余 {:02}:{:02}", seconds / 60, seconds % 60))
                    .size(12)
                    .color(if urgent { AMBER } else { MUTED })
                    .font(medium()),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
        )
        .padding([4, 10])
        .style(move |_| {
            container::Style::default()
                .background(if urgent { AMBER_SOFT } else { HOVER })
                .border(border::rounded(20))
        });

        let mut details = column![
            text("手动连接").size(15).color(TEXT).font(semibold()),
            text("在手机的「连接设备」中填写地址并粘贴配对码。")
                .size(12)
                .color(MUTED),
            row![
                icon(glyph::MONITOR, 13, FAINT),
                text(&self.snapshot.settings.name).size(13).color(SECONDARY),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
            container(
                text(format!("{}:{}", pair.address, pair.port))
                    .font(Font::MONOSPACE)
                    .size(15)
                    .color(TEXT),
            )
            .padding([9, 12])
            .width(Fill)
            .style(|_| {
                container::Style::default()
                    .background(BG)
                    .border(border::rounded(8).width(1).color(BORDER))
            }),
            row![
                primary_button("复制配对码", Some(glyph::COPY)).on_press(Message::CopyCode),
                secondary_button("复制地址", Some(glyph::COPY)).on_press(Message::CopyAddress),
            ]
            .spacing(10),
            countdown,
        ]
        .spacing(10)
        .width(Fill);
        if self.addresses.len() > 1 {
            let mut addresses = row![].spacing(7);
            for address in &self.addresses {
                addresses = addresses.push(
                    segment_button(address.to_string(), *address == pair.address)
                        .on_press(Message::ChooseAddress(*address)),
                );
            }
            details = details.push(addresses.wrap());
        }

        let mut controls = column![
            row![qr, details].spacing(20).align_y(Vertical::Center),
            divider(),
            self.bluetooth_section(),
            divider(),
            row![
                secondary_button("刷新配对码", Some(glyph::REFRESH))
                    .on_press(Message::RotatePairing),
                secondary_button(
                    if self.reveal_code {
                        "隐藏配对码"
                    } else {
                        "显示配对码"
                    },
                    Some(if self.reveal_code {
                        glyph::EYE_OFF
                    } else {
                        glyph::EYE
                    }),
                )
                .on_press(Message::RevealCode),
                Space::new().width(Fill),
                ghost_button("返回设备管理", None).on_press(Message::Navigate(Page::Devices)),
            ]
            .spacing(10)
            .align_y(Vertical::Center),
        ]
        .spacing(14);
        if self.reveal_code {
            let lines = [&pair.code[..32], &pair.code[32..64], &pair.code[65..]].join("\n");
            controls = controls.push(
                container(text(lines).font(Font::MONOSPACE).size(13).color(TEXT))
                    .padding(12)
                    .width(Fill)
                    .style(|_| {
                        container::Style::default()
                            .background(BG)
                            .border(border::rounded(8).width(1).color(BORDER))
                    }),
            );
        }
        card(controls).into()
    }

    fn bluetooth_section(&self) -> Element<'_, Message> {
        let qr: Element<'_, Message> = if let Some(data) = self.pair.as_ref().and_then(|p| p.ble_qr.as_ref()) {
            container(qr_code(data).cell_size(2))
                .padding(8)
                .style(|_| {
                    container::Style::default()
                        .background(SURFACE)
                        .border(border::rounded(8).width(1).color(BORDER))
                })
                .into()
        } else {
            text("二维码不可用").size(12).color(MUTED).into()
        };
        let action: Element<'_, Message> = if self.ble_busy {
            secondary_button("正在搜索蓝牙…", Some(glyph::REFRESH)).into()
        } else {
            primary_button("通过蓝牙连接", Some(glyph::SMARTPHONE))
                .on_press(Message::StartBlePair)
                .into()
        };
        let description = column![
            text("蓝牙直连").size(15).color(TEXT).font(semibold()),
            text("手机与电脑不必在同一 Wi‑Fi。扫左侧二维码，或点按钮让电脑搜索这台手机。")
                .size(12)
                .color(MUTED),
            action,
        ]
        .spacing(8)
        .width(Fill);
        row![qr, description]
            .spacing(16)
            .align_y(Vertical::Center)
            .into()
    }
}

fn channel_label(device: &state::Device) -> String {
    if device.transport == "ble" {
        "蓝牙直连".into()
    } else {
        device.address.to_string()
    }
}

fn addresses(bind: Ipv4Addr) -> Vec<Ipv4Addr> {
    if !bind.is_unspecified() {
        return vec![bind];
    }
    let mut addresses: Vec<_> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|interface| match interface.ip() {
            std::net::IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_link_local() => Some(ip),
            _ => None,
        })
        .collect();
    addresses.sort_by_key(|ip| (!ip.is_private(), *ip));
    addresses.dedup();
    addresses
}

fn chinese_font() -> iced::Font {
    let mut database = fontdb::Database::new();
    database.load_system_fonts();
    for name in [
        "Noto Sans CJK SC",
        "Noto Sans SC",
        "Microsoft YaHei",
        "PingFang SC",
        "WenQuanYi Zen Hei",
    ] {
        if database
            .query(&fontdb::Query {
                families: &[fontdb::Family::Name(name)],
                ..fontdb::Query::default()
            })
            .is_some()
        {
            return iced::Font::with_name(name);
        }
    }
    iced::Font::DEFAULT
}

// ---------- 设计系统组件 ----------

fn icon(glyph: &'static [u8], size: impl Into<Pixels>, color: Color) -> Element<'static, Message> {
    let size = size.into();
    svg(svg::Handle::from_memory(glyph))
        .width(size)
        .height(size)
        .style(move |_, _| svg::Style { color: Some(color) })
        .into()
}

fn divider<'a>() -> rule::Rule<'a, Theme> {
    rule::horizontal(1).style(|_| rule::Style {
        color: BORDER,
        radius: border::Radius::default(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    })
}

// 卡片和主按钮使用平面样式，避免 tiny-skia 的阴影超出局部重绘区域。
fn card<'a>(content: impl Into<Element<'a, Message>>) -> container::Container<'a, Message> {
    container(content).padding(18).width(Fill).style(|_| {
        container::Style::default()
            .background(SURFACE)
            .border(border::rounded(12).width(1).color(BORDER))
    })
}

fn chip<'a>(
    glyph: &'static [u8],
    ink: Color,
    soft: Color,
    size: impl Into<Pixels>,
) -> container::Container<'a, Message> {
    let size = size.into().0;
    container(icon(glyph, size * 0.45, ink))
        .width(size)
        .height(size)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .style(move |_| {
            container::Style::default()
                .background(soft)
                .border(border::rounded(size * 0.28))
        })
}

fn badge<'a>(
    label: impl Into<String>,
    ink: Color,
    soft: Color,
) -> container::Container<'a, Message> {
    container(
        row![dot(ink, 6), text(label.into()).size(12).color(ink).font(medium())]
            .spacing(6)
            .align_y(Vertical::Center),
    )
    .padding([4, 10])
    .style(move |_| {
        container::Style::default()
            .background(soft)
            .border(border::rounded(20))
    })
}

fn dot<'a>(color: Color, size: impl Into<Pixels>) -> container::Container<'a, Message> {
    let size = size.into().0;
    container(Space::new())
        .width(size)
        .height(size)
        .style(move |_| {
            container::Style::default()
                .background(color)
                .border(border::rounded(size))
        })
}

fn banner<'a>(message: &'a str, error: bool) -> container::Container<'a, Message> {
    let (ink, soft, border_color, glyph) = if error {
        (RED, RED_SOFT, RED_BORDER, glyph::ALERT)
    } else {
        (GREEN, GREEN_SOFT, GREEN_BORDER, glyph::CHECK_CIRCLE)
    };
    container(
        row![icon(glyph, 15, ink), text(message).size(13).color(ink)]
            .spacing(8)
            .align_y(Vertical::Center),
    )
    .padding([10, 14])
    .width(Fill)
    .style(move |_| {
        container::Style::default()
            .background(soft)
            .border(border::rounded(10).width(1).color(border_color))
    })
}

fn section_header<'a>(glyph: &'static [u8], title: &'static str) -> Element<'a, Message> {
    row![
        icon(glyph, 15, MUTED),
        text(title).size(14).color(TEXT).font(semibold()),
    ]
    .spacing(8)
    .align_y(Vertical::Center)
    .into()
}

fn stat_card<'a>(
    label: &'static str,
    value: u64,
    glyph: &'static [u8],
    ink: Color,
    soft: Color,
    value_color: Color,
) -> container::Container<'a, Message> {
    card(
        row![
            column![
                text(label).size(12).color(MUTED),
                text(value.to_string()).size(26).color(value_color).font(semibold()),
            ]
            .spacing(6)
            .width(Fill),
            chip(glyph, ink, soft, 36),
        ]
        .spacing(12)
        .align_y(Vertical::Center),
    )
    .width(Length::FillPortion(1))
}

fn switch_row<'a>(
    title: &'static str,
    description: &'static str,
    value: bool,
    on_toggle: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    row![
        column![
            text(title).size(14).color(TEXT).font(medium()),
            text(description).size(12).color(MUTED),
        ]
        .spacing(3)
        .width(Fill),
        styled_toggler(value, on_toggle),
    ]
    .spacing(14)
    .align_y(Vertical::Center)
    .into()
}

fn styled_toggler<'a>(
    value: bool,
    on_toggle: impl Fn(bool) -> Message + 'a,
) -> toggler::Toggler<'a, Message> {
    toggler(value)
        .on_toggle(on_toggle)
        .size(22)
        .style(|_, status| {
            let toggled = matches!(
                status,
                toggler::Status::Active { is_toggled: true }
                    | toggler::Status::Hovered { is_toggled: true }
            );
            toggler::Style {
                background: if toggled {
                    ACCENT.into()
                } else {
                    BORDER_STRONG.into()
                },
                background_border_width: 0.0,
                background_border_color: Color::TRANSPARENT,
                foreground: SURFACE.into(),
                foreground_border_width: 0.0,
                foreground_border_color: Color::TRANSPARENT,
                text_color: Some(TEXT),
                border_radius: None,
                padding_ratio: 0.15,
            }
        })
}

fn input_style(_: &Theme, status: text_input::Status) -> text_input::Style {
    let focused = matches!(status, text_input::Status::Focused { .. });
    text_input::Style {
        background: SURFACE.into(),
        border: border::rounded(8)
            .width(if focused { 1.5 } else { 1.0 })
            .color(if focused { ACCENT } else { BORDER_STRONG }),
        icon: MUTED,
        placeholder: FAINT,
        value: TEXT,
        selection: ACCENT_SOFT,
    }
}

fn button_content(
    label: impl Into<String>,
    glyph: Option<&'static [u8]>,
    color: Color,
) -> Element<'static, Message> {
    let label = text(label.into()).size(13).color(color);
    match glyph {
        Some(glyph) => row![icon(glyph, 14, color), label]
            .spacing(6)
            .align_y(Vertical::Center)
            .into(),
        None => label.into(),
    }
}

fn primary_button(
    label: impl Into<String>,
    glyph: Option<&'static [u8]>,
) -> button::Button<'static, Message> {
    button(button_content(label, glyph, SURFACE))
        .padding([8, 14])
        .style(|_, status| {
            let background = match status {
                button::Status::Hovered => ACCENT_HOVER,
                button::Status::Pressed => ACCENT_PRESSED,
                button::Status::Disabled => ACCENT_BORDER,
                _ => ACCENT,
            };
            button::Style {
                background: Some(background.into()),
                text_color: SURFACE,
                border: border::rounded(8),
                ..button::Style::default()
            }
        })
}

fn secondary_button(
    label: impl Into<String>,
    glyph: Option<&'static [u8]>,
) -> button::Button<'static, Message> {
    button(button_content(label, glyph, SECONDARY))
        .padding([8, 14])
        .style(|_, status| {
            let background = match status {
                button::Status::Hovered => HOVER,
                button::Status::Pressed => PRESSED,
                _ => SURFACE,
            };
            button::Style {
                background: Some(background.into()),
                text_color: SECONDARY,
                border: border::rounded(8).width(1).color(BORDER_STRONG),
                ..button::Style::default()
            }
        })
}

fn danger_button(
    label: impl Into<String>,
    glyph: Option<&'static [u8]>,
) -> button::Button<'static, Message> {
    button(button_content(label, glyph, RED))
        .padding([8, 14])
        .style(|_, status| {
            let background = match status {
                button::Status::Hovered | button::Status::Pressed => Some(RED_SOFT.into()),
                _ => None,
            };
            button::Style {
                background,
                text_color: RED,
                border: border::rounded(8),
                ..button::Style::default()
            }
        })
}

fn danger_solid_button(label: impl Into<String>) -> button::Button<'static, Message> {
    button(button_content(label, None, SURFACE))
        .padding([8, 14])
        .style(|_, status| {
            let background = match status {
                button::Status::Hovered | button::Status::Pressed => RED_HOVER,
                _ => RED,
            };
            button::Style {
                background: Some(background.into()),
                text_color: SURFACE,
                border: border::rounded(8),
                ..button::Style::default()
            }
        })
}

fn ghost_button(
    label: impl Into<String>,
    glyph: Option<&'static [u8]>,
) -> button::Button<'static, Message> {
    button(button_content(label, glyph, MUTED))
        .padding([8, 14])
        .style(|_, status| {
            let background = match status {
                button::Status::Hovered => Some(HOVER.into()),
                button::Status::Pressed => Some(PRESSED.into()),
                _ => None,
            };
            button::Style {
                background,
                text_color: MUTED,
                border: border::rounded(8),
                ..button::Style::default()
            }
        })
}

fn nav_item(
    glyph: &'static [u8],
    label: &'static str,
    active: bool,
) -> button::Button<'static, Message> {
    let color = if active { ACCENT } else { SECONDARY };
    let font = if active { semibold() } else { base_font() };
    button(
        row![icon(glyph, 15, color), text(label).size(13).color(color).font(font)]
            .spacing(9)
            .align_y(Vertical::Center),
    )
    .width(Fill)
    .padding([8, 10])
    .style(move |_, status| {
        let background = if active {
            Some(ACCENT_SOFT.into())
        } else {
            match status {
                button::Status::Hovered => Some(HOVER.into()),
                button::Status::Pressed => Some(PRESSED.into()),
                _ => None,
            }
        };
        button::Style {
            background,
            text_color: color,
            border: border::rounded(8),
            ..button::Style::default()
        }
    })
}

fn segment_button(label: impl Into<String>, active: bool) -> button::Button<'static, Message> {
    let color = if active { ACCENT } else { MUTED };
    button(text(label.into()).size(12).color(color).font(medium()))
        .padding([5, 12])
        .style(move |_, status| {
            let background = if active {
                ACCENT_SOFT
            } else {
                match status {
                    button::Status::Hovered => HOVER,
                    button::Status::Pressed => PRESSED,
                    _ => SURFACE,
                }
            };
            button::Style {
                background: Some(background.into()),
                text_color: color,
                border: border::rounded(20)
                    .width(1)
                    .color(if active { ACCENT_BORDER } else { BORDER_STRONG }),
                ..button::Style::default()
            }
        })
}

fn empty_pair_card<'a>(
    glyph: &'static [u8],
    ink: Color,
    soft: Color,
    message: &'static str,
    actions: Element<'a, Message>,
) -> Element<'a, Message> {
    container(
        column![
            chip(glyph, ink, soft, 48),
            text(message).size(14).color(TEXT).font(medium()),
            actions,
        ]
        .spacing(12)
        .align_x(Horizontal::Center)
        .width(Fill),
    )
    .padding([30, 18])
    .width(Fill)
    .style(|_| {
        container::Style::default()
            .background(SURFACE)
            .border(border::rounded(12).width(1).color(BORDER))
    })
    .into()
}
