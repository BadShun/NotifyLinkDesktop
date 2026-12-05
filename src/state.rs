use anyhow::{Context, Result, bail};
use chrono::Local;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    io::Write,
    net::{Ipv4Addr, Shutdown, TcpStream},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

const PAIRING_LIFETIME: Duration = Duration::from_secs(300);
const DEDUP_LIFETIME: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub name: String,
    pub port: u16,
    pub only_allowed: bool,
    pub hide_preview: bool,
    pub sound: bool,
    pub paused: bool,
    pub legacy_allowed: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            name: hostname::get()
                .ok()
                .map(|name| clean(&name.to_string_lossy(), 80))
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| "NotifyLink 电脑".into()),
            port: 8765,
            only_allowed: false,
            hide_preview: false,
            sound: true,
            paused: false,
            legacy_allowed: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub address: Ipv4Addr,
    pub last_seen: String,
    /// "wifi" or "ble"; older settings files have no field and were all Wi-Fi.
    #[serde(default = "wifi_transport")]
    pub transport: String,
}

fn wifi_transport() -> String {
    "wifi".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppRule {
    pub name: String,
    pub allowed: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Stats {
    day: String,
    pub received: u64,
    pub sent: u64,
    pub failed: u64,
}

impl Stats {
    fn today(&mut self) {
        let day = Local::now().format("%Y-%m-%d").to_string();
        if self.day != day {
            *self = Self {
                day,
                ..Self::default()
            };
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    settings: Settings,
    devices: BTreeMap<String, Device>,
    rules: BTreeMap<String, AppRule>,
    stats: Stats,
}

#[derive(Debug, Clone)]
pub struct Activity {
    pub text: String,
    pub time: String,
    pub failed: bool,
}

#[derive(Debug, Clone)]
pub struct DeviceView {
    pub device: Device,
    pub online: bool,
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub settings: Settings,
    pub devices: Vec<DeviceView>,
    pub rules: BTreeMap<String, AppRule>,
    pub stats: Stats,
    pub activity: Vec<Activity>,
    pub last_received: String,
    pub port: Option<u16>,
    pub error: Option<String>,
    pub storage_error: Option<String>,
}

#[derive(Clone)]
pub struct Pairing {
    pub token: String,
    pub deadline: Instant,
}

pub struct Incoming {
    pub package: String,
    pub app: String,
    pub title: String,
    pub text: String,
    pub time: i64,
    pub id: Option<String>,
}

#[derive(Clone)]
pub struct Policy {
    pub hide_preview: bool,
    pub sound: bool,
}

pub enum Intake {
    Forward(Policy),
    Filtered,
    Revoked,
}

/// How to interrupt a live session: close the socket, or signal a BLE worker to stop.
pub enum SessionHandle {
    Tcp(TcpStream),
    Ble(Arc<std::sync::atomic::AtomicBool>),
}

impl SessionHandle {
    pub fn shutdown(&self) {
        match self {
            Self::Tcp(socket) => {
                let _ = socket.shutdown(Shutdown::Both);
            }
            Self::Ble(flag) => flag.store(true, std::sync::atomic::Ordering::Relaxed),
        }
    }
}

struct Session {
    number: u64,
    handle: SessionHandle,
}

#[derive(Default)]
struct Inner {
    saved: Saved,
    sessions: BTreeMap<String, Session>,
    pairing: Option<Pairing>,
    next_session: u64,
    activity: VecDeque<Activity>,
    recent: VecDeque<(String, Instant)>,
    last_received: String,
    port: Option<u16>,
    error: Option<String>,
    storage_error: Option<String>,
}

pub struct State {
    pub directory: PathBuf,
    legacy_id: Option<String>,
    inner: Mutex<Inner>,
}

impl State {
    pub fn load(directory: PathBuf) -> Result<Arc<Self>> {
        let path = directory.join("desktop.json");
        let saved = match fs::read(&path) {
            Ok(data) => serde_json::from_slice(&data)
                .with_context(|| format!("无法读取设置 {}", path.display()))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Saved::default(),
            Err(error) => return Err(error.into()),
        };
        let legacy_id = match fs::read_to_string(directory.join("pairing-token")) {
            Ok(value) => {
                let value = value.trim().to_ascii_uppercase();
                if valid_token(&value) {
                    Some(hash(value.as_bytes()))
                } else {
                    None
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        Ok(Arc::new(Self {
            directory,
            legacy_id,
            inner: Mutex::new(Inner {
                saved,
                ..Inner::default()
            }),
        }))
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn persist(&self, inner: &mut Inner) -> Result<()> {
        let result = (|| {
            let data = serde_json::to_vec_pretty(&inner.saved)?;
            atomic_write(&self.directory.join("desktop.json"), &data)
        })();
        inner.storage_error = result
            .as_ref()
            .err()
            .map(|error| format!("保存设置失败：{error}"));
        result
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut inner = self.inner();
        inner.saved.stats.today();
        Snapshot {
            settings: inner.saved.settings.clone(),
            devices: inner
                .saved
                .devices
                .values()
                .map(|device| DeviceView {
                    device: device.clone(),
                    online: inner.sessions.contains_key(&device.id),
                })
                .collect(),
            rules: inner.saved.rules.clone(),
            stats: inner.saved.stats.clone(),
            activity: inner.activity.iter().cloned().collect(),
            last_received: inner.last_received.clone(),
            port: inner.port,
            error: inner.error.clone(),
            storage_error: inner.storage_error.clone(),
        }
    }

    pub fn listen_status(&self, port: Option<u16>, error: Option<String>) {
        let mut inner = self.inner();
        inner.port = port;
        inner.error = error;
    }

    pub fn name(&self) -> String {
        self.inner().saved.settings.name.clone()
    }

    pub fn configured_port(&self) -> u16 {
        self.inner().saved.settings.port
    }

    pub fn edit(&self, change: impl FnOnce(&mut Settings)) {
        let mut inner = self.inner();
        change(&mut inner.saved.settings);
        let _ = self.persist(&mut inner);
    }

    pub fn set_rule(&self, package: &str, allowed: bool) {
        let package = package.trim();
        if !valid_package(package) {
            return;
        }
        let mut inner = self.inner();
        inner
            .saved
            .rules
            .entry(package.into())
            .or_insert_with(|| AppRule {
                name: package.into(),
                allowed,
            })
            .allowed = allowed;
        let _ = self.persist(&mut inner);
    }

    pub fn new_pairing(&self) -> Result<Pairing> {
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).context("无法生成配对凭证")?;
        let code = Pairing {
            token: hex::encode_upper(bytes),
            deadline: Instant::now() + PAIRING_LIFETIME,
        };
        self.inner().pairing = Some(code.clone());
        Ok(code)
    }

    pub fn pairing(&self) -> Option<Pairing> {
        self.inner()
            .pairing
            .as_ref()
            .filter(|code| code.deadline > Instant::now())
            .cloned()
    }

    pub fn register(
        &self,
        token: &str,
        model: &str,
        address: Ipv4Addr,
        transport: &str,
        handle: SessionHandle,
    ) -> Result<Option<(String, u64)>> {
        if !valid_token(token) {
            return Ok(None);
        }
        let token = token.to_ascii_uppercase();
        let id = hash(token.as_bytes());
        let mut inner = self.inner();
        let known = inner.saved.devices.contains_key(&id);
        let legacy = inner.saved.settings.legacy_allowed && self.legacy_id.as_ref() == Some(&id);
        let voucher = !known
            && !legacy
            && inner.pairing.as_ref().is_some_and(|pairing| {
                pairing.deadline > Instant::now() && hash(pairing.token.as_bytes()) == id
            });
        if !known && !legacy && !voucher {
            return Ok(None);
        }

        let name = clean(model, 80);
        let name = if name.is_empty() {
            "Android 手机".into()
        } else {
            name
        };
        let device = Device {
            id: id.clone(),
            name: name.clone(),
            address,
            last_seen: Local::now().format("%m-%d %H:%M:%S").to_string(),
            transport: transport.into(),
        };
        let previous = inner.saved.devices.insert(id.clone(), device);
        if let Err(error) = self.persist(&mut inner) {
            match previous {
                Some(device) => {
                    inner.saved.devices.insert(id, device);
                }
                None => {
                    inner.saved.devices.remove(&id);
                }
            }
            return Err(error);
        }
        if voucher {
            inner.pairing = None;
        }
        inner.next_session = inner.next_session.wrapping_add(1);
        let number = inner.next_session;
        if let Some(previous) = inner
            .sessions
            .insert(id.clone(), Session { number, handle })
        {
            previous.handle.shutdown();
        }
        Self::activity(&mut inner, format!("{name}已连接"), false);
        Ok(Some((id, number)))
    }

    pub fn finish(&self, id: &str, number: u64) {
        let mut inner = self.inner();
        if !inner
            .sessions
            .get(id)
            .is_some_and(|session| session.number == number)
        {
            return;
        }
        inner.sessions.remove(id);
        if let Some(device) = inner.saved.devices.get(id) {
            let text = format!("{}已断开连接，等待重连", device.name);
            Self::activity(&mut inner, text, false);
        }
    }

    pub fn disconnect(&self, id: &str) {
        if let Some(session) = self.inner().sessions.get(id) {
            session.handle.shutdown();
        }
    }

    pub fn remove_device(&self, id: &str) {
        let mut inner = self.inner();
        let Some(device) = inner.saved.devices.remove(id) else {
            return;
        };
        let previous_legacy = inner.saved.settings.legacy_allowed;
        if self.legacy_id.as_deref() == Some(id) {
            inner.saved.settings.legacy_allowed = false;
        }
        if self.persist(&mut inner).is_err() {
            inner.saved.devices.insert(id.into(), device);
            inner.saved.settings.legacy_allowed = previous_legacy;
            return;
        }
        if let Some(session) = inner.sessions.remove(id) {
            session.handle.shutdown();
        }
        Self::activity(&mut inner, format!("已移除{}", device.name), false);
    }

    pub fn close_connections(&self) {
        let inner = self.inner();
        for session in inner.sessions.values() {
            session.handle.shutdown();
        }
    }

    pub fn authorized_session(&self, id: &str, number: u64) -> bool {
        self.inner()
            .sessions
            .get(id)
            .is_some_and(|session| session.number == number)
    }

    pub fn intake(&self, peer: &str, number: u64, event: &Incoming) -> Intake {
        let mut inner = self.inner();
        if !inner
            .sessions
            .get(peer)
            .is_some_and(|session| session.number == number)
        {
            return Intake::Revoked;
        }

        let now = Instant::now();
        let key = if let Some(id) = &event.id {
            hash(format!("{peer}\0{}\0{id}", event.package).as_bytes())
        } else {
            hash(
                format!(
                    "{peer}\0{}\0{}\0{}\0{}",
                    event.package, event.time, event.title, event.text
                )
                .as_bytes(),
            )
        };
        while inner
            .recent
            .front()
            .is_some_and(|(_, time)| now.duration_since(*time) > DEDUP_LIFETIME)
            || inner.recent.len() >= 512
        {
            inner.recent.pop_front();
        }
        if (event.id.is_some() || event.time != 0)
            && inner.recent.iter().any(|(seen, _)| *seen == key)
        {
            return Intake::Filtered;
        }
        if event.id.is_some() || event.time != 0 {
            inner.recent.push_back((key, now));
        }

        inner.saved.stats.today();
        inner.saved.stats.received = inner.saved.stats.received.saturating_add(1);
        inner.last_received = time_of_day();
        let allow_by_default = !inner.saved.settings.only_allowed;
        let allowed = inner
            .saved
            .rules
            .entry(event.package.clone())
            .or_insert_with(|| AppRule {
                name: event.app.clone(),
                allowed: allow_by_default,
            })
            .allowed;
        let paused = inner.saved.settings.paused;
        let mut inner_policy = None;
        if !paused && allowed {
            inner_policy = Some(Policy {
                hide_preview: inner.saved.settings.hide_preview,
                sound: inner.saved.settings.sound,
            });
        }
        if inner_policy.is_none() {
            Self::activity(
                &mut inner,
                if paused {
                    "暂停期间收到通知".into()
                } else {
                    format!("已过滤{}的通知", event.app)
                },
                false,
            );
        }
        let _ = self.persist(&mut inner);
        inner_policy.map_or(Intake::Filtered, Intake::Forward)
    }

    pub fn delivered(&self, app: &str, success: bool) {
        let mut inner = self.inner();
        inner.saved.stats.today();
        if success {
            inner.saved.stats.sent = inner.saved.stats.sent.saturating_add(1);
        } else {
            inner.saved.stats.failed = inner.saved.stats.failed.saturating_add(1);
        }
        Self::activity(
            &mut inner,
            format!(
                "{app}{}",
                if success {
                    "通知已推送到系统"
                } else {
                    "通知推送失败"
                }
            ),
            !success,
        );
        let _ = self.persist(&mut inner);
    }

    fn activity(inner: &mut Inner, text: String, failed: bool) {
        inner.activity.push_front(Activity {
            text,
            time: time_of_day(),
            failed,
        });
        inner.activity.truncate(14);
    }
}

pub fn time_of_day() -> String {
    Local::now().format("%H:%M:%S").to_string()
}

pub fn clean(value: &str, max: usize) -> String {
    value
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

pub fn hash(value: &[u8]) -> String {
    hex::encode(Sha256::digest(value))
}

fn valid_token(token: &str) -> bool {
    token.len() == 32 && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub fn valid_package(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 200
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_'))
}

pub fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    let Some(parent) = path.parent() else {
        bail!("文件路径缺少目录");
    };
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(data)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn stream() -> TcpStream {
        let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let _peer = TcpStream::connect(server.local_addr().unwrap()).unwrap();
        server.accept().unwrap().0
    }

    #[test]
    fn pairing_can_only_enrol_until_expiry_and_can_be_revoked() {
        let directory = tempfile::tempdir().unwrap();
        let state = State::load(directory.path().to_owned()).unwrap();
        let initial = state.new_pairing().unwrap();
        state.inner().pairing.as_mut().unwrap().deadline = Instant::now() - Duration::from_secs(1);
        assert!(
            state
                .register(&initial.token, "Fixture", Ipv4Addr::LOCALHOST, "wifi", SessionHandle::Tcp(stream()))
                .unwrap()
                .is_none()
        );

        let fresh = state.new_pairing().unwrap();
        let (id, _) = state
            .register(&fresh.token, "Fixture", Ipv4Addr::LOCALHOST, "wifi", SessionHandle::Tcp(stream()))
            .unwrap()
            .unwrap();
        assert!(state.pairing().is_none());
        let metadata = fs::read_to_string(directory.path().join("desktop.json")).unwrap();
        assert!(!metadata.contains(&fresh.token));

        let reopened = State::load(directory.path().to_owned()).unwrap();
        assert!(
            reopened
                .register(&fresh.token, "Fixture", Ipv4Addr::LOCALHOST, "wifi", SessionHandle::Tcp(stream()))
                .unwrap()
                .is_some()
        );
        reopened.remove_device(&id);
        assert!(
            reopened
                .register(&fresh.token, "Fixture", Ipv4Addr::LOCALHOST, "wifi", SessionHandle::Tcp(stream()))
                .unwrap()
                .is_none()
        );
    }
}
