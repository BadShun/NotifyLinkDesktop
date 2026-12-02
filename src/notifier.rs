use crate::state::{Incoming, Policy, State};
use notify_rust::Notification;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{SyncSender, sync_channel},
    },
    thread,
};

pub struct Job {
    pub event: Incoming,
    pub policy: Policy,
    pub icon: Option<PathBuf>,
}

pub fn start(state: Arc<State>) -> SyncSender<Job> {
    let (send, receive) = sync_channel(64);
    thread::spawn(move || {
        #[cfg(target_os = "windows")]
        configure_windows();
        while let Ok(job) = receive.recv() {
            let success = show(&job);
            state.delivered(&job.event.app, success);
        }
    });
    send
}

fn show(job: &Job) -> bool {
    let mut native = Notification::new();
    native.appname("NotifyLink Desktop");
    let event = &job.event;
    let summary = if job.policy.hide_preview || event.title.is_empty() {
        "新通知"
    } else {
        &event.title
    };
    let body = if job.policy.hide_preview {
        "来自手机的新通知"
    } else {
        &event.text
    };
    #[cfg(target_os = "linux")]
    {
        use notify_rust::Hint;
        native
            .summary(summary)
            .body(&escape_markup(body))
            .hint(Hint::SuppressSound(!job.policy.sound))
            .hint(Hint::DesktopEntry("io.notifylink.Desktop".into()));
        if job.policy.sound {
            native.sound_name("message-new-instant");
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        native.summary(summary).body(body);
        if job.policy.sound {
            native.sound_name("default");
        }
    }
    #[cfg(target_os = "windows")]
    native.app_id("NotifyLink.Desktop");

    if let Some(icon) = job.icon.as_ref().and_then(|path| path.to_str()) {
        native.image_path(icon);
    }
    native.show().is_ok()
}

#[cfg(target_os = "linux")]
fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(target_os = "windows")]
fn configure_windows() {
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};
    if let Ok((key, _)) = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(r"Software\Classes\AppUserModelId\NotifyLink.Desktop")
    {
        let _ = key.set_value("DisplayName", &"NotifyLink Desktop");
    }
}
