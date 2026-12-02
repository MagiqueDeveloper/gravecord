//! System-wide push to talk: the keybind recorded on Voice & Video keeps working while another window has the focus.
//!
//! On Windows a low-level keyboard and mouse hook (`SetWindowsHookExW`) reads what is pressed, the way the official
//! client's native input does, and reports when the whole keybind is down. Nothing is swallowed and nothing is logged.
//! macOS reads the current state of the configured keys through Core Graphics.

pub mod idle;
#[cfg(target_os = "macos")]
mod macos;
pub mod matcher;
#[cfg(not(any(windows, target_os = "macos")))]
mod unsupported;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
pub use macos::{
    Hook, MouseTap, raw_mouse_active, refresh_keyboard_layout, start, supports_global_shortcut,
    watch_mouse,
};
pub use matcher::{
    GAMEPAD_BUTTON, KEYBOARD_KEY, KEYBOARD_MODIFIER_KEY, MOUSE_BUTTON, Matcher, Part,
};
#[cfg(not(any(windows, target_os = "macos")))]
pub use unsupported::{Hook, MouseTap, raw_mouse_active, start, watch_mouse};
#[cfg(windows)]
pub use windows::{Hook, MouseTap, raw_mouse_active, start, watch_mouse};
