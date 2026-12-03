use super::{Job, escape_markup};
use crate::state::{State, atomic_write};
use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
use std::{
    fmt::Write,
    path::Path,
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};
use windows::{
    Data::Xml::Dom::XmlDocument,
    UI::Notifications::{ToastNotification, ToastNotificationManager, ToastNotifier},
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::{HSTRING, h},
};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

const APP_ID: &windows::core::HSTRING = h!("NotifyLink.Desktop");
const BATCH_IDLE: Duration = Duration::from_millis(180);
const BATCH_WINDOW: Duration = Duration::from_millis(750);
const MAX_BATCH_SIZE: usize = 64;
const LOGO: &[u8] = include_bytes!("../../packaging/io.notifylink.Desktop.png");

pub(super) fn run(state: &State, receive: Receiver<Job>) {
    // The receiver worker owns its WinRT apartment and releases all objects before leaving it.
    let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    if let Err(error) = initialized {
        eprintln!("无法初始化 Windows 通知：{error}");
        while let Ok(job) = receive.recv() {
            state.delivered(&job.event.app, false);
        }
        return;
    }
    let logo = register_app(&state.directory);
    run_notifications(state, &receive, logo.as_deref());
    unsafe { RoUninitialize() };
}

fn run_notifications(state: &State, receive: &Receiver<Job>, logo: Option<&str>) {
    while let Ok(first) = receive.recv() {
        let deadline = Instant::now() + BATCH_WINDOW;
        let mut batch = vec![first];
        while batch.len() < MAX_BATCH_SIZE {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            let Ok(job) = receive.recv_timeout(remaining.min(BATCH_IDLE)) else {
                break;
            };
            batch.push(job);
        }

        let notifier = ToastNotificationManager::CreateToastNotifierWithId(APP_ID);
        let grouped = batch.len() > 1;
        if grouped && let Ok(notifier) = &notifier {
            show_summary(notifier, &batch, logo);
        }
        for job in &batch {
            let (title, body) = job.preview();
            let icon = job.icon.as_deref().and_then(file_uri);
            let success = notifier.as_ref().is_ok_and(|notifier| {
                show(
                    notifier,
                    title,
                    body,
                    icon.as_deref().or(logo),
                    job.policy.sound,
                    grouped,
                )
                .is_ok()
            });
            state.delivered(&job.event.app, success);
        }
    }
}

fn show_summary(notifier: &ToastNotifier, batch: &[Job], logo: Option<&str>) {
    let title = format!("{} 条手机通知", batch.len());
    let previews: Vec<_> = batch
        .iter()
        .rev()
        .take(2)
        .map(|job| {
            let (title, body) = job.preview();
            match body.lines().next() {
                Some(line) if job.policy.hide_preview || job.event.title.is_empty() => {
                    line.to_owned()
                }
                Some(line) => format!("{title} · {line}"),
                None => title.to_owned(),
            }
        })
        .collect();
    if let Err(error) = show(
        notifier,
        &title,
        &previews.join("\n"),
        logo,
        batch.iter().any(|job| job.policy.sound),
        false,
    ) {
        eprintln!("无法显示 Windows 通知摘要：{error}");
    }
}

fn show(
    notifier: &ToastNotifier,
    title: &str,
    body: &str,
    logo: Option<&str>,
    sound: bool,
    suppress_popup: bool,
) -> windows::core::Result<()> {
    let mut xml = format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text hint-maxLines=\"1\">{}</text><text hint-maxLines=\"3\">{}</text>",
        escape_markup(title),
        escape_markup(body),
    );
    if let Some(logo) = logo {
        let _ = write!(xml, "<image placement=\"appLogoOverride\" src=\"{logo}\"/>");
    }
    xml.push_str("</binding></visual>");
    if !sound || suppress_popup {
        xml.push_str("<audio silent=\"true\"/>");
    }
    xml.push_str("</toast>");

    let document = XmlDocument::new()?;
    document.LoadXml(&HSTRING::from(xml))?;
    let toast = ToastNotification::CreateToastNotification(&document)?;
    if suppress_popup {
        toast.SetSuppressPopup(true)?;
    }
    notifier.Show(&toast)
}

fn register_app(directory: &Path) -> Option<String> {
    let path = directory.join("notifylink-toast.png");
    let logo = match atomic_write(&path, LOGO) {
        Ok(()) => file_uri(&path),
        Err(error) => {
            eprintln!("无法保存 Windows 通知图标：{error}");
            None
        }
    };
    if let Ok((key, _)) = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(r"Software\Classes\AppUserModelId\NotifyLink.Desktop")
    {
        let _ = key.set_value("DisplayName", &"NotifyLink Desktop");
    }
    logo
}

fn file_uri(path: &Path) -> Option<String> {
    // The configuration directory is canonicalized, so paths may have a Win32 verbatim prefix.
    const ESCAPE: &AsciiSet = &CONTROLS
        .add(b' ')
        .add(b'"')
        .add(b'#')
        .add(b'%')
        .add(b'&')
        .add(b'<')
        .add(b'>')
        .add(b'?');
    let path = path.to_str()?.replace('\\', "/");
    let (prefix, path) = if let Some(unc) = path.strip_prefix("//?/UNC/").or_else(|| {
        path.strip_prefix("//")
            .filter(|_| !path.starts_with("//?/"))
    }) {
        ("file://", unc)
    } else {
        ("file:///", path.strip_prefix("//?/").unwrap_or(&path))
    };
    Some(format!("{prefix}{}", utf8_percent_encode(path, ESCAPE)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_image_uri_escapes_canonical_windows_path() {
        assert_eq!(
            file_uri(Path::new(r"\\?\C:\通知 #100%\icon.png")).as_deref(),
            Some("file:///C:/%E9%80%9A%E7%9F%A5%20%23100%25/icon.png")
        );
        assert_eq!(
            file_uri(Path::new(r"\\?\UNC\server\share\icon.png")).as_deref(),
            Some("file://server/share/icon.png")
        );
    }
}
