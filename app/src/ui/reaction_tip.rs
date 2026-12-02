//! The popout over a reaction pill (module 30492 `e_` for the text, `eT` for the box, CSS `reactionTooltip_5l5ajC`
//! in module 912842). It names the first three reactors and counts the rest.

use dc_state::{Id, Reaction, User};
use gpui::{AnyElement, IntoElement, ParentElement, Styled, StyledImage, div, img, px};

/// How long the pointer rests on a pill before the popout opens (`setTimeout(..., 500)` in module 30492).
pub(super) const DELAY_MS: u64 = 500;
/// The same for a super reaction's pill (`t?750:500`).
pub(super) const BURST_DELAY_MS: u64 = 750;
/// The most reactors the popout names (`take(3)`).
pub(super) const NAMED: usize = 3;

/// The emoji's name as the popout writes it (`b3` in module 815807): `:name:` for a custom emoji, the first
/// shortcode of a unicode one.
pub(super) fn emoji_label(name: &str, custom: bool) -> String {
    if custom {
        return format!(":{name}:");
    }
    let plain = |text: &str| text.replace('\u{fe0f}', "");
    dc_tokens::emoji_data::EMOJIS
        .iter()
        .find(|emoji| plain(emoji.surrogates) == plain(name))
        .and_then(|emoji| emoji.names.first())
        .map_or_else(|| name.to_owned(), |first| format!(":{first}:"))
}

/// The route's first reactors, as display names.
pub(super) fn names_with(
    body: &serde_json::Value,
    mut format_name: impl FnMut(&User) -> Option<String>,
) -> Vec<String> {
    body.as_array()
        .into_iter()
        .flatten()
        .filter_map(User::from_value)
        .take(NAMED)
        .map(|user| format_name(&user).unwrap_or_else(|| user.display_name().to_owned()))
        .collect()
}

/// The sentence for `names` and the reaction's `count` (the `reactionTooltip*` strings, or their super reaction
/// forms for a `burst` pill): one to three names, then "and N other(s)" for everyone else. Nothing when no name is
/// known.
pub(super) fn text(label: &str, names: &[String], count: usize, burst: bool) -> Option<String> {
    let n = count.saturating_sub(names.len());
    Some(match (names, n, burst) {
        ([], _, _) => return None,
        ([a], 0, false) => dc_intl::t!("Oro30L", emojiName = label, a = a),
        ([a], _, false) => dc_intl::t!("mXild1", emojiName = label, a = a, n = n),
        ([a, b], 0, false) => dc_intl::t!("p+0jvt", emojiName = label, a = a, b = b),
        ([a, b], _, false) => dc_intl::t!("UWGs2n", emojiName = label, a = a, b = b, n = n),
        ([a, b, c, ..], 0, false) => {
            dc_intl::t!("bbPMcR", emojiName = label, a = a, b = b, c = c)
        }
        ([a, b, c, ..], _, false) => {
            dc_intl::t!("UnXdX/", emojiName = label, a = a, b = b, c = c, n = n)
        }
        ([a], 0, true) => dc_intl::t!("z4q3+w", emojiName = label, a = a),
        ([a], _, true) => dc_intl::t!("u/03eN", emojiName = label, a = a, n = n),
        ([a, b], 0, true) => dc_intl::t!("R2HykW", emojiName = label, a = a, b = b),
        ([a, b], _, true) => dc_intl::t!("T4EYUu", emojiName = label, a = a, b = b, n = n),
        ([a, b, c, ..], 0, true) => dc_intl::t!("sNl6XR", emojiName = label, a = a, b = b, c = c),
        ([a, b, c, ..], _, true) => {
            dc_intl::t!("M8bwl+", emojiName = label, a = a, b = b, c = c, n = n)
        }
    })
}

/// The line under a super reaction's popout (module 30492 `eT`): what the account did, or may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BurstPrompt {
    /// "You've sent this Super Reaction", with the Nitro mark for a subscriber.
    Sent { premium: bool },
    /// "Add Super Reaction", for a subscriber.
    Add,
    /// The Nitro upsell line, for everyone else.
    Upsell,
}

impl BurstPrompt {
    pub(super) fn of(me_burst: bool, premium: bool) -> Self {
        if me_burst {
            Self::Sent { premium }
        } else if premium {
            Self::Add
        } else {
            Self::Upsell
        }
    }
}

/// Custom emoji share the picker and inline-message cache by ID.
pub(super) fn image_key(name: &str, id: Option<Id>) -> String {
    match id {
        Some(id) => super::cdn::custom_emoji_key(id, false),
        None => format!("emoji:{name}"),
    }
}

fn image_url(name: &str, id: Option<Id>) -> Option<String> {
    match id {
        Some(id) => Some(super::cdn::custom_emoji_url(id, false)),
        None => dc_tokens::emoji_file(name)
            .map(|file| format!("{}/assets/{file}", dc_proto::pin::WEBAPP_ORIGIN)),
    }
}

pub(super) fn image_source(name: &str, id: Option<Id>) -> Option<(String, String)> {
    Some((image_key(name, id), image_url(name, id)?))
}

/// Keep a name in the chip while a custom image loads. Unicode emoji with an asset retain their loading state.
fn emoji_text_fallback(name: &str, custom: bool, has_file: bool, failed: bool) -> Option<&str> {
    (custom || !has_file || failed).then_some(name)
}

fn fallback_element(text: String, side: f32, max_width: f32, custom: bool) -> AnyElement {
    div()
        .max_w(px(max_width))
        .text_size(px(if custom { 12. } else { side }))
        .line_height(px(side))
        .truncate()
        .text_color(super::color("--text-default"))
        .child(if custom { format!(":{text}:") } else { text })
        .into_any_element()
}

impl super::Root {
    /// The reaction's picture or name. Queue a draw-side request for reactions that arrived after prefetch.
    pub(super) fn reaction_emoji(
        &self,
        reaction: &Reaction,
        side: f32,
        max_width: f32,
    ) -> AnyElement {
        let name = &reaction.name;
        let id = reaction.emoji_id;
        let custom = id.is_some();
        let key = image_key(name, id);
        let animate = self.pref_on("animate_emojis", true) && !super::motion::reduced();
        let scale = self.ui_scale.get().max(1.);
        let pixels = (side * scale).round().max(1.) as u32;
        let art = if let Some(image) = self.images.get(&key).cloned() {
            if animate && super::gif_tiles::animated(image.bytes()) {
                Some(self.media_tile_weak(
                    &format!("reaction-pill-{key}"),
                    image,
                    super::gif_tiles::TileLook {
                        pixels: (pixels, pixels),
                        radius: 0.,
                        cover: false,
                        post: None,
                        wanted: true,
                    },
                ))
            } else {
                let name = name.clone();
                Some(
                    img(image)
                        .size(px(side))
                        .with_fallback(move || {
                            fallback_element(name.clone(), side, max_width, custom)
                        })
                        .into_any_element(),
                )
            }
        } else {
            let url = image_url(name, id);
            let fallback = emoji_text_fallback(
                name,
                id.is_some(),
                url.is_some(),
                self.image_has_failed(&key),
            )
            .map(|text| fallback_element(text.to_owned(), side, max_width, custom));
            if !self.requested.contains(&key)
                && let Some(url) = url
            {
                self.images.want(key, url);
            }
            fallback
        };
        div()
            .relative()
            .h(px(side))
            .min_w(px(side))
            .max_w(px(max_width))
            .flex_none()
            .overflow_hidden()
            .children(art)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn a_missing_emoji_picture_leaves_its_name() {
        // A unicode emoji without a file is text from the start.
        assert_eq!(emoji_text_fallback("x", false, false, false), Some("x"));
        // Pending Unicode images keep their existing loading state. Custom reactions have a name immediately.
        assert_eq!(emoji_text_fallback("\u{1f499}", false, true, false), None);
        assert_eq!(
            emoji_text_fallback("\u{1f499}", false, true, true),
            Some("\u{1f499}")
        );
        assert_eq!(emoji_text_fallback("blob", true, true, true), Some("blob"));
        assert_eq!(emoji_text_fallback("blob", true, true, false), Some("blob"));
    }

    #[test]
    fn one_name() {
        assert_eq!(
            text(":joy:", &list(&["ada"]), 1, false).as_deref(),
            Some(":joy: reacted by ada")
        );
        assert_eq!(
            text(":joy:", &list(&["ada"]), 2, false).as_deref(),
            Some(":joy: reacted by ada and 1 other")
        );
    }

    #[test]
    fn two_and_three_names() {
        assert_eq!(
            text(":a:", &list(&["x", "y"]), 2, false).as_deref(),
            Some(":a: reacted by x and y")
        );
        assert_eq!(
            text(":a:", &list(&["x", "y"]), 5, false).as_deref(),
            Some(":a: reacted by x, y, and 3 others")
        );
        assert_eq!(
            text(":a:", &list(&["x", "y", "z"]), 3, false).as_deref(),
            Some(":a: reacted by x, y, and z")
        );
        assert_eq!(
            text(":a:", &list(&["x", "y", "z"]), 9, false).as_deref(),
            Some(":a: reacted by x, y, z, and 6 others")
        );
    }

    #[test]
    fn super_reactions_have_their_own_sentences() {
        assert_eq!(
            text(":a:", &list(&["x"]), 1, true).as_deref(),
            Some(":a: Super reacted by x")
        );
        assert_eq!(
            text(":a:", &list(&["x", "y"]), 4, true).as_deref(),
            Some(":a: Super reacted by x, y, and 2 others")
        );
        assert_eq!(
            BurstPrompt::of(true, false),
            BurstPrompt::Sent { premium: false }
        );
        assert_eq!(BurstPrompt::of(false, true), BurstPrompt::Add);
        assert_eq!(BurstPrompt::of(false, false), BurstPrompt::Upsell);
    }

    #[test]
    fn nobody_known_means_no_popout() {
        assert_eq!(text(":a:", &[], 4, false), None);
    }

    #[test]
    fn labels() {
        assert_eq!(emoji_label("blob", true), ":blob:");
        assert_eq!(emoji_label("\u{1f602}", false), ":joy:");
    }
}
