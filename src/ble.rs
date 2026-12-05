//! BLE central that mirrors the Android GATT peripheral.
//!
//! GATT gives us 20–244 byte messages, so the channel carries length-delimited JSON split into
//! fragments with a nine byte header, keyed by a sequence number and reassembled on arrival.
//! The handshake is plain text and proves knowledge of the pairing token; everything after it is
//! AES-256-GCM, which keeps the payload confidential without relying on BLE link-layer bonding.

use crate::receiver::Channel;
use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit, Payload},
};
use anyhow::{Context, Result, anyhow, bail};
use btleplug::api::{Central, Manager as _, Peripheral as _, ScanFilter, WriteType};
use btleplug::platform::{Manager, Peripheral};
use futures::StreamExt;
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::Sha256;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU16, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

pub const SERVICE: Uuid = Uuid::from_u128(0x6e6f74696c696e6b_0001_000000000000);
pub const RX: Uuid = Uuid::from_u128(0x6e6f74696c696e6b_0002_000000000000);
pub const TX: Uuid = Uuid::from_u128(0x6e6f74696c696e6b_0003_000000000000);
const COMPANY_ID: u16 = 0xFFFF;

const HEADER: usize = 9;
const MAGIC: [u8; 2] = [0xA5, 0xA5];
const VERSION: u8 = 1;
const FLAG_FIRST: u8 = 1;
const FLAG_LAST: u8 = 2;
const MAX_MESSAGE: usize = 64 * 1024;
const DEFAULT_MTU: u16 = 23;
const INFO: &[u8] = b"notifylink-ble-v1";
const AAD: &[u8] = b"notifylink";

/// `id` is hex(SHA-256(token)); the token itself is never stored on the desktop.
pub fn preshared(id: &str) -> Result<[u8; 32]> {
    let bytes = hex::decode(id).context("设备标识不是有效的十六进制")?;
    if bytes.len() != 32 {
        bail!("设备标识长度不正确");
    }
    let mut psk = [0u8; 32];
    psk.copy_from_slice(&bytes);
    Ok(psk)
}

fn hkdf(key: &[u8; 32], salt: &[u8]) -> [u8; 32] {
    let hk = Hkdf::<Sha256>::new(Some(salt), key);
    let mut out = [0u8; 32];
    hk.expand(INFO, &mut out).expect("32 bytes is a valid HKDF length");
    out
}

fn proof(key: &[u8; 32], label: &str) -> String {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(label.as_bytes());
    hex::encode_upper(&mac.finalize().into_bytes()[..8])
}

fn nonce(counter: u32, prefix: &[u8; 4]) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[..4].copy_from_slice(prefix);
    out[4..8].copy_from_slice(&counter.to_be_bytes());
    out
}

struct Sealer {
    cipher: Aes256Gcm,
    prefix: [u8; 4],
    counter: u32,
}

impl Sealer {
    fn new(key: &[u8; 32], prefix: [u8; 4]) -> Self {
        Self {
            cipher: Aes256Gcm::new_from_slice(key).expect("32 byte key"),
            prefix,
            counter: 0,
        }
    }

    fn seal(&mut self, plain: &[u8]) -> Vec<u8> {
        let value = nonce(self.counter, &self.prefix);
        self.counter = self.counter.wrapping_add(1);
        self.cipher
            .encrypt(Nonce::from_slice(&value), Payload { msg: plain, aad: AAD })
            .expect("AES-GCM encryption only fails on absurd input lengths")
    }
}

struct Opener {
    cipher: Aes256Gcm,
    prefix: [u8; 4],
    counter: u32,
}

impl Opener {
    fn new(key: &[u8; 32], prefix: [u8; 4]) -> Self {
        Self {
            cipher: Aes256Gcm::new_from_slice(key).expect("32 byte key"),
            prefix,
            counter: 0,
        }
    }

    fn open(&mut self, sealed: &[u8]) -> Option<Vec<u8>> {
        let value = nonce(self.counter, &self.prefix);
        self.counter = self.counter.wrapping_add(1);
        self.cipher
            .decrypt(Nonce::from_slice(&value), Payload { msg: sealed, aad: AAD })
            .ok()
    }
}

fn fragments(sequence: u8, payload: &[u8], mtu: u16) -> Vec<Vec<u8>> {
    let capacity = (mtu as usize).saturating_sub(3).saturating_sub(HEADER).max(4);
    let total = payload.len().div_ceil(capacity).max(1);
    let mut out = Vec::with_capacity(total);
    for index in 0..total {
        let offset = index * capacity;
        let length = capacity.min(payload.len() - offset);
        let flags = (if index == 0 { FLAG_FIRST } else { 0 })
            | (if index == total - 1 { FLAG_LAST } else { 0 });
        let mut frame = Vec::with_capacity(HEADER + length);
        frame.extend_from_slice(&MAGIC);
        frame.push(VERSION);
        frame.push(flags);
        frame.push(sequence);
        frame.push(index as u8);
        frame.extend_from_slice(&(total as u16).to_le_bytes());
        frame.push(length as u8);
        frame.extend_from_slice(&payload[offset..offset + length]);
        out.push(frame);
    }
    out
}

#[derive(Default)]
struct Assembler {
    buffer: Vec<u8>,
    sequence: Option<u8>,
    total: usize,
    next: usize,
}

impl Assembler {
    fn offer(&mut self, value: &[u8]) -> Option<Vec<u8>> {
        if value.len() < HEADER || value[0..2] != MAGIC || value[2] != VERSION {
            return None;
        }
        let flags = value[3];
        let sequence = value[4];
        let index = value[5] as usize;
        let total = u16::from_le_bytes([value[6], value[7]]) as usize;
        let length = value[8] as usize;
        if total == 0 || index >= total || HEADER + length > value.len() {
            return None;
        }
        if index == 0 || flags & FLAG_FIRST != 0 {
            self.buffer.clear();
            self.sequence = Some(sequence);
            self.total = total;
            self.next = 0;
        }
        if self.sequence != Some(sequence) || self.next != index {
            self.buffer.clear();
            self.sequence = None;
            return None;
        }
        self.buffer.extend_from_slice(&value[HEADER..HEADER + length]);
        self.next += 1;
        if self.buffer.len() > MAX_MESSAGE {
            self.buffer.clear();
            self.sequence = None;
            return None;
        }
        if flags & FLAG_LAST != 0 && index == total - 1 {
            self.sequence = None;
            return Some(std::mem::take(&mut self.buffer));
        }
        None
    }
}

/// The phone half of the transport: messages in, messages out.
pub struct BleLink {
    outbound: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    inbound: Receiver<Vec<u8>>,
    stop: Arc<AtomicBool>,
    sealer: Sealer,
    sequence: u8,
    mtu: Arc<AtomicU16>,
}

impl BleLink {
    fn publish(&mut self, message: &[u8]) -> Result<()> {
        let sealed = self.sealer.seal(message);
        let mtu = self.mtu.load(Ordering::Relaxed);
        for frame in fragments(self.sequence, &sealed, mtu) {
            self.outbound
                .send(frame)
                .map_err(|_| anyhow!("蓝牙连接已断开"))?;
        }
        self.sequence = self.sequence.wrapping_add(1);
        Ok(())
    }
}

impl Channel for BleLink {
    fn send(&mut self, frame: &Value) -> Result<()> {
        let bytes = serde_json::to_vec(frame)?;
        if bytes.len() > MAX_MESSAGE {
            bail!("消息超过蓝牙限制");
        }
        self.publish(&bytes)
    }

    fn recv(&mut self) -> Result<Option<Value>> {
        match self.inbound.recv_timeout(Duration::from_secs(14)) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => bail!("手机没有响应蓝牙消息"),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Ok(None),
        }
    }

    fn timeout(&mut self, _: Option<Duration>) -> Result<()> {
        // Fixed timeouts inside recv(); GATT writes have their own Windows-level timeout.
        Ok(())
    }
}

impl Drop for BleLink {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Scans for the advertised fingerprint and completes the handshake before returning.
pub fn connect(id: &str, deadline: Duration, stop: Arc<AtomicBool>) -> Result<BleLink> {
    let psk = preshared(id)?;
    let (out_tx, out_rx) = tokio::sync::mpsc::unbounded_channel();
    let (in_tx, in_rx) = channel();
    let (ready_tx, ready_rx) = channel();
    let worker_stop = stop.clone();

    thread::Builder::new()
        .name("notifylink-ble".into())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build();
            let result = match runtime {
                Ok(runtime) => runtime.block_on(session(psk, out_rx, in_tx, worker_stop, ready_tx.clone())),
                Err(error) => Err(anyhow!(error)),
            };
            if let Err(error) = result {
                let _ = ready_tx.send(Err(anyhow!("{error:#}")));
            }
        })?;

    let (key, tx_prefix, mtu) = match ready_rx.recv_timeout(deadline) {
        Ok(Ok((key, tx_prefix, mtu))) => (key, tx_prefix, mtu),
        Ok(Err(error)) => return Err(error),
        Err(_) => bail!("没有扫描到这台手机的蓝牙广播"),
    };

    Ok(BleLink {
        outbound: out_tx,
        inbound: in_rx,
        stop,
        sealer: Sealer::new(&key, tx_prefix),
        sequence: 0,
        mtu,
    })
}

type Handshake = ([u8; 32], [u8; 4], Arc<AtomicU16>);

async fn session(
    psk: [u8; 32],
    mut outbound: tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>,
    inbound: Sender<Vec<u8>>,
    stop: Arc<AtomicBool>,
    ready: Sender<Result<Handshake>>,
) -> Result<()> {
    let peripheral = find(&psk).await?;
    peripheral.connect().await.context("无法连接手机蓝牙")?;
    peripheral
        .discover_services()
        .await
        .context("无法读取手机的蓝牙服务")?;

    let characteristics = peripheral.characteristics();
    let tx = characteristics
        .iter()
        .find(|c| c.uuid == TX)
        .context("手机没有提供 NotifyLink 通知特征")?
        .clone();
    let rx = characteristics
        .iter()
        .find(|c| c.uuid == RX)
        .context("手机没有提供 NotifyLink 写入特征")?
        .clone();
    peripheral.subscribe(&tx).await.context("无法订阅蓝牙通知")?;
    let mut notifications = peripheral.notifications().await.context("无法监听蓝牙通知")?;

    let mut pc_nonce = [0u8; 8];
    getrandom::fill(&mut pc_nonce).context("无法生成蓝牙随机数")?;
    let pc_nonce = hex::encode_upper(pc_nonce);
    let hello = json!({
        "t": "hello", "v": 1, "n": pc_nonce,
        "m": proof(&psk, &format!("hello|{pc_nonce}")),
    });
    write_message(&peripheral, &rx, &hello, DEFAULT_MTU).await?;

    // The plain-text handshake reply carries the phone nonce, its model name and its MTU.
    let reply = wait_ready(&mut notifications, &mut outbound).await?;
    let phone_nonce = reply["n"].as_str().unwrap_or_default().to_owned();
    if phone_nonce.len() != 16 {
        bail!("手机返回的蓝牙握手无效");
    }
    if proof(&psk, &format!("ready|{pc_nonce}|{phone_nonce}")) != reply["m"].as_str().unwrap_or_default() {
        let _ = peripheral.disconnect().await;
        bail!("配对码不正确，手机拒绝了蓝牙连接");
    }
    let mtu = reply["mtu"].as_u64().unwrap_or(DEFAULT_MTU as u64).clamp(23, 517) as u16;

    let key = hkdf(&psk, format!("{pc_nonce}{phone_nonce}").as_bytes());
    let tx_prefix: [u8; 4] = key[..4].try_into().expect("four bytes");
    let rx_prefix: [u8; 4] = key[4..8].try_into().expect("four bytes");
    let mtu = Arc::new(AtomicU16::new(mtu));
    if ready.send(Ok((key, tx_prefix, mtu.clone()))).is_err() {
        let _ = peripheral.disconnect().await;
        return Ok(());
    }

    let mut opener = Opener::new(&key, rx_prefix);
    let mut assembler = Assembler::default();

    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        tokio::select! {
            Some(frame) = outbound.recv() => {
                if let Err(error) = peripheral.write(&rx, &frame, WriteType::WithResponse).await {
                    let _ = inbound.send(Vec::new());
                    let _ = peripheral.disconnect().await;
                    return Err(anyhow!(error)).context("蓝牙写入失败");
                }
            }
            Some(notification) = notifications.next() => {
                if notification.uuid != tx.uuid {
                    continue;
                }
                let Some(message) = assembler.offer(&notification.value) else {
                    continue;
                };
                if let Some(plain) = opener.open(&message) {
                    // The phone announces a larger ATT MTU once the link negotiates one.
                    if plain.starts_with(b"{\"type\":\"mtu\"") {
                        if let Ok(value) = serde_json::from_slice::<Value>(&plain) {
                            if let Some(size) = value["value"].as_u64() {
                                mtu.store((size as u16).clamp(23, 517), Ordering::Relaxed);
                            }
                        }
                        continue;
                    }
                    if inbound.send(plain).is_err() {
                        break;
                    }
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(500)) => {}
            else => break,
        }
    }
    let _ = peripheral.disconnect().await;
    Ok(())
}

async fn wait_ready(
    notifications: &mut (impl futures::Stream<Item = btleplug::api::ValueNotification> + Unpin),
    outbound: &mut tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>,
) -> Result<Value> {
    let mut assembler = Assembler::default();
    let deadline = tokio::time::sleep(Duration::from_secs(20));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            _ = &mut deadline => bail!("手机没有在 20 秒内完成蓝牙握手"),
            Some(_) = outbound.recv() => {
                // Frames queued before the handshake finished are dropped.
            }
            Some(notification) = notifications.next() => {
                let Some(message) = assembler.offer(&notification.value) else {
                    continue;
                };
                let value: Value = serde_json::from_slice(&message)?;
                if value["t"] == "ready" {
                    return Ok(value);
                }
            }
            else => bail!("手机断开了蓝牙连接"),
        }
    }
}

async fn write_message(
    peripheral: &Peripheral,
    characteristic: &btleplug::api::Characteristic,
    value: &Value,
    mtu: u16,
) -> Result<()> {
    let payload = serde_json::to_vec(value)?;
    for frame in fragments(0, &payload, mtu) {
        peripheral
            .write(characteristic, &frame, WriteType::WithResponse)
            .await
            .context("无法写入蓝牙特征")?;
    }
    Ok(())
}

async fn find(psk: &[u8; 32]) -> Result<Peripheral> {
    let manager = Manager::new().await.context("无法初始化蓝牙")?;
    let adapters = manager.adapters().await.context("无法读取蓝牙适配器")?;
    let central = adapters
        .into_iter()
        .next()
        .context("这台电脑没有可用的蓝牙适配器")?;
    central
        .start_scan(ScanFilter { services: vec![SERVICE] })
        .await
        .context("无法开始扫描蓝牙设备")?;

    let fingerprint = &psk[..4];
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(45) {
        for peripheral in central.peripherals().await.unwrap_or_default() {
            let Ok(Some(properties)) = peripheral.properties().await else {
                continue;
            };
            if !properties.services.contains(&SERVICE) {
                continue;
            }
            let matches = properties
                .manufacturer_data
                .get(&COMPANY_ID)
                .is_some_and(|data| data.len() >= 4 && data[..4] == *fingerprint);
            if matches {
                let _ = central.stop_scan().await;
                return Ok(peripheral);
            }
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    let _ = central.stop_scan().await;
    bail!("没有扫描到这台手机的蓝牙广播。请确认手机端已打开蓝牙并在等待连接")
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::Digest;

    #[test]
    fn fragments_round_trip_at_the_default_mtu() {
        let payload = vec![7u8; 500];
        let frames = fragments(3, &payload, DEFAULT_MTU);
        assert!(frames.len() > 1);
        assert!(frames.iter().all(|frame| frame.len() <= DEFAULT_MTU as usize - 3));

        let mut assembler = Assembler::default();
        let mut restored = None;
        for frame in frames {
            restored = assembler.offer(&frame).or(restored);
        }
        assert_eq!(restored.unwrap(), payload);
    }

    #[test]
    fn a_missing_fragment_drops_the_message_instead_of_splicing() {
        let payload = vec![1u8; 200];
        let frames = fragments(9, &payload, DEFAULT_MTU);
        let mut assembler = Assembler::default();
        assert!(assembler.offer(&frames[0]).is_none());
        assert!(assembler.offer(&frames[2]).is_none());
        assert!(assembler.offer(&frames[0]).is_none());
        let mut restored = None;
        for frame in &frames[1..] {
            restored = assembler.offer(frame).or(restored);
        }
        assert_eq!(restored.unwrap(), payload);
    }

    #[test]
    fn preshared_matches_the_phone_hash() {
        let token = b"00112233445566778899AABBCCDDEEFF";
        let id = hex::encode(Sha256::digest(token));
        assert_eq!(preshared(&id).unwrap()[..], Sha256::digest(token)[..]);
    }

    /// Byte-for-byte agreement with the Android implementation and the reference vector.
    #[test]
    fn matches_the_shared_test_vector() {
        let token = b"00112233445566778899AABBCCDDEEFF";
        let id = hex::encode_upper(Sha256::digest(token));
        assert_eq!(id, "20AFF5A341131D58C07A76E062D895E0968727664B8769B79B5BE4C7B80F5FF7");
        let psk = preshared(&id).unwrap();
        assert_eq!(hex::encode_upper(psk), id);

        let key = hkdf(&psk, b"112233445566778899AABBCCDDEEFF00");
        assert_eq!(
            hex::encode_upper(key),
            "E8F379DEDF632B5C98576101701C0634333545C9E5A3799A5BB5E98CF69B55E6"
        );
        assert_eq!(proof(&psk, "hello|1122334455667788"), "C3E305D3CCF8A4FD");
        assert_eq!(
            proof(&psk, "ready|1122334455667788|99AABBCCDDEEFF00"),
            "239E45F324380FD9"
        );

        let mut sealer = Sealer::new(&key, key[..4].try_into().unwrap());
        assert_eq!(&key[..4], &[0xE8, 0xF3, 0x79, 0xDE]);
        sealer.counter = 5;
        let sealed = sealer.seal(b"{\"type\":\"ping\"}");
        assert_eq!(
            hex::encode_upper(&sealed),
            "D5B2506AEC465FAD8725B471143CBA933A5C7754192BCCEA0744869FBFBE5B"
        );
    }

    #[test]
    fn sealing_and_opening_uses_mirrored_prefixes() {
        let key = [9u8; 32];
        let mut sealer = Sealer::new(&key, [1, 2, 3, 4]);
        let mut opener = Opener::new(&key, [1, 2, 3, 4]);
        let sealed = sealer.seal(b"hello");
        assert_eq!(opener.open(&sealed).unwrap(), b"hello");
        assert!(opener.open(&sealed).is_none());
    }
}
