//! ShowHiddenChannels (`src/plugins/showHiddenChannels/index.tsx`, GPL-3.0-or-later):
//! keeps hidden server channels visible in the sidebar with lock/eye indicators and renders
//! a locked-channel details screen instead of an unreadable timeline.

use super::super::Root;
use super::super::{color, icon};
use crate::plugins::{self, State};
use dc_state::{Channel, ChannelKind, Guild, permissions};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, Styled, div,
    prelude::FluentBuilder, px,
};

const ID: &str = "ShowHiddenChannels";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cfg {
    channel_style: i64,
    show_mode: i64,
}

fn read_in(state: &State) -> Option<Cfg> {
    if !state.is_on(ID) {
        return None;
    }
    let channel_style = state.value(ID, "channelStyle").as_i64().unwrap_or(0);
    let show_mode = state.value(ID, "showMode").as_i64().unwrap_or(0);
    Some(Cfg {
        channel_style,
        show_mode,
    })
}

pub(in crate::ui) fn on() -> bool {
    !plugins::bypassed() && plugins::with(read_in).is_some()
}

pub(in crate::ui) fn should_dim_hidden() -> bool {
    plugins::with(read_in).is_some_and(|c| c.channel_style == 1)
}

pub(in crate::ui) fn replaces_channel_icon() -> bool {
    plugins::with(read_in).is_some_and(|c| c.show_mode == 0)
}

pub(in crate::ui) fn right_side_glyph() -> Option<&'static str> {
    match plugins::with(read_in)?.show_mode {
        1 => Some("clips_eye"),
        2 => Some("channel_private_lock"),
        _ => None,
    }
}

pub(in crate::ui) fn channel_is_hidden_in_guild(
    stores: &dc_state::Stores,
    guild: &Guild,
    channel: &Channel,
) -> bool {
    if channel.kind == ChannelKind::Category {
        return false;
    }
    let Some(me) = stores.me() else {
        return false;
    };
    !permissions::can_in_channel(guild, channel, me, permissions::VIEW_CHANNEL)
}

impl Root {
    pub(in crate::ui) fn current_channel_is_hidden(&self) -> bool {
        if !on() {
            return false;
        }
        let Some(guild) = self.current_guild() else {
            return false;
        };
        let Some(channel) = self.current_channel() else {
            return false;
        };
        channel_is_hidden_in_guild(&self.stores, guild, channel)
    }

    pub(in crate::ui) fn locked_voice_channel_notice(&self, channel: &Channel) -> AnyElement {
        div()
            .id("locked-voice-channel-notice")
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .child(icon("access_lock", 72., "--text-brand"))
            .child(
                div()
                    .text_size(px(24.))
                    .font_weight(FontWeight(700.))
                    .text_color(color("--white"))
                    .child("This is a locked voice channel"),
            )
            .child(
                div()
                    .text_size(px(14.))
                    .text_color(color("--white"))
                    .child(format!(
                        "You do not have permission to join {}.",
                        channel.name
                    )),
            )
            .into_any_element()
    }

    pub(in crate::ui) fn hidden_channel_lock_screen(&self, channel: &Channel) -> AnyElement {
        if channel.kind == ChannelKind::Voice {
            return div()
                .relative()
                .flex_1()
                .h_full()
                .bg(color("--black"))
                .child(self.locked_voice_channel_notice(channel))
                .into_any_element();
        }
        let kind_label = match channel.kind {
            ChannelKind::Other(5) => "announcement",
            ChannelKind::Other(15) => "forum",
            ChannelKind::Voice => "voice",
            ChannelKind::Other(13) => "stage",
            _ => "text",
        };
        let is_vocal = matches!(channel.kind, ChannelKind::Voice | ChannelKind::Other(13));
        let mut details: Vec<String> = Vec::new();
        if let Some(topic) = channel
            .topic
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            details.push(format!("Topic: {topic}"));
        }
        if channel.rate_limit_per_user > 0 {
            details.push(format!("Slowmode: {}s", channel.rate_limit_per_user));
        }
        if is_vocal && channel.user_limit > 0 {
            details.push(format!("User limit: {}", channel.user_limit));
        }
        if channel.nsfw {
            details.push("Age-restricted (NSFW)".to_owned());
        }
        if let Some(guild) = self.current_guild() {
            let role_count = channel
                .overwrites
                .iter()
                .filter(|ow| ow.kind == 0 && (ow.allow & permissions::VIEW_CHANNEL) != 0)
                .count();
            let member_count = channel
                .overwrites
                .iter()
                .filter(|ow| ow.kind == 1 && (ow.allow & permissions::VIEW_CHANNEL) != 0)
                .count();
            if role_count > 0 || member_count > 0 {
                details.push(format!(
                    "Explicit view overrides: {role_count} roles, {member_count} members (Guild: {})",
                    guild.name
                ));
            }
        }
        div()
            .id("hidden-channel-lock-screen")
            .flex_1()
            .h_full()
            .bg(color("--background-base-lower"))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(480.))
                    .px(px(24.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.))
                    .child(icon("channel_private_lock", 48., "--text-muted"))
                    .child(
                        div()
                            .text_size(px(20.))
                            .line_height(px(24.))
                            .font_weight(FontWeight(700.))
                            .text_color(color("--text-strong"))
                            .text_center()
                            .child(format!("This is a hidden {kind_label} channel")),
                    )
                    .child(
                        div()
                            .text_size(px(14.))
                            .line_height(px(18.))
                            .text_color(color("--text-muted"))
                            .text_center()
                            .child(format!(
                                "You do not have permission to view #{} messages.",
                                channel.name
                            )),
                    )
                    .when(!details.is_empty(), |col| {
                        col.child(
                            div()
                                .mt(px(6.))
                                .w_full()
                                .p(px(12.))
                                .rounded(px(8.))
                                .bg(color("--background-surface-higher"))
                                .border_1()
                                .border_color(color("--border-subtle"))
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .children(details.into_iter().map(|line| {
                                    div()
                                        .text_size(px(13.))
                                        .text_color(color("--text-default"))
                                        .child(line)
                                })),
                        )
                    }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_by_default_and_reads_settings() {
        let mut state = State::default();
        assert!(read_in(&state).is_none());
        state.set_enabled(ID, true);
        let cfg = read_in(&state).expect("enabled");
        assert_eq!(cfg.channel_style, 0);
        assert_eq!(cfg.show_mode, 0);
    }
}
