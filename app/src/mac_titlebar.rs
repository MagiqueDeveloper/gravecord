use crate::notifications::macos::native_window;
use gpui::{WindowId, div, prelude::*};
use objc2::rc::Weak;
use objc2_app_kit::NSWindowStyleMask;
use objc2_foundation::{NSRect, NSString, NSUserDefaults};
use std::cell::Cell;

struct FilledFrame {
    window_id: WindowId,
    filled: NSRect,
    previous: NSRect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DoubleClickAction {
    Fill,
    Minimize,
    None,
}

impl DoubleClickAction {
    fn from_default(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some("Minimize") => Self::Minimize,
            Some("None") => Self::None,
            _ => Self::Fill,
        }
    }

    fn system() -> Self {
        let key = NSString::from_str("AppleActionOnDoubleClick");
        let value = NSUserDefaults::standardUserDefaults()
            .stringForKey(&key)
            .map(|value| value.to_string());
        Self::from_default(value.as_deref())
    }
}

thread_local! {
    // The login screen and signed-in header share the same native window.
    static FILLED: Cell<Option<FilledFrame>> = const { Cell::new(None) };
    static RESIZING: Cell<bool> = const { Cell::new(false) };
}

pub fn fill_target() -> impl IntoElement {
    div()
        .id("mac-titlebar-fill")
        .absolute()
        .inset_0()
        .on_click(|event, window, cx| {
            if event.click_count() != 2
                || window.is_simple_fullscreen()
                || RESIZING.get()
            {
                return;
            }
            let action = DoubleClickAction::system();
            if action == DoubleClickAction::None
                || (action == DoubleClickAction::Fill && !window.is_resizable())
            {
                return;
            }
            let Some(native) = native_window(window) else {
                return;
            };
            let native = Weak::from_retained(&native);
            let window_id = window.window_handle().window_id();

            // AppKit can call GPUI's resize handler synchronously. Let input dispatch finish first.
            cx.foreground_executor()
                .spawn(async move {
                    let Some(native) = native.load() else {
                        return;
                    };
                    if native.styleMask().contains(NSWindowStyleMask::FullScreen) {
                        return;
                    }
                    if action == DoubleClickAction::Minimize {
                        native.miniaturize(None);
                        return;
                    }
                    let Some(screen) = native.screen() else {
                        return;
                    };
                    let available = screen.visibleFrame();
                    let frame = native.frame();
                    let saved = FILLED.take();
                    let animate = !crate::ui::motion::system_prefers_reduced_motion();
                    if let Some(saved) =
                        saved.filter(|saved| saved.window_id == window_id && saved.filled == frame)
                    {
                        RESIZING.set(true);
                        native.setFrame_display_animate(saved.previous, true, animate);
                        RESIZING.set(false);
                    } else if frame != available {
                        RESIZING.set(true);
                        native.setFrame_display_animate(available, true, animate);
                        FILLED.set(Some(FilledFrame {
                            window_id,
                            filled: native.frame(),
                            previous: frame,
                        }));
                        RESIZING.set(false);
                    }
                })
                .detach();
        })
}

#[cfg(test)]
mod tests {
    use super::DoubleClickAction;

    #[test]
    fn titlebar_double_click_follows_macos_system_setting() {
        assert_eq!(DoubleClickAction::from_default(None), DoubleClickAction::Fill);
        assert_eq!(
            DoubleClickAction::from_default(Some("Maximize")),
            DoubleClickAction::Fill
        );
        assert_eq!(
            DoubleClickAction::from_default(Some("Fill")),
            DoubleClickAction::Fill
        );
        assert_eq!(
            DoubleClickAction::from_default(Some("Minimize")),
            DoubleClickAction::Minimize
        );
        assert_eq!(
            DoubleClickAction::from_default(Some("None")),
            DoubleClickAction::None
        );
    }
}
