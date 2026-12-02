use crate::state::Snapshot;
use anyhow::Result;
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
};

#[derive(Debug, Clone, Copy)]
pub enum Action {
    Show,
    Pause,
    Devices,
    Settings,
    Exit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    Online,
    Waiting,
    Offline,
}

pub fn health(snapshot: &Snapshot) -> Health {
    if snapshot.port.is_none() {
        Health::Offline
    } else if snapshot.devices.iter().any(|device| device.online) {
        Health::Online
    } else if snapshot.devices.is_empty() {
        Health::Offline
    } else {
        Health::Waiting
    }
}

pub struct Tray {
    icon: TrayIcon,
    status: MenuItem,
    pause: MenuItem,
    current: Option<(Health, String, bool)>,
}

impl Tray {
    pub fn new() -> Result<Self> {
        let menu = Menu::new();
        let status = MenuItem::with_id("status", "等待手机连接", false, None);
        let show = MenuItem::with_id("show", "显示主窗口", true, None);
        let pause = MenuItem::with_id("pause", "暂停消息转发", true, None);
        let devices = MenuItem::with_id("devices", "设备管理", true, None);
        let settings = MenuItem::with_id("settings", "设置", true, None);
        let exit = MenuItem::with_id("exit", "退出 NotifyLink", true, None);
        let top_rule = PredefinedMenuItem::separator();
        let bottom_rule = PredefinedMenuItem::separator();
        menu.append_items(&[
            &status,
            &top_rule,
            &show,
            &pause,
            &devices,
            &settings,
            &bottom_rule,
            &exit,
        ])?;
        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("NotifyLink Desktop")
            .with_icon(icon(Health::Offline)?)
            .with_menu_on_left_click(false)
            .build()?;
        Ok(Self {
            icon,
            status,
            pause,
            current: None,
        })
    }

    pub fn update(&mut self, snapshot: &Snapshot) {
        let health = health(snapshot);
        let online: Vec<_> = snapshot.devices.iter().filter(|peer| peer.online).collect();
        let label = match (health, online.as_slice()) {
            (Health::Online, [peer]) => format!("已连接 · {}", peer.device.name),
            (Health::Online, _) => format!("已连接 · {} 台手机", online.len()),
            (Health::Waiting, _) => "等待手机重连".into(),
            (Health::Offline, _) if snapshot.port.is_none() => "接收服务未启动".into(),
            _ => "等待手机配对".into(),
        };
        let value = (health, label, snapshot.settings.paused);
        if self.current.as_ref() == Some(&value) {
            return;
        }
        self.status.set_text(&value.1);
        self.pause.set_text(if value.2 {
            "恢复消息转发"
        } else {
            "暂停消息转发"
        });
        let _ = self
            .icon
            .set_tooltip(Some(format!("NotifyLink · {}", value.1)));
        if let Ok(icon) = icon(health) {
            let _ = self.icon.set_icon(Some(icon));
        }
        self.current = Some(value);
    }

    pub fn events(&self) -> Vec<Action> {
        let mut result = Vec::new();
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            let action = match event.id().as_ref() {
                "show" => Action::Show,
                "pause" => Action::Pause,
                "devices" => Action::Devices,
                "settings" => Action::Settings,
                "exit" => Action::Exit,
                _ => continue,
            };
            result.push(action);
        }
        for event in TrayIconEvent::receiver().try_iter() {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                result.push(Action::Show);
            }
        }
        result
    }
}

pub fn host_available() -> bool {
    #[cfg(target_os = "linux")]
    {
        zbus::blocking::Connection::session()
            .ok()
            .and_then(|connection| {
                let proxy = zbus::blocking::Proxy::new(
                    &connection,
                    "org.kde.StatusNotifierWatcher",
                    "/StatusNotifierWatcher",
                    "org.kde.StatusNotifierWatcher",
                )
                .ok()?;
                proxy
                    .get_property::<bool>("IsStatusNotifierHostRegistered")
                    .ok()
            })
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

pub fn icon_pixels(health: Health) -> Vec<u8> {
    let status = match health {
        Health::Online => [65, 180, 119, 255],
        Health::Waiting => [234, 172, 66, 255],
        Health::Offline => [226, 95, 93, 255],
    };
    let mut rgba = vec![0; 32 * 32 * 4];
    for y in 0..32 {
        for x in 0..32 {
            let cx = x.clamp(8, 23);
            let cy = y.clamp(8, 23);
            let inside = (x - cx) * (x - cx) + (y - cy) * (y - cy) <= 42;
            if !inside {
                continue;
            }
            let screen = (7..=22).contains(&x)
                && (8..=19).contains(&y)
                && (x == 7 || x == 22 || y == 8 || y == 19);
            let foot = (x == 14 && (19..=23).contains(&y)) || (y == 23 && (11..=17).contains(&x));
            let mobile = (19..=26).contains(&x) && (14..=24).contains(&y);
            let mobile_edge = mobile && (x == 19 || x == 26 || y == 14 || y == 24);
            let dot = (x - 25) * (x - 25) + (y - 7) * (y - 7) <= 12;
            let pixel = if dot {
                status
            } else if mobile_edge || (!mobile && (screen || foot)) {
                [249, 252, 255, 255]
            } else {
                [60, 88, 125, 255]
            };
            let offset = (y * 32 + x) as usize * 4;
            rgba[offset..offset + 4].copy_from_slice(&pixel);
        }
    }
    rgba
}

fn icon(health: Health) -> Result<Icon> {
    Ok(Icon::from_rgba(icon_pixels(health), 32, 32)?)
}
