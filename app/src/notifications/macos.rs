use super::Command;
use crate::net::Update;
use objc2::rc::Retained;
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSApplication, NSImage, NSView, NSWindow};
use objc2_foundation::{NSData, NSString};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tokio::sync::mpsc::{Receiver, UnboundedSender};

#[path = "macos_icon.rs"]
mod icon;

pub(crate) fn native_window(window: &gpui::Window) -> Option<Retained<NSWindow>> {
    MainThreadMarker::new()?;
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return None;
    };
    // The borrowed window handle keeps its AppKit view alive through this call on the main thread.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    view.window()
}

pub(crate) fn restore(window: &NSWindow) {
    NSApplication::sharedApplication(window.mtm()).activate();
    if window.isMiniaturized() {
        window.deminiaturize(None);
    }
    if !window.isVisible()
        && let Some(view) = window.contentView()
    {
        view.setNeedsDisplay(true);
    }
    window.makeKeyAndOrderFront(None);
}

/// The Dock's red badge: a count, a dot when something is unread but nothing is counted, or nothing at all.
pub(super) fn badge_text(count: i64) -> Option<String> {
    match count {
        0 => None,
        ..0 => Some("•".to_owned()),
        count => Some(count.to_string()),
    }
}

/// Sets the Dock badge on the main thread. Returns false when called from anywhere else.
pub(super) fn set_badge(count: i64) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let dock = NSApplication::sharedApplication(mtm).dockTile();
    let label = badge_text(count).map(|text| NSString::from_str(&text));
    // The badge is the unread indicator. Leave it enabled so a later count is not hidden.
    dock.setShowsApplicationBadge(true);
    dock.setBadgeLabel(label.as_deref());
    *last_badge().lock().unwrap() = count;
    true
}

pub(super) fn clear_badge() {
    let _ = set_badge(0);
}

pub(super) fn refresh_icon() {
    use crate::branding::IconSet;

    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let bytes: &[u8] = match crate::branding::selected() {
        IconSet::Gravecord => {
            include_bytes!("../../assets/branding/gravecord/app/gravecord_256.png")
        }
        IconSet::Original => include_bytes!("../../assets/branding/original/app/app.ico"),
    };
    let Ok(bytes) = icon::padded_png(bytes) else {
        return;
    };
    if let Some(image) = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(&bytes)) {
        let app = NSApplication::sharedApplication(mtm);
        // SAFETY: The owned image is retained throughout the AppKit call on the main thread.
        unsafe { app.setApplicationIconImage(Some(&image)) };
        // Replacing the Dock icon drops the badge, so put the last count back.
        // Copy first: `set_badge` locks the same mutex.
        let count = *last_badge().lock().unwrap();
        let _ = set_badge(count);
    }
}

fn last_badge() -> &'static std::sync::Mutex<i64> {
    static COUNT: std::sync::OnceLock<std::sync::Mutex<i64>> = std::sync::OnceLock::new();
    COUNT.get_or_init(|| std::sync::Mutex::new(0))
}

pub(super) fn start(
    cx: &gpui::App,
    mut commands: Receiver<Command>,
    updates: UnboundedSender<Update>,
) -> gpui::Task<()> {
    cx.spawn(async move |cx| {
        // A session's notification can only activate a channel in that same session.
        let prefix = format!("gravecord-{}/", uuid::Uuid::new_v4());
        let click_prefix = prefix.clone();
        cx.update(|cx| {
            cx.on_system_notification_response(move |response, _| {
                if let Some(channel) = response
                    .tag
                    .strip_prefix(&click_prefix)
                    .and_then(|id| id.parse().ok())
                {
                    let _ = updates.send(Update::NotificationClicked(channel));
                }
            });
        });
        let _mtm = MainThreadMarker::new()
            .expect("GPUI's foreground notifications task runs on the main thread");
        while let Some(command) = commands.recv().await {
            match command {
                Command::Show(notice, _) => {
                    cx.update(|cx| {
                        cx.show_system_notification(gpui::SystemNotification {
                            tag: format!("{prefix}{}", notice.channel).into(),
                            title: notice.title.into(),
                            body: notice.body.into(),
                            actions: Vec::new(),
                        });
                    });
                }
                Command::Clear(channel) => {
                    cx.update(|cx| cx.dismiss_system_notification(&format!("{prefix}{channel}")));
                }
                Command::Badge(count, _) => {
                    let _ = set_badge(count);
                }
                // The Dock badge carries the count. Bouncing the icon for each notice does not.
                Command::Window(_) | Command::TaskbarReady | Command::Flash(_) => {}
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::badge_text;

    #[test]
    fn dock_badge_is_a_count_a_dot_or_cleared() {
        assert_eq!(badge_text(0), None);
        assert_eq!(badge_text(-1).as_deref(), Some("•"));
        assert_eq!(badge_text(1).as_deref(), Some("1"));
        assert_eq!(badge_text(42).as_deref(), Some("42"));
    }
}
