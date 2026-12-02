use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::state::atomic_write;

#[cfg(target_os = "linux")]
fn location() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(config.join("autostart/notifylink-desktop.desktop"))
}

#[cfg(target_os = "macos")]
fn location() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("HOME")?)
            .join("Library/LaunchAgents/io.notifylink.desktop.plist"),
    )
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn enabled() -> bool {
    location().is_some_and(|path| path.is_file())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn set(enable: bool, directory: &Path) -> Result<()> {
    let path = location().context("找不到用户自动启动目录")?;
    if !enable {
        if path.is_file() {
            std::fs::remove_file(path)?;
        }
        return Ok(());
    }
    let executable = std::env::current_exe()?;
    let parent = path.parent().context("自动启动路径不完整")?;
    std::fs::create_dir_all(parent)?;
    #[cfg(target_os = "linux")]
    let content = format!(
        "[Desktop Entry]\nType=Application\nName=NotifyLink Desktop\nExec={} --background --config-dir {}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        desktop_arg(&executable),
        desktop_arg(directory),
    );
    #[cfg(target_os = "macos")]
    let content = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>Label</key><string>io.notifylink.desktop</string>        <key>RunAtLoad</key><true/><key>ProgramArguments</key><array><string>{}</string><string>--background</string>        <string>--config-dir</string><string>{}</string></array></dict></plist>\n",
        xml_arg(&executable),
        xml_arg(directory),
    );
    atomic_write(&path, content.as_bytes())
}

#[cfg(target_os = "linux")]
fn desktop_arg(path: &Path) -> String {
    let mut result = String::from("\"");
    for c in path.to_string_lossy().chars() {
        match c {
            '%' => result.push_str("%%"),
            '\\' => result.push_str("\\\\\\\\"),
            '"' | '$' | '`' => {
                result.push_str("\\\\");
                result.push(c);
            }
            _ => result.push(c),
        }
    }
    result.push('"');
    result
}

#[cfg(target_os = "macos")]
fn xml_arg(path: &Path) -> String {
    path.to_string_lossy()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(target_os = "windows")]
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

#[cfg(target_os = "windows")]
pub fn enabled() -> bool {
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(RUN)
        .ok()
        .and_then(|key| key.get_value::<String, _>("NotifyLinkDesktop").ok())
        .is_some()
}

#[cfg(target_os = "windows")]
pub fn set(enable: bool, directory: &Path) -> Result<()> {
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN)?;
    if enable {
        let command = format!(
            "\"{}\" --background --config-dir \"{}\"",
            std::env::current_exe()?.display(),
            directory.display()
        );
        key.set_value("NotifyLinkDesktop", &command)?;
    } else if enabled() {
        key.delete_value("NotifyLinkDesktop")?;
    }
    Ok(())
}
