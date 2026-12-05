use crate::{
    notifier::{self, Job},
    state::{Incoming, Intake, SessionHandle, State, atomic_write, clean, hash, valid_package},
};
use anyhow::{Context, Result, bail};
use base64::{Engine, engine::general_purpose::STANDARD};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use serde::Deserialize;
use serde_json::{Value, json};
use socket2::{SockRef, TcpKeepalive};
use std::{
    fs,
    io::{self, BufRead, BufReader, Cursor, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::SyncSender,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

const DISCOVERY_PORT: u16 = 8765;
const MAX_FRAME: usize = 32 * 1024;
const MAX_ICON: usize = 20 * 1024;
const MAX_CONNECTIONS: usize = 16;
const HANDSHAKE: Duration = Duration::from_secs(30);
const ICON_TIMEOUT: Duration = Duration::from_secs(10);

pub struct Identity {
    pub fingerprint: String,
    config: Arc<ServerConfig>,
}

impl Identity {
    pub fn load(directory: &Path) -> Result<Self> {
        let certificate = directory.join("certificate.pem");
        let private_key = directory.join("private-key.pem");
        match (certificate.exists(), private_key.exists()) {
            (false, false) => {
                let generated = rcgen::generate_simple_self_signed(vec!["NotifyLink".into()])?;
                atomic_write(
                    &private_key,
                    generated.signing_key.serialize_pem().as_bytes(),
                )?;
                atomic_write(&certificate, generated.cert.pem().as_bytes())?;
            }
            (true, true) => {}
            _ => bail!("桌面身份文件不完整，请检查 certificate.pem 和 private-key.pem"),
        }

        let certificates: Vec<_> = rustls_pemfile::certs(&mut Cursor::new(fs::read(&certificate)?))
            .collect::<io::Result<_>>()?;
        let leaf = certificates.first().context("证书文件没有证书")?;
        let fingerprint = hash(leaf.as_ref()).to_ascii_uppercase();
        let key = rustls_pemfile::private_key(&mut Cursor::new(fs::read(&private_key)?))?
            .context("找不到桌面端私钥")?;
        let config =
            ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()?
                .with_no_client_auth()
                .with_single_cert(certificates, key)?;
        Ok(Self {
            fingerprint,
            config: Arc::new(config),
        })
    }
}

pub struct Receiver {
    state: Arc<State>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    context: Arc<PeerContext>,
    clients: Arc<AtomicUsize>,
}

impl Receiver {
    pub fn start(
        state: Arc<State>,
        identity: &Identity,
        bind: Ipv4Addr,
        port: u16,
    ) -> Result<Self> {
        let result = Self::open(state.clone(), identity, bind, port);
        if let Err(error) = &result {
            state.listen_status(None, Some(format!("{error:#}")));
        }
        result
    }

    fn open(state: Arc<State>, identity: &Identity, bind: Ipv4Addr, port: u16) -> Result<Self> {
        let listener =
            TcpListener::bind((bind, port)).with_context(|| format!("无法监听 {bind}:{port}"))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let discovery = match UdpSocket::bind((bind, DISCOVERY_PORT)).and_then(|socket| {
            socket.set_nonblocking(true)?;
            Ok(socket)
        }) {
            Ok(socket) => Some(socket),
            Err(error) => {
                eprintln!("设备发现不可用，可在手机上手动连接：{error}");
                None
            }
        };
        let icon_directory = state.directory.join("icons");
        let icons = match fs::create_dir_all(&icon_directory) {
            Ok(()) => Some(icon_directory),
            Err(error) => {
                eprintln!("应用图标缓存不可用：{error}");
                None
            }
        };
        let loop_state = state.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let loop_stop = stop.clone();
        let tls = identity.config.clone();
        let send = notifier::start(state.clone());
        let clients = Arc::new(AtomicUsize::new(0));
        let context = Arc::new(PeerContext {
            tls,
            state: loop_state.clone(),
            stop: loop_stop.clone(),
            icons,
            send,
        });
        let loop_context = context.clone();
        let loop_clients = clients.clone();
        let thread = thread::Builder::new()
            .name("notifylink-lan".into())
            .spawn(move || {
                while !loop_stop.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((socket, SocketAddr::V4(address))) => {
                            if loop_clients.load(Ordering::Relaxed) < MAX_CONNECTIONS {
                                loop_clients.fetch_add(1, Ordering::Relaxed);
                                let permit = Permit(loop_clients.clone());
                                let context = loop_context.clone();
                                let _ = thread::Builder::new()
                                    .name("notifylink-phone".into())
                                    .spawn(move || {
                                        let _permit = permit;
                                        let _ = context.serve_tcp(socket, *address.ip());
                                    });
                            }
                        }
                        Ok(_) => {}
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                        Err(error) => {
                            loop_state.listen_status(None, Some(format!("监听中断：{error}")));
                            break;
                        }
                    }
                    if let Some(socket) = &discovery {
                        answer_discovery(socket, &loop_state, port);
                    }
                    thread::sleep(Duration::from_millis(32));
                }
            })?;
        state.listen_status(Some(port), None);
        Ok(Self {
            state,
            stop,
            thread: Some(thread),
            context,
            clients,
        })
    }

    /// Runs the JSON protocol over an already authenticated BLE link.
    pub fn attach_ble(&self, link: crate::ble::BleLink, flag: Arc<AtomicBool>) -> Result<()> {
        if self.clients.load(Ordering::Relaxed) >= MAX_CONNECTIONS {
            bail!("连接数已满");
        }
        self.clients.fetch_add(1, Ordering::Relaxed);
        let permit = Permit(self.clients.clone());
        let context = self.context.clone();
        thread::Builder::new()
            .name("notifylink-ble-session".into())
            .spawn(move || {
                let _permit = permit;
                let _ = context.serve(
                    Box::new(link),
                    Ipv4Addr::UNSPECIFIED,
                    "ble",
                    SessionHandle::Ble(flag),
                );
            })?;
        Ok(())
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.state.close_connections();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Permit(Arc<AtomicUsize>);

impl Drop for Permit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

fn answer_discovery(socket: &UdpSocket, state: &State, port: u16) {
    let mut buffer = [0; 256];
    let Ok((size, origin)) = socket.recv_from(&mut buffer) else {
        return;
    };
    let Ok(query) = std::str::from_utf8(&buffer[..size]) else {
        return;
    };
    let Some(nonce) = query.strip_prefix("NotifyLink/1 ") else {
        return;
    };
    if nonce.len() != 36
        || !nonce
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
    {
        return;
    }
    let announcement = json!({"version":1,"nonce":nonce,"name":state.name(),"port":port});
    let _ = socket.send_to(announcement.to_string().as_bytes(), origin);
}

/// The transport below the JSON line protocol: TLS over TCP, or the BLE channel.
pub trait Channel {
    fn recv(&mut self) -> Result<Option<Value>>;

    fn send(&mut self, frame: &Value) -> Result<()>;

    fn timeout(&mut self, duration: Option<Duration>) -> Result<()>;
}

struct TlsChannel {
    io: BufReader<StreamOwned<ServerConnection, TcpStream>>,
}

impl Channel for TlsChannel {
    fn recv(&mut self) -> Result<Option<Value>> {
        read_frame(&mut self.io)
    }

    fn send(&mut self, frame: &Value) -> Result<()> {
        send_frame(&mut self.io, frame)
    }

    fn timeout(&mut self, duration: Option<Duration>) -> Result<()> {
        self.io.get_ref().sock.set_read_timeout(duration)?;
        Ok(())
    }
}

type Stream = BufReader<StreamOwned<ServerConnection, TcpStream>>;

struct PeerContext {
    tls: Arc<ServerConfig>,
    state: Arc<State>,
    stop: Arc<AtomicBool>,
    icons: Option<PathBuf>,
    send: SyncSender<Job>,
}

impl PeerContext {
    fn serve_tcp(&self, socket: TcpStream, address: Ipv4Addr) -> Result<()> {
        // Winsock accepts sockets in the listener's mode; TLS uses blocking I/O.
        socket.set_nonblocking(false)?;
        socket.set_read_timeout(Some(HANDSHAKE))?;
        socket.set_write_timeout(Some(Duration::from_secs(5)))?;
        let socket_ref = SockRef::from(&socket);
        let _ = socket_ref.set_keepalive(true);
        let keepalive = TcpKeepalive::new()
            .with_time(Duration::from_secs(120))
            .with_interval(Duration::from_secs(15));
        let _ = socket_ref.set_tcp_keepalive(&keepalive);
        let control = socket.try_clone()?;
        let session = ServerConnection::new(self.tls.clone())?;
        let io = TlsChannel {
            io: BufReader::new(StreamOwned::new(session, socket)),
        };
        self.serve(Box::new(io), address, "wifi", SessionHandle::Tcp(control))
    }

    fn serve(
        &self,
        mut channel: Box<dyn Channel>,
        address: Ipv4Addr,
        transport: &str,
        handle: SessionHandle,
    ) -> Result<()> {
        channel.timeout(Some(HANDSHAKE))?;
        let Some(hello) = channel.recv()? else {
            return Ok(());
        };
        if hello["type"] != "hello" || hello["version"] != 1 || self.stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let token = hello["token"].as_str().unwrap_or("");
        let phone = hello["phone"].as_str().unwrap_or("");
        let Some((id, number)) = self.state.register(token, phone, address, transport, handle)?
        else {
            return channel.send(&json!({"type":"error"}));
        };
        let session = ActiveSession {
            state: &self.state,
            id,
            number,
        };
        if self.stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let icons = self
            .icons
            .as_deref()
            .filter(|_| hello["icon_cache"] == true);
        let mut ready = json!({"type":"ready","name":self.state.name()});
        if icons.is_some() {
            ready["icon_cache"] = true.into();
        }
        channel.send(&ready)?;
        channel.timeout(None)?;

        while let Some(frame) = channel.recv()? {
            if self.stop.load(Ordering::Relaxed)
                || !self.state.authorized_session(&session.id, session.number)
            {
                return Ok(());
            }
            match frame["type"].as_str() {
                Some("ping") => channel.send(&json!({"type":"pong"}))?,
                Some("notification") => {
                    let event = serde_json::from_value::<WireNotification>(frame)?.into_event()?;
                    let (incoming, icon_id) = event;
                    match self.state.intake(&session.id, session.number, &incoming) {
                        Intake::Revoked => return Ok(()),
                        Intake::Filtered => {}
                        Intake::Forward(policy) => {
                            let icon = match (icons, icon_id.as_deref()) {
                                (Some(directory), Some(id)) => {
                                    fetch_icon(&mut *channel, directory, id)
                                }
                                _ => Ok(None),
                            };
                            let (icon, error) = match icon {
                                Ok(icon) => (icon, None),
                                Err(error) => (None, Some(error)),
                            };
                            if !self.state.authorized_session(&session.id, session.number) {
                                return Ok(());
                            }
                            if let Err(error) = self.send.try_send(Job {
                                event: incoming,
                                policy,
                                icon,
                            }) {
                                let job = match error {
                                    std::sync::mpsc::TrySendError::Full(job)
                                    | std::sync::mpsc::TrySendError::Disconnected(job) => job,
                                };
                                self.state.delivered(&job.event.app, false);
                            }
                            if let Some(error) = error {
                                return Err(error);
                            }
                        }
                    }
                    channel.send(&json!({"type":"ack"}))?;
                }
                _ => return Ok(()),
            }
        }
        Ok(())
    }
}

struct ActiveSession<'a> {
    state: &'a State,
    id: String,
    number: u64,
}

impl Drop for ActiveSession<'_> {
    fn drop(&mut self) {
        self.state.finish(&self.id, self.number);
    }
}

#[derive(Deserialize)]
struct WireNotification {
    package: String,
    #[serde(default, alias = "app_name")]
    app: String,
    #[serde(default)]
    title: String,
    #[serde(default, alias = "content")]
    text: String,
    #[serde(default, alias = "timestamp")]
    time: i64,
    #[serde(default)]
    notification_id: Option<String>,
    #[serde(default)]
    icon_id: Option<String>,
}

impl WireNotification {
    fn into_event(self) -> Result<(Incoming, Option<String>)> {
        if !valid_package(&self.package) {
            bail!("无效的通知应用包名");
        }
        let app = clean(&self.app, 100).replace('\n', " ");
        let app = if app.is_empty() {
            self.package.clone()
        } else {
            app
        };
        Ok((
            Incoming {
                package: self.package,
                app,
                title: clean(&self.title, 160).replace('\n', " "),
                text: clean(&self.text, 2000),
                time: self.time,
                id: self
                    .notification_id
                    .map(|id| clean(&id, 200))
                    .filter(|id| !id.is_empty()),
            },
            self.icon_id.filter(|id| valid_icon_id(id)),
        ))
    }
}

fn read_frame<R: BufRead>(io: &mut R) -> Result<Option<Value>> {
    let mut frame = Vec::new();
    let count = io
        .take((MAX_FRAME + 1) as u64)
        .read_until(b'\n', &mut frame)?;
    if count == 0 {
        return Ok(None);
    }
    if count > MAX_FRAME || frame.last() != Some(&b'\n') {
        bail!("消息超过限制或不完整");
    }
    let value: Value = serde_json::from_slice(&frame)?;
    if !value.is_object() {
        bail!("无效的通知协议消息");
    }
    Ok(Some(value))
}

fn send_frame(io: &mut Stream, frame: &Value) -> Result<()> {
    let stream = io.get_mut();
    serde_json::to_writer(&mut *stream, frame)?;
    stream.write_all(b"\n")?;
    stream.flush()?;
    Ok(())
}

fn valid_icon_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn fetch_icon(io: &mut dyn Channel, directory: &Path, id: &str) -> Result<Option<PathBuf>> {
    let path = directory.join(format!("{id}.png"));
    if path
        .metadata()
        .is_ok_and(|info| info.is_file() && (45..=MAX_ICON as u64).contains(&info.len()))
    {
        return Ok(Some(path));
    }

    io.timeout(Some(ICON_TIMEOUT))?;
    let reply = (|| {
        io.send(&json!({"type":"icon_request","icon_id":id}))?;
        io.recv()
    })();
    io.timeout(None)?;
    let Some(reply) = reply? else {
        return Ok(None);
    };
    if reply["type"] != "app_icon" || reply["icon_id"] != id {
        return Ok(None);
    }
    let Some(text) = reply["png"].as_str() else {
        return Ok(None);
    };
    if text.len() > MAX_ICON.div_ceil(3) * 4 {
        return Ok(None);
    }
    let Ok(png) = STANDARD.decode(text) else {
        return Ok(None);
    };
    if !is_valid_icon(id, &png) {
        return Ok(None);
    }
    Ok(atomic_write(&path, &png).ok().map(|()| path))
}

fn is_valid_icon(id: &str, png: &[u8]) -> bool {
    png.len() <= MAX_ICON
        && png.starts_with(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x40\x00\x00\x00\x40")
        && png.ends_with(b"\x00\x00\x00\x00IEND\xaeB\x60\x82")
        && hash(png) == id
        && image::load_from_memory_with_format(png, image::ImageFormat::Png).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::{ClientConfig, ClientConnection, RootCertStore, pki_types::ServerName};

    #[test]
    fn nonblocking_accepted_socket_waits_for_pairing_and_heartbeat() {
        let directory = tempfile::tempdir().unwrap();
        let identity = Identity::load(directory.path()).unwrap();
        let state = State::load(directory.path().to_owned()).unwrap();
        let pairing = state.new_pairing().unwrap();
        let (send, _receive) = std::sync::mpsc::sync_channel(1);
        let context = PeerContext {
            tls: identity.config,
            state,
            stop: Arc::new(AtomicBool::new(false)),
            icons: None,
            send,
        };

        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let (socket, _) = listener.accept().unwrap();
        // Simulate the nonblocking mode inherited from a Winsock listener.
        socket.set_nonblocking(true).unwrap();
        let server = thread::spawn(move || context.serve_tcp(socket, Ipv4Addr::LOCALHOST));

        let mut roots = RootCertStore::empty();
        let certificate = fs::read(directory.path().join("certificate.pem")).unwrap();
        roots
            .add(
                rustls_pemfile::certs(&mut Cursor::new(certificate))
                    .next()
                    .unwrap()
                    .unwrap(),
            )
            .unwrap();
        let config =
            ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_root_certificates(roots)
                .with_no_client_auth();
        let session = ClientConnection::new(
            Arc::new(config),
            ServerName::try_from("NotifyLink").unwrap(),
        )
        .unwrap();
        let mut client = BufReader::new(StreamOwned::new(session, client));

        thread::sleep(Duration::from_millis(100));
        writeln!(
            client.get_mut(),
            "{}",
            json!({"type":"hello","version":1,"token":pairing.token})
        )
        .unwrap();
        client.get_mut().flush().unwrap();
        assert_eq!(read_frame(&mut client).unwrap().unwrap()["type"], "ready");

        thread::sleep(Duration::from_millis(100));
        client
            .get_mut()
            .write_all(b"{\"type\":\"ping\"}\n")
            .unwrap();
        client.get_mut().flush().unwrap();
        assert_eq!(
            read_frame(&mut client).unwrap(),
            Some(json!({"type":"pong"}))
        );
        client.get_mut().conn.send_close_notify();
        client.get_mut().flush().unwrap();
        server.join().unwrap().unwrap();
    }

    #[test]
    fn bounded_frames_reject_missing_delimiter() {
        let oversized = vec![b'x'; MAX_FRAME * 2];
        assert!(read_frame(&mut Cursor::new(oversized)).is_err());
        assert!(read_frame(&mut Cursor::new(b"{}")).is_err());
        assert!(read_frame(&mut Cursor::new(b"{}\n")).unwrap().is_some());
    }

    #[test]
    fn accepts_android_and_reference_notification_names() {
        let old = json!({"package":"com.tencent.mobileqq","app":"QQ","text":"hello","time":123});
        let new = json!({"package":"com.tencent.mobileqq","app_name":"QQ","content":"hello","timestamp":123});
        for wire in [old, new] {
            let (event, _) = serde_json::from_value::<WireNotification>(wire)
                .unwrap()
                .into_event()
                .unwrap();
            assert_eq!(
                (event.app.as_str(), event.text.as_str(), event.time),
                ("QQ", "hello", 123)
            );
        }
    }
}
