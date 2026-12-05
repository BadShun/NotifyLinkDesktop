#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod autostart;
mod ble;
mod notifier;
mod receiver;
mod state;
mod tray;
mod ui;

use anyhow::{Context, Result};
use clap::Parser;
use receiver::{Identity, Receiver};
use state::State;
use std::{
    fs::{self, OpenOptions},
    net::Ipv4Addr,
    path::PathBuf,
    sync::Arc,
    thread,
};

#[derive(Parser)]
#[command(version, about = "NotifyLink 桌面端")]
struct Arguments {
    /// IPv4 interface used for the TCP listener and LAN discovery
    #[arg(long, default_value = "0.0.0.0")]
    bind: Ipv4Addr,

    /// Override the saved TCP port for this launch
    #[arg(long)]
    port: Option<u16>,

    /// Directory for settings, the pairing identity, and notification icons
    #[arg(long)]
    config_dir: Option<PathBuf>,

    /// Start a paired installation in the system tray
    #[arg(long, conflicts_with = "headless")]
    background: bool,

    /// Run the Rust receiver without opening a window or tray
    #[arg(long)]
    headless: bool,
}

fn main() -> Result<()> {
    let args = Arguments::parse();
    let directory = match args.config_dir {
        Some(directory) => directory,
        None => {
            let variable = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
            PathBuf::from(
                std::env::var_os(variable).context("找不到用户目录，请使用 --config-dir")?,
            )
            .join(".notifylink")
        }
    };
    create_directory(&directory)?;
    let directory = fs::canonicalize(directory)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(directory.join("desktop.lock"))?;
    fs2::FileExt::try_lock_exclusive(&lock)
        .context("该配置目录已有一个 NotifyLink Desktop 实例在运行")?;

    let state = State::load(directory.clone())?;
    let identity = Arc::new(Identity::load(&directory)?);
    let port = args.port.unwrap_or_else(|| state.configured_port());
    if args.headless {
        let _receiver = Receiver::start(state.clone(), &identity, args.bind, port)?;
        let snapshot = state.snapshot();
        println!(
            "NotifyLink Desktop 正在监听 {}:{}",
            args.bind,
            snapshot.port.unwrap_or(port)
        );
        let pairing = state.new_pairing()?;
        println!("五分钟内可配对一台新手机。配对码：");
        println!("{}-{}", identity.fingerprint, pairing.token);
        loop {
            thread::park();
        }
    } else {
        ui::run(state, identity, args.bind, port, args.background)
            .map_err(|error| anyhow::anyhow!(error))?;
    }
    Ok(())
}

fn create_directory(path: &std::path::Path) -> Result<()> {
    let mut directory = fs::DirBuilder::new();
    directory.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        directory.mode(0o700);
    }
    directory
        .create(path)
        .with_context(|| format!("无法创建桌面配置目录 {}", path.display()))
}
