//! Lets go of memory nothing needs, on a timer, so a view that was closed or a burst of work gives its memory back to
//! the system instead of keeping it until the next time something draws.

use super::Root;
use gpui::{App, Entity};
use std::time::{Duration, Instant};

/// How often the timer looks.
const PERIOD: Duration = Duration::from_secs(10);
/// The official message store (module 755364 `ChannelMessages.truncate`) shortens a channel that holds more than this
/// many messages to [`KEEP_MESSAGES`] once it is not the open one.
const MESSAGE_LIMIT: usize = 120;
const KEEP_MESSAGES: usize = 60;

/// Starts the timer for `root`, for as long as the view exists.
pub(crate) fn start(root: &Entity<Root>, cx: &mut App) {
    let root = root.downgrade();
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(PERIOD).await;
            if root.update(cx, |root, cx| root.trim_memory(cx)).is_err() {
                break;
            }
        }
    })
    .detach();
}

/// Combined cache threshold (128 MiB across decoded + encoded UI caches) where off-screen encoded eviction
/// switches to tighter limits instead of waiting for `Images` alone to exceed 128 MiB.
const COMBINED_PRESSURE_BYTES: usize = 128 * 1024 * 1024;
const PRESSURE_ENCODED_BUDGET: usize = 48 * 1024 * 1024;
const PRESSURE_ENCODED_SOFT: usize = 32 * 1024 * 1024;
const PRESSURE_ENCODED_IDLE_MS: u64 = 180_000;
const PRESSURE_ENCODED_RECENT_MS: u64 = 30_000;
/// Shop pictures idle off-screen while the Shop is closed expire after 10s, their decoded copies with them (they come
/// back from the shop-art disk cache): leaving the Shop gives its memory back within one or two passes.
const SHOP_CLOSED_IDLE_MS: u64 = 10_000;
const FETCHED_TOTAL_THRESHOLD: usize = 256;
const FETCHED_PROFILE_CAP: usize = 128;
const FETCHED_ACTIVITY_CAP: usize = 150;
const FETCHED_PINS_CAP: usize = 32;

/// Keeps the newest [`KEEP_MESSAGES`] of a list that is over [`MESSAGE_LIMIT`], oldest first as the store keeps them.
/// Whether it shortened the list.
#[cfg(test)]
fn keep_newest<T>(messages: &mut Vec<T>) -> bool {
    if messages.len() <= MESSAGE_LIMIT {
        return false;
    }
    messages.drain(..messages.len() - KEEP_MESSAGES);
    true
}

impl Root {
    fn combined_media_bytes(&self) -> usize {
        super::image_cache::used_bytes()
            + self.images.encoded_bytes()
            + self.gif_tiles.borrow().decoded_used()
            + self.member_avatars.borrow().tracked_bytes()
            + {
                let pe = self.profile_effects.borrow();
                pe.decoded_bytes() + pe.encoded_bytes()
            }
            + {
                let sp = self.sticker_ui.player.borrow();
                sp.total_bytes() + sp.encoded_bytes()
            }
    }

    /// Releases what the surfaces hold that no view is using.
    fn trim_memory(&mut self, cx: &mut gpui::App) {
        self.trim_memory_with(false, cx);
        self.update_power_mode(cx);
    }

    /// The timer's pass with the encoded pictures held to their pressure budgets, then the stores that are fetched
    /// again on their own: the messages of channels shown nowhere, and the fetched profiles of people not shown.
    pub(super) fn trim_memory_under_pressure(&mut self, cx: &mut gpui::App) {
        self.trim_memory_with(true, cx);
        self.clear_unshown_channels();
        let keep_users = self.shown_users();
        prune_profiles(&mut self.fetched, &mut self.requested, &keep_users);
    }

    fn trim_memory_with(&mut self, pressure: bool, cx: &mut gpui::App) {
        let now = Instant::now();
        self.sticker_ui.player.borrow_mut().trim_idle(now);
        self.profile_effects.borrow_mut().trim_idle(now);
        super::lottie_icon::trim_idle(now);
        let mut protected = super::image_cache::protected_ids();
        protected.extend(self.gif_tiles.borrow().active_image_ids());
        protected.extend(self.member_avatars.borrow().active_image_ids());
        let gifs_open = self
            .picker
            .as_ref()
            .is_some_and(|picker| picker.tab == super::picker::Tab::Gifs);
        if gifs_open && let Some(gifs) = self.gifs.as_ref() {
            let shown = gifs.shown.borrow();
            protected.extend(shown_picker_ids(&shown, |key| self.images.peek_id(key)));
        }
        for sticker_id in self.sticker_ui.player.borrow().active_sticker_ids() {
            if let Some(image_id) = self.images.peek_id(&super::stickers::art_key(sticker_id)) {
                protected.insert(image_id);
            }
        }
        let shop_idle = (!self.shop_active()).then_some(SHOP_CLOSED_IDLE_MS);
        // The Shop pictures' ids, to drop their decoded copies too once they leave memory.
        let shop_ids: std::collections::HashMap<String, u64> = if shop_idle.is_some() {
            self.images
                .keys_with_url(|_| true)
                .into_iter()
                .filter(|key| key.starts_with("shop:img:"))
                .filter_map(|key| self.images.peek_id(&key).map(|id| (key, id)))
                .collect()
        } else {
            std::collections::HashMap::new()
        };
        let under_pressure = pressure || self.combined_media_bytes() > COMBINED_PRESSURE_BYTES;
        let dropped = if under_pressure {
            self.images.evict_with_shop_idle(
                super::image_retry::now_ms(),
                &protected,
                PRESSURE_ENCODED_BUDGET,
                PRESSURE_ENCODED_SOFT,
                PRESSURE_ENCODED_IDLE_MS,
                PRESSURE_ENCODED_RECENT_MS,
                shop_idle,
            )
        } else {
            self.images.evict_with_shop_idle(
                super::image_retry::now_ms(),
                &protected,
                super::image_retry::ENCODED_BUDGET,
                super::image_retry::ENCODED_BUDGET * 3 / 4,
                super::image_retry::ENCODED_IDLE_MS,
                super::image_retry::ENCODED_RECENT_MS,
                shop_idle,
            )
        };
        let released: std::collections::HashSet<u64> = dropped
            .iter()
            .filter_map(|key| shop_ids.get(key).copied())
            .collect();
        if !released.is_empty() {
            super::image_cache::release(&released, cx);
        }
        for key in dropped {
            #[cfg(feature = "capture")]
            if crate::net::is_picker_image(&key) {
                super::gif_tiles::losses::bump(&super::gif_tiles::losses::EVICTED_PICKER);
            }
            self.requested.remove(&key);
        }
        self.truncate_closed_channels();
        self.prune_ephemeral_fetched();
    }

    /// The people whose fetched profile is on screen: this account, the open profiles, the open DM's recipient.
    fn shown_users(&self) -> [Option<dc_state::Id>; 4] {
        [
            self.stores.current_user.as_ref().map(|user| user.id),
            self.profile.as_ref().map(|profile| profile.user),
            self.full_profile.as_ref().map(|profile| profile.user),
            self.current_dm()
                .and_then(|channel| self.stores.dm_recipient(channel))
                .map(|user| user.id),
        ]
    }

    /// Forgets the messages of every channel that no surface shows, as the store does for a channel whose kept links
    /// expired (`clear_messages`): opening the channel fetches its newest page again. A channel that holds anything the
    /// server cannot give back is kept: a message being sent or that failed, an ephemeral message, a message the
    /// message logger kept.
    fn clear_unshown_channels(&mut self) {
        let mut shown: std::collections::HashSet<dc_state::Id> = std::collections::HashSet::new();
        shown.extend(self.channel);
        shown.extend(self.thread_side.as_ref().map(|side| side.thread));
        shown.extend(super::plugin_hooks::sidebar_chat::shown_channels());
        // A shown channel's "started a thread" cards and the thread browser's cards show their threads' latest
        // message, which is not fetched again while they stay open.
        let referenced: Vec<dc_state::Id> = shown
            .iter()
            .filter_map(|channel| self.stores.messages.get(channel))
            .flat_map(|messages| {
                messages
                    .iter()
                    .filter_map(|message| message.reference_channel_id)
            })
            .collect();
        shown.extend(referenced);
        if (self.thread_browser.is_some() || self.thread_modal)
            && let Some(guild) = self.current_guild()
        {
            shown.extend(guild.threads.iter().map(|thread| thread.id));
        }
        let logged = super::plugin_hooks::message_logger_logged();
        let gone: Vec<dc_state::Id> = self
            .stores
            .messages
            .iter()
            .filter(|(channel, messages)| {
                !shown.contains(*channel)
                    && messages.iter().all(|message| {
                        message.state == dc_state::MessageState::Sent
                            && message.flags & FLAG_EPHEMERAL == 0
                            && !logged.contains(&message.id)
                    })
            })
            .map(|(channel, _)| *channel)
            .collect();
        for channel in gone {
            self.stores.clear_messages(channel);
        }
    }

    fn prune_ephemeral_fetched(&mut self) {
        let keep_users = self.shown_users();
        prune_ephemeral_keys(
            &mut self.fetched,
            &mut self.requested,
            &keep_users,
            self.channel,
            self.game_profile.is_some(),
        );
    }

    /// A channel that is not open and holds more than [`MESSAGE_LIMIT`] messages keeps its newest
    /// [`KEEP_MESSAGES`]. Its older messages are fetched again when it is opened and scrolled back.
    fn truncate_closed_channels(&mut self) {
        let open = self.channel;
        // `truncateTop(60)`: the older messages go to the window's cache and `hasMoreBefore` is true again.
        for (channel, messages) in &mut self.stores.messages {
            if Some(*channel) != open && messages.len() > MESSAGE_LIMIT {
                self.stores
                    .windows
                    .entry(*channel)
                    .or_default()
                    .truncate_top(messages, KEEP_MESSAGES);
            }
        }
    }
}

/// While the GIF tab is open, the pictures of the view it shows stay in memory, scrolled out of sight or not:
/// scrolling back must not wait for the disk. Only that view's: the pictures of searches left behind, and all of
/// them once the picker is closed, follow the usual rules and come back from the disk cache.
fn shown_picker_ids(
    shown: &std::collections::HashSet<String>,
    id_of: impl Fn(&str) -> Option<u64>,
) -> Vec<u64> {
    shown
        .iter()
        .filter(|key| crate::net::is_picker_image(key))
        .filter_map(|key| id_of(key))
        .collect()
}

/// `EPHEMERAL` of the message flags.
const FLAG_EPHEMERAL: u64 = 1 << 6;

/// Drops every fetched profile but those of `keep_users`; a profile opened later is fetched again.
fn prune_profiles(
    fetched: &mut std::collections::HashMap<String, serde_json::Value>,
    requested: &mut std::collections::HashSet<String>,
    keep_users: &[Option<dc_state::Id>],
) {
    let gone: Vec<String> = fetched
        .keys()
        .filter(|key| {
            key.strip_prefix("profile:").is_some_and(|rest| {
                let id = rest
                    .split(':')
                    .next()
                    .and_then(|s| s.parse::<dc_state::Id>().ok());
                !id.is_some_and(|id| keep_users.iter().flatten().any(|kept| *kept == id))
            })
        })
        .cloned()
        .collect();
    for key in gone {
        fetched.remove(&key);
        requested.remove(&key);
    }
}

fn prune_ephemeral_keys(
    fetched: &mut std::collections::HashMap<String, serde_json::Value>,
    requested: &mut std::collections::HashSet<String>,
    keep_users: &[Option<dc_state::Id>],
    open_channel: Option<dc_state::Id>,
    keep_game_profiles: bool,
) {
    if fetched.len() <= FETCHED_TOTAL_THRESHOLD {
        return;
    }
    let (mut profiles, mut games, mut apps, mut pins) = (0usize, 0usize, 0usize, 0usize);
    for key in fetched.keys() {
        if key.starts_with("profile:") {
            profiles += 1;
        } else if key.starts_with("game-profile:") {
            games += 1;
        } else if key.starts_with("presence-app:") {
            apps += 1;
        } else if key.starts_with("pins:") {
            pins += 1;
        }
    }
    let drop_profiles = profiles > FETCHED_PROFILE_CAP;
    let drop_games = !keep_game_profiles && games > FETCHED_ACTIVITY_CAP;
    let drop_apps = apps > FETCHED_ACTIVITY_CAP;
    let drop_pins = pins > FETCHED_PINS_CAP;
    if !drop_profiles && !drop_games && !drop_apps && !drop_pins {
        return;
    }

    let mut gone = Vec::new();
    for key in fetched.keys() {
        if drop_profiles && let Some(rest) = key.strip_prefix("profile:") {
            let id = rest
                .split(':')
                .next()
                .and_then(|s| s.parse::<dc_state::Id>().ok());
            if !id.is_some_and(|id| keep_users.iter().flatten().any(|kept| *kept == id)) {
                gone.push(key.clone());
            }
        } else if (drop_games && key.starts_with("game-profile:"))
            || (drop_apps && key.starts_with("presence-app:"))
        {
            gone.push(key.clone());
        } else if drop_pins && let Some(rest) = key.strip_prefix("pins:") {
            let id = rest.parse::<dc_state::Id>().ok();
            if id != open_channel {
                gone.push(key.clone());
            }
        }
    }
    for key in gone {
        fetched.remove(&key);
        requested.remove(&key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_open_gif_picker_keeps_the_pictures_of_its_view_only() {
        let shown: std::collections::HashSet<String> = [
            "gif:1",
            "gif-category:cats",
            "gif-col:Saved",
            "gif:gone",
            "attachment:9",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let held = |key: &str| match key {
            "gif:1" => Some(1),
            "gif-category:cats" => Some(2),
            "gif-col:Saved" => Some(3),
            "attachment:9" => Some(4),
            // Evicted already, or another search's tile not shown now: nothing to keep.
            _ => None,
        };
        let mut ids = shown_picker_ids(&shown, held);
        ids.sort_unstable();
        assert_eq!(ids, vec![1, 2, 3]);
    }

    #[test]
    fn a_long_list_keeps_its_newest_messages() {
        let mut list: Vec<u32> = (0..130).collect();
        assert!(keep_newest(&mut list));
        assert_eq!(list.len(), KEEP_MESSAGES);
        assert_eq!(list.first(), Some(&70));
        assert_eq!(list.last(), Some(&129));
    }

    #[test]
    fn a_list_at_the_limit_is_left_alone() {
        let mut list: Vec<u32> = (0..MESSAGE_LIMIT as u32).collect();
        assert!(!keep_newest(&mut list));
        assert_eq!(list.len(), MESSAGE_LIMIT);
    }

    #[test]
    fn under_pressure_only_the_shown_peoples_profiles_stay() {
        let mut fetched = std::collections::HashMap::new();
        let mut requested = std::collections::HashSet::new();
        for key in ["profile:7", "profile:8:42", "profile:9", "pins:3"] {
            fetched.insert(key.to_owned(), serde_json::json!({}));
            requested.insert(key.to_owned());
        }
        prune_profiles(&mut fetched, &mut requested, &[Some(7), None]);
        let mut left: Vec<_> = fetched.keys().cloned().collect();
        left.sort();
        assert_eq!(left, vec!["pins:3", "profile:7"]);
        assert!(!requested.contains("profile:8:42"));
    }

    #[test]
    fn ephemeral_fetched_prunes_excess_while_keeping_active_entries() {
        let mut fetched = std::collections::HashMap::new();
        let mut requested = std::collections::HashSet::new();
        for i in 1..=200u64 {
            let k = format!("profile:{i}");
            fetched.insert(k.clone(), serde_json::json!({}));
            requested.insert(k);
        }
        for i in 1..=160u64 {
            let k = format!("game-profile:{i}");
            fetched.insert(k.clone(), serde_json::json!([]));
            requested.insert(k);
        }
        fetched.insert("pins:42".to_owned(), serde_json::json!([]));
        for i in 1..=40u64 {
            fetched.insert(format!("pins:{}", 100 + i), serde_json::json!([]));
        }
        prune_ephemeral_keys(&mut fetched, &mut requested, &[Some(7)], Some(42), false);
        assert!(fetched.contains_key("profile:7"));
        assert!(!fetched.contains_key("profile:8"));
        assert!(!fetched.contains_key("game-profile:1"));
        assert!(!requested.contains("game-profile:1"));
        assert!(fetched.contains_key("pins:42"));
        assert!(!fetched.contains_key("pins:101"));
    }
}
