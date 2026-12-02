//! The main window's frame on Linux. By default gravecord draws it itself, as the official client does: the desktop is
//! asked for client-side decorations, the title bar's buttons and drag area act through gpui (`window_control_area`),
//! and the window gets a thin border, a shadow and resize edges of its own. "Use your desktop's title bar" (System) asks
//! for the desktop's frame instead, and gravecord's own window buttons then step aside.
//!
//! The resize edges and the frame follow Zed's `client_side_decorations` (`crates/workspace`, Apache-2.0).

use gpui::{
    AnyElement, Bounds, CursorStyle, Decorations, Hsla, MouseButton, Pixels, Point, ResizeEdge,
    Size, Tiling, Window, WindowDecorations, canvas, div, point, prelude::*, px,
};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

/// The System page's switch, a local preference.
pub const SYSTEM_TITLE_BAR: &str = "linux_system_title_bar";

/// The shadow drawn around a floating window, and the band inside it that resizes.
const SHADOW: Pixels = px(10.);
const BORDER: Pixels = px(1.);

/// The switch as last set: 0 unread, 1 off, 2 on.
static WANTS_SYSTEM: AtomicU8 = AtomicU8::new(0);
/// Whether the window currently draws its own frame.
static CLIENT: AtomicBool = AtomicBool::new(false);

/// Whether the desktop's title bar is wanted: the switch, read from the stored preferences until it is changed.
pub fn system_title_bar() -> bool {
    match WANTS_SYSTEM.load(Ordering::Relaxed) {
        1 => false,
        2 => true,
        _ => {
            let on = crate::storage::get("settings.prefs")
                .and_then(|prefs| prefs.get(SYSTEM_TITLE_BAR)?.as_bool())
                .unwrap_or(false);
            WANTS_SYSTEM.store(if on { 2 } else { 1 }, Ordering::Relaxed);
            on
        }
    }
}

/// The switch changed; the frame follows on the next frame.
pub fn set_system_title_bar(on: bool) {
    WANTS_SYSTEM.store(if on { 2 } else { 1 }, Ordering::Relaxed);
}

/// The decorations a new window asks for.
pub fn wanted() -> WindowDecorations {
    if cfg!(target_os = "linux") && !system_title_bar() {
        WindowDecorations::Client
    } else {
        WindowDecorations::Server
    }
}

/// Whether gravecord's own window buttons show: always on Windows, on Linux only while it draws the frame.
pub fn own_window_controls() -> bool {
    !cfg!(target_os = "linux") || CLIENT.load(Ordering::Relaxed)
}

/// Wraps the window's content in its frame: asks the desktop again when the switch changed, and while the window
/// draws its own frame adds the border, the shadow and the resize edges.
pub fn frame(content: AnyElement, window: &mut Window) -> AnyElement {
    if !cfg!(target_os = "linux") {
        return content;
    }
    let decorations = window.window_decorations();
    let client = matches!(decorations, Decorations::Client { .. });
    CLIENT.store(client, Ordering::Relaxed);
    let want_client = wanted() == WindowDecorations::Client;
    if want_client != client {
        // A desktop may keep its own choice (GNOME draws none); asking again each frame changes nothing then.
        window.request_decorations(wanted());
    }
    let Decorations::Client { tiling } = decorations else {
        window.set_client_inset(px(0.));
        return content;
    };
    window.set_client_inset(SHADOW);
    let resizable = window.is_resizable();
    div()
        .id("window-frame")
        .size_full()
        .bg(gpui::transparent_black())
        .when(!tiling.top, |frame| frame.pt(SHADOW))
        .when(!tiling.bottom, |frame| frame.pb(SHADOW))
        .when(!tiling.left, |frame| frame.pl(SHADOW))
        .when(!tiling.right, |frame| frame.pr(SHADOW))
        .when(resizable, |frame| {
            frame.on_mouse_down(MouseButton::Left, move |event, window, _| {
                let size = window.window_bounds().get_bounds().size;
                if let Some(edge) = resize_edge(event.position, size, tiling) {
                    window.start_window_resize(edge);
                }
            })
        })
        .when(resizable, |frame| {
            // The resize cursor over the band around the content; first, so it lies under everything else.
            frame.child(
                canvas(
                    |_, window, _| {
                        window.insert_hitbox(
                            Bounds::new(
                                point(px(0.), px(0.)),
                                window.window_bounds().get_bounds().size,
                            ),
                            gpui::HitboxBehavior::Normal,
                        )
                    },
                    move |_, hitbox, window, _| {
                        let size = window.window_bounds().get_bounds().size;
                        let Some(edge) = resize_edge(window.mouse_position(), size, tiling) else {
                            return;
                        };
                        window.set_cursor_style(
                            match edge {
                                ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
                                ResizeEdge::Left | ResizeEdge::Right => {
                                    CursorStyle::ResizeLeftRight
                                }
                                ResizeEdge::TopLeft | ResizeEdge::BottomRight => {
                                    CursorStyle::ResizeUpLeftDownRight
                                }
                                ResizeEdge::TopRight | ResizeEdge::BottomLeft => {
                                    CursorStyle::ResizeUpRightDownLeft
                                }
                            },
                            &hitbox,
                        );
                    },
                )
                .size_full()
                .absolute(),
            )
        })
        .child(
            div()
                .size_full()
                .cursor(CursorStyle::Arrow)
                .border_color(gpui::rgba(0xffffff14))
                .when(!tiling.top, |inner| inner.border_t(BORDER))
                .when(!tiling.bottom, |inner| inner.border_b(BORDER))
                .when(!tiling.left, |inner| inner.border_l(BORDER))
                .when(!tiling.right, |inner| inner.border_r(BORDER))
                .when(!tiling.is_tiled(), |inner| {
                    inner.shadow(vec![
                        gpui::BoxShadow::new(
                            px(0.),
                            px(0.),
                            Hsla {
                                h: 0.,
                                s: 0.,
                                l: 0.,
                                a: 0.4,
                            },
                        )
                        .blur_radius(SHADOW / 2.),
                    ])
                })
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .child(content),
        )
        .into_any_element()
}

/// The edge under `position` in the band around a floating window's content: one and a half shadows wide, so the
/// edge is easy to catch, with the corners that wide too. A tiled side has none.
fn resize_edge(
    position: Point<Pixels>,
    window: Size<Pixels>,
    tiling: Tiling,
) -> Option<ResizeEdge> {
    let band = SHADOW * 1.5;
    if Bounds::new(Point::default(), window)
        .inset(band)
        .contains(&position)
    {
        return None;
    }
    let (left, right) = (position.x < band, position.x > window.width - band);
    let (top, bottom) = (position.y < band, position.y > window.height - band);
    let edge = match (
        top && !tiling.top,
        bottom && !tiling.bottom,
        left && !tiling.left,
        right && !tiling.right,
    ) {
        (true, _, true, _) => ResizeEdge::TopLeft,
        (true, _, _, true) => ResizeEdge::TopRight,
        (_, true, true, _) => ResizeEdge::BottomLeft,
        (_, true, _, true) => ResizeEdge::BottomRight,
        (true, ..) => ResizeEdge::Top,
        (_, true, ..) => ResizeEdge::Bottom,
        (_, _, true, _) => ResizeEdge::Left,
        (.., true) => ResizeEdge::Right,
        _ => return None,
    };
    Some(edge)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    #[test]
    fn the_band_around_a_floating_window_resizes_and_its_corners_take_both_sides() {
        let window = size(px(1000.), px(800.));
        let floating = Tiling::default();
        assert_eq!(
            resize_edge(point(px(500.), px(400.)), window, floating),
            None
        );
        assert_eq!(
            resize_edge(point(px(5.), px(400.)), window, floating),
            Some(ResizeEdge::Left)
        );
        assert_eq!(
            resize_edge(point(px(995.), px(795.)), window, floating),
            Some(ResizeEdge::BottomRight)
        );
        assert_eq!(
            resize_edge(point(px(500.), px(2.)), window, floating),
            Some(ResizeEdge::Top)
        );
        let tiled_left = Tiling {
            left: true,
            ..Tiling::default()
        };
        assert_eq!(
            resize_edge(point(px(5.), px(400.)), window, tiled_left),
            None
        );
        assert_eq!(
            resize_edge(point(px(5.), px(2.)), window, tiled_left),
            Some(ResizeEdge::Top)
        );
    }
}
