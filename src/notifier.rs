#[cfg(target_os = "windows")]
mod windows;

use crate::state::{Incoming, Policy, State};
#[cfg(not(target_os = "windows"))]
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
    #[cfg(target_os = "windows")]
    thread::spawn(move || windows::run(&state, receive));
    #[cfg(not(target_os = "windows"))]
    thread::spawn(move || {
        while let Ok(job) = receive.recv() {
            let success = show(&job);
            state.delivered(&job.event.app, success);
        }
    });
    send
}

impl Job {
    fn preview(&self) -> (&str, &str) {
        let title = if self.policy.hide_preview || self.event.title.is_empty() {
            "新通知"
        } else {
            &self.event.title
        };
        let body = if self.policy.hide_preview {
            "来自手机的新通知"
        } else {
            &self.event.text
        };
        (title, body)
    }
}

#[cfg(not(target_os = "windows"))]
fn show(job: &Job) -> bool {
    let mut native = Notification::new();
    native.appname("NotifyLink Desktop");
    let (summary, body) = job.preview();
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
    if let Some(icon) = job.icon.as_ref().and_then(|path| path.to_str()) {
        native.image_path(icon);
    }
    native.show().is_ok()
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
