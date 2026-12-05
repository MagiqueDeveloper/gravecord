//! What the client lets go of when its windows leave the user's sight or the system runs short of memory, by the
//! official client's release table: each kind of held media is released for some reasons, either only what no window
//! draws or all of it. After the releases that follow the window being hidden, and after a critical one, every window is
//! drawn again, so no frame refers to something released. The heaps' free pages then go back to the system at once
//! (`heap_trim`).
//!
//! Kinds of the official table with no counterpart here are listed with what stands in for them, if anything: local
//! clips, chat placeholders and text previews have none; frame buffers and GPU frames belong to the renderer, whose
//! atlas tiles go with the decoded pictures they hold.

use super::Root;
use gpui::{App, Context, Entity, Window, WindowVisibility};
use std::cell::Cell;
use std::time::Duration;

/// Why the caches are released, in the official order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reason {
    /// No window of the client is focused.
    Unfocused,
    /// The main window was minimised or hidden to the tray.
    Hidden,
    /// Still hidden [`HIDDEN_PURGE_AFTER`] after it was hidden.
    HiddenAgain,
    /// The system suspends while the window is shown or hidden. Not watched yet.
    SuspendShown,
    SuspendHidden,
    /// Under 10 % of physical memory available (`memory_pressure`).
    Moderate,
    /// Under 5 %.
    Critical,
}

/// How much of a kind goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// What no window draws.
    NotDrawn,
    /// Everything; what is on screen is made again when drawn.
    All,
}

/// The kinds of held media of the official release table, in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    DecodedImages,
    SpriteComposites,
    KeptAnimationLoops,
    AnimationFiles,
    LocalClips,
    ChatPlaceholders,
    TextPreviews,
    FrameBuffers,
    GpuFrames,
}

use Mode::{All, NotDrawn};
use Reason::*;

/// The official table: for each kind, the reasons it is released for and how much.
const TABLE: [(Stage, &[(Reason, Mode)]); 9] = [
    (
        Stage::DecodedImages,
        &[
            (Unfocused, NotDrawn),
            (Hidden, NotDrawn),
            (SuspendShown, NotDrawn),
            (SuspendHidden, All),
            (Moderate, NotDrawn),
            (Critical, All),
        ],
    ),
    (
        Stage::SpriteComposites,
        &[
            (Hidden, All),
            (HiddenAgain, All),
            (SuspendHidden, All),
            (Critical, All),
        ],
    ),
    (
        Stage::KeptAnimationLoops,
        &[(Moderate, All), (Critical, All)],
    ),
    (
        Stage::AnimationFiles,
        &[
            (Unfocused, NotDrawn),
            (Hidden, NotDrawn),
            (HiddenAgain, NotDrawn),
            (SuspendShown, NotDrawn),
            (SuspendHidden, NotDrawn),
            (Critical, NotDrawn),
        ],
    ),
    (
        Stage::LocalClips,
        &[
            (Unfocused, All),
            (Hidden, All),
            (HiddenAgain, All),
            (Moderate, All),
            (Critical, All),
        ],
    ),
    (
        Stage::ChatPlaceholders,
        &[
            (Hidden, All),
            (HiddenAgain, All),
            (SuspendHidden, All),
            (Critical, All),
        ],
    ),
    (
        Stage::TextPreviews,
        &[(SuspendHidden, All), (Critical, All)],
    ),
    (
        Stage::FrameBuffers,
        &[
            (Unfocused, All),
            (Hidden, All),
            (HiddenAgain, All),
            (Critical, All),
        ],
    ),
    (
        Stage::GpuFrames,
        &[
            (Unfocused, NotDrawn),
            (Hidden, NotDrawn),
            (HiddenAgain, NotDrawn),
        ],
    ),
];

/// The kinds released for `reason`, with how much of each, in table order.
pub(crate) fn stages(reason: Reason) -> impl Iterator<Item = (Stage, Mode)> {
    TABLE.iter().filter_map(move |(stage, cells)| {
        cells
            .iter()
            .find(|(cell, _)| *cell == reason)
            .map(|(_, mode)| (*stage, *mode))
    })
}

/// Whether every window is drawn again after the release.
pub(crate) fn redraws(reason: Reason) -> bool {
    matches!(reason, Hidden | HiddenAgain | SuspendHidden | Critical)
}

/// Whether the stores that are fetched again on their own are trimmed too: once the window stayed hidden, and under
/// memory pressure.
fn trims_stores(reason: Reason) -> bool {
    matches!(reason, HiddenAgain | Moderate | Critical)
}

/// A window still hidden this long after it was hidden is released again (`HiddenAgain`), its stores with it. The
/// official hidden purge passes this delay (`hidden_purge.rs:134`, 300 s, 0 ns).
const HIDDEN_PURGE_AFTER: Duration = Duration::from_secs(300);

thread_local! {
    /// Counts the main window's hides, so a purge timer from an earlier hide does nothing.
    static HIDES: Cell<u64> = const { Cell::new(0) };
    /// The main window is shown: neither minimised nor hidden to the tray.
    static SHOWN: Cell<bool> = const { Cell::new(true) };
}

/// No window of the client is focused.
pub(crate) fn client_unfocused(cx: &gpui::App) -> bool {
    super::voice_video::client_unfocused(cx)
}

/// Whether the releases run (a perf run can measure without them: `GRAVECORD_PERF_LEGACY=release`).
fn enabled() -> bool {
    #[cfg(feature = "capture")]
    if crate::perf::legacy("release") {
        return false;
    }
    true
}

/// Releases on the main window's events: when no window of the client is focused any more, when the main window is
/// hidden and again when it stays hidden.
pub(crate) fn watch_window(root: &Entity<Root>, window: &mut Window) {
    let weak = root.downgrade();
    window
        .observe_window_visibility(move |visibility, _, cx| {
            let Some(root) = weak.upgrade() else {
                return;
            };
            let hide = HIDES.get() + 1;
            HIDES.set(hide);
            SHOWN.set(visibility != WindowVisibility::Hidden);
            root.update(cx, |root, cx| root.update_power_mode(cx));
            if visibility != WindowVisibility::Hidden {
                return;
            }
            root.update(cx, |root, cx| root.release_memory(Hidden, cx));
            let weak = root.downgrade();
            cx.spawn(async move |cx| {
                cx.background_executor().timer(HIDDEN_PURGE_AFTER).await;
                if HIDES.get() != hide {
                    return;
                }
                let _ = weak.update(cx, |root, cx| root.release_memory(HiddenAgain, cx));
            })
            .detach();
        })
        .detach();
}

/// Releases by the system's memory pressure (`memory_pressure`), in the main view `root_of` gives at the time. Started
/// once for the process.
pub(crate) fn watch_pressure(
    root_of: impl Fn(&App) -> Option<Entity<Root>> + 'static,
    cx: &mut App,
) {
    if !enabled() {
        return;
    }
    // A perf run on a busy machine can measure without the system's pressure: `GRAVECORD_PERF_LEGACY=pressure`.
    #[cfg(feature = "capture")]
    if crate::perf::legacy("pressure") {
        return;
    }
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if STARTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let mut levels = crate::memory_pressure::start();
    cx.spawn(async move |cx| {
        while let Some(level) = levels.recv().await {
            let reason = match level {
                crate::memory_pressure::Level::Moderate => Moderate,
                crate::memory_pressure::Level::Critical => Critical,
                crate::memory_pressure::Level::Normal => continue,
            };
            cx.update(|cx| {
                if let Some(root) = root_of(cx) {
                    root.update(cx, |root, cx| root.release_memory(reason, cx));
                }
            });
        }
    })
    .detach();
}

impl Root {
    /// Releases what `reason` releases, then gives the heaps' free pages back.
    pub(crate) fn release_memory(&mut self, reason: Reason, cx: &mut Context<Self>) {
        if !enabled() {
            return;
        }
        tracing::debug!(?reason, "memory release");
        for (stage, mode) in stages(reason) {
            match (stage, mode) {
                // Losing focus arms the background sweep, which lets go of pictures not drawn once they were off
                // screen for its background idle time, rather than at the moment focus moves elsewhere.
                (Stage::DecodedImages, NotDrawn) if reason == Unfocused => {
                    super::image_cache::start(cx);
                }
                // The first frames GIF picker tiles keep while scrolled out of view are decoded pictures no window
                // draws.
                (Stage::DecodedImages, NotDrawn) => {
                    super::image_cache::release_not_drawn(cx);
                    self.release_off_screen_posters(cx);
                }
                (Stage::DecodedImages, All) => {
                    super::image_cache::release_all(cx);
                    self.release_off_screen_posters(cx);
                }
                // The composites of animated avatars, decorations and nameplates. The official table also releases them
                // all when the window is hidden, stays hidden or suspends hidden; here only a critical release does.
                // Each frame already lets go of those not drawn, so what is left is what the window showed, and
                // rebuilding it means decoding again: dropped on hide, the avatars and nameplates on screen would be
                // drawn without their composites until those are decoded again, each time the window comes back.
                (Stage::SpriteComposites, _) => {
                    if reason == Critical {
                        self.release_nameplates(cx);
                        self.release_member_avatars(cx);
                    }
                }
                (Stage::KeptAnimationLoops, _) => self.release_kept_loops(cx),
                (Stage::AnimationFiles, _) => {
                    super::lottie_icon::release_unused();
                    // Nothing plays while no window is focused or shown, and a critical release takes them anyway.
                    crate::lottie::release_prepared();
                    let now = std::time::Instant::now();
                    self.sticker_ui.player.borrow_mut().trim_idle(now);
                    self.profile_effects.borrow_mut().trim_idle(now);
                }
                (
                    Stage::LocalClips
                    | Stage::ChatPlaceholders
                    | Stage::TextPreviews
                    | Stage::FrameBuffers
                    | Stage::GpuFrames,
                    _,
                ) => {}
            }
        }
        if trims_stores(reason) {
            self.trim_memory_under_pressure(cx);
        }
        let redraw = redraws(reason);
        // After the pictures released above have left the atlas (their drops are deferred too).
        cx.defer(move |cx| {
            if redraw {
                cx.refresh_windows();
            }
            crate::heap_trim::wake();
        });
    }

    /// EcoQoS while the client is in the background with nothing playing in real time (`crate::power`).
    pub(crate) fn update_power_mode(&self, cx: &App) {
        let mode = crate::power::mode(
            !client_unfocused(cx),
            self.call.is_some(),
            self.video_hub.borrow().media_playing(SHOWN.get()),
        );
        crate::power::apply(mode);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moderate_frees_pictures_not_drawn_loops_and_clips() {
        let got: Vec<_> = stages(Moderate).collect();
        assert_eq!(
            got,
            vec![
                (Stage::DecodedImages, NotDrawn),
                (Stage::KeptAnimationLoops, All),
                (Stage::LocalClips, All),
            ]
        );
    }

    #[test]
    fn critical_frees_everything_but_gpu_frames() {
        let got: Vec<_> = stages(Critical).map(|(stage, _)| stage).collect();
        assert_eq!(got.len(), 8);
        assert!(!got.contains(&Stage::GpuFrames));
        assert!(stages(Critical).any(|cell| cell == (Stage::DecodedImages, All)));
    }

    #[test]
    fn unfocused_only_drops_what_is_not_drawn_among_pictures() {
        assert!(stages(Unfocused).any(|cell| cell == (Stage::DecodedImages, NotDrawn)));
        assert!(!stages(Unfocused).any(|(stage, _)| stage == Stage::SpriteComposites));
    }

    #[test]
    fn hidden_and_critical_redraw_unfocused_and_moderate_do_not() {
        assert!(redraws(Hidden));
        assert!(redraws(HiddenAgain));
        assert!(redraws(SuspendHidden));
        assert!(redraws(Critical));
        assert!(!redraws(Unfocused));
        assert!(!redraws(SuspendShown));
        assert!(!redraws(Moderate));
    }

    #[test]
    fn a_long_hide_and_pressure_trim_the_stores() {
        assert!(trims_stores(Moderate));
        assert!(trims_stores(Critical));
        assert!(trims_stores(HiddenAgain));
        assert!(!trims_stores(Hidden));
        assert!(!trims_stores(Unfocused));
    }
}
