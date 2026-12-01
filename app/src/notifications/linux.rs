//! Desktop notifications over the XDG notifications D-Bus interface (`org.freedesktop.Notifications`) through
//! notify-rust, as gpui's own Linux notifications are sent. Activating one opens its channel, like a clicked toast.
//! The taskbar badge and window flashing have no portable equivalent and do nothing here. Capture runs never construct
//! this worker.

use super::{Command, Notice};
use crate::net::Update;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use tokio::sync::mpsc::UnboundedSender;

/// The action key the server sends when the notification's body is activated.
const DEFAULT_ACTION: &str = "default";
/// Notifications whose answer is still awaited, each on a thread of its own; more are shown without one.
const MAX_WAITING: usize = 20;

fn build(notice: &Notice, icon: Option<&std::path::Path>) -> notify_rust::Notification {
    let mut builder = notify_rust::Notification::new();
    builder
        .appname(crate::branding::PRODUCT_NAME)
        .summary(&notice.title)
        .body(&notice.body)
        .hint(notify_rust::Hint::Category("im.received".to_owned()))
        .action(DEFAULT_ACTION, DEFAULT_ACTION);
    if let Some(icon) = icon {
        builder.icon(&icon.to_string_lossy());
    }
    builder.finalize()
}

fn show(
    notice: Notice,
    icon: Option<&std::path::Path>,
    updates: &UnboundedSender<Update>,
    waiting: &Arc<AtomicUsize>,
) {
    let built = build(&notice, icon);
    let channel = notice.channel;
    if waiting.load(Ordering::Acquire) >= MAX_WAITING {
        if let Err(error) = built.show() {
            tracing::warn!(%error, "desktop notification failed");
        }
        return;
    }
    let updates = updates.clone();
    let count = waiting.clone();
    count.fetch_add(1, Ordering::AcqRel);
    // `show` talks to the session bus and `wait_for_action` blocks until the notification closes.
    let spawned = std::thread::Builder::new()
        .name("gravecord-notification".to_owned())
        .spawn(move || {
            match built.show() {
                Ok(handle) => handle.wait_for_action(|action| {
                    if action == DEFAULT_ACTION {
                        let _ = updates.send(Update::NotificationClicked(channel));
                    }
                }),
                Err(error) => tracing::warn!(%error, "desktop notification failed"),
            }
            count.fetch_sub(1, Ordering::AcqRel);
        });
    if spawned.is_err() {
        waiting.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(super) fn run(commands: Receiver<Command>, updates: UnboundedSender<Update>) {
    let waiting = Arc::new(AtomicUsize::new(0));
    for command in commands {
        match command {
            Command::Show(notice, icon) => show(notice, icon.as_deref(), &updates, &waiting),
            Command::Clear(_)
            | Command::Window(_)
            | Command::Badge(..)
            | Command::Flash(_)
            | Command::TaskbarReady => {}
        }
    }
}
