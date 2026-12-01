//! Collectibles Shop Buy & Send a Gift Checkout flow (modules `44120`, `141393`, `773882`,
//! `998035`): Gift customization (recipient search + validation, custom message, soundboard
//! effect, emoji confetti), Review (live `GET /store/skus/{sku}/purchase` invoice preview,
//! currency picker, saved payment sources, legal fine print), Add Payment Method browser
//! handoff, `100027` email verification, `100029`/3DS authentication, and confirmation modals.

use super::data::{self, OtpInvoicePreview, Product, PurchaseError, SkuGiftInfoOptions, SkuPurchaseParams};
use crate::editor::{Editor, EditorEvent};
use crate::net::Request;
use crate::parity::Parity;
use crate::ui::nitro_purchase::{
    DEFAULT_GIFT_MESSAGE, GIFT_MESSAGE_LIMIT, GiftConfetti, GiftSound, characters_left,
};
use crate::ui::settings::billing::purchase_token;
use crate::ui::settings::payment_sources::{PaymentSource, kind as ps_kind, sources_of};
use crate::ui::shop::checkout_review::{
    CheckoutMethod, LegalFinePrintVariant, format_currency_option, payment_modal_lock_badge,
    render_awaiting_authentication_body, render_purchase_legal_fine_print, review_cta_label,
    should_show_currency_select,
};
use super::text;
use crate::ui::{Root, cdn, color, editor_style, icon};
use dc_state::User;
use gpui::{
    AnyElement, Context, Entity, IntoElement, ScrollHandle, SharedString, Subscription, Window,
    div, img, prelude::*, px,
};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FiatStep {
    GiftCustomization,
    Review,
    AddPaymentHandoff,
    AwaitingEmailAuth,
    AwaitingAuthentication,
    ConfirmSelf,
    ConfirmGift,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RecipientValidity {
    Idle,
    Checking,
    Valid,
    Invalid,
}

pub(crate) struct FiatCheckout {
    pub sku: String,
    pub gift: bool,
    pub step: FiatStep,
    pub load_id: String,
    pub purchase_token: String,
    pub recipient_id: Option<dc_state::Id>,
    pub recipient_validity: RecipientValidity,
    pub recipient_dropdown_open: bool,
    pub recipient_filter: Option<Entity<Editor>>,
    pub recipient_filter_sub: Option<Subscription>,
    pub gift_message: Option<Entity<Editor>>,
    pub gift_message_sub: Option<Subscription>,
    pub sound: Option<GiftSound>,
    pub confetti: Option<GiftConfetti>,
    pub payment_source_id: Option<String>,
    pub payment_dropdown_open: bool,
    pub currency: Option<String>,
    pub currency_dropdown_open: bool,
    pub invoice: Option<OtpInvoicePreview>,
    pub invoice_loading: bool,
    pub submitting: bool,
    pub error: Option<String>,
    pub auth_redirect_url: Option<String>,
    pub resent_notice: bool,
    pub gift_code: Option<String>,
    pub copied_gift_link: bool,
    pub scroll: ScrollHandle,
}

impl FiatCheckout {
    pub(crate) fn new(sku: String, gift: bool, payment_source_id: Option<String>) -> Self {
        Self {
            sku,
            gift,
            step: if gift {
                FiatStep::GiftCustomization
            } else {
                FiatStep::Review
            },
            load_id: uuid::Uuid::new_v4().to_string(),
            purchase_token: purchase_token(),
            recipient_id: None,
            recipient_validity: RecipientValidity::Idle,
            recipient_dropdown_open: false,
            recipient_filter: None,
            recipient_filter_sub: None,
            gift_message: None,
            gift_message_sub: None,
            sound: None,
            confetti: None,
            payment_source_id,
            payment_dropdown_open: false,
            currency: None,
            currency_dropdown_open: false,
            invoice: None,
            invoice_loading: false,
            submitting: false,
            error: None,
            auth_redirect_url: None,
            resent_notice: false,
            gift_code: None,
            copied_gift_link: false,
            scroll: ScrollHandle::new(),
        }
    }
}

pub(crate) fn checkout_method_for_kind(kind: u64) -> Option<CheckoutMethod> {
    match kind {
        ps_kind::CARD => Some(CheckoutMethod::Card),
        ps_kind::PAYPAL => Some(CheckoutMethod::PayPal),
        ps_kind::SOFORT | ps_kind::SEPA_DEBIT => Some(CheckoutMethod::Sofort),
        ps_kind::GIROPAY => Some(CheckoutMethod::Giropay),
        ps_kind::PRZELEWY24 => Some(CheckoutMethod::Przelewy24),
        ps_kind::PAYSAFE_CARD => Some(CheckoutMethod::Paysafecard),
        ps_kind::GCASH => Some(CheckoutMethod::GCash),
        ps_kind::GRABPAY_MY => Some(CheckoutMethod::GrabPay),
        ps_kind::MOMO_WALLET => Some(CheckoutMethod::MoMoWallet),
        ps_kind::VENMO => Some(CheckoutMethod::Venmo),
        ps_kind::GOPAY_WALLET => Some(CheckoutMethod::GoPay),
        ps_kind::KAKAOPAY => Some(CheckoutMethod::KaKaoPay),
        ps_kind::BANCONTACT => Some(CheckoutMethod::Bancontact),
        ps_kind::EPS => Some(CheckoutMethod::Eps),
        ps_kind::IDEAL => Some(CheckoutMethod::Ideal),
        ps_kind::CASH_APP => Some(CheckoutMethod::CashAppPay),
        ps_kind::APPLE => Some(CheckoutMethod::Apple),
        ps_kind::PIX => Some(CheckoutMethod::Pix),
        ps_kind::PIX_AUTOMATICO => Some(CheckoutMethod::PixAutomatico),
        _ => None,
    }
}

fn default_payment_source_id(sources: &[PaymentSource]) -> Option<String> {
    sources
        .iter()
        .find(|s| s.is_default && !s.invalid)
        .or_else(|| sources.iter().find(|s| !s.invalid))
        .map(|s| s.id.clone())
}

fn user_display(user: &User) -> String {
    user.global_name
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or(&user.username)
        .to_owned()
}

fn small_button(
    id: &'static str,
    label: String,
    primary: bool,
    disabled: bool,
    cx: &mut Context<Root>,
    on_click: impl Fn(&mut Root, &mut Window, &mut Context<Root>) + 'static,
) -> AnyElement {
    let (bg, hover_bg, fg) = if primary {
        ("--background-brand", "--brand-560", "--white")
    } else {
        (
            "--control-secondary-background-default",
            "--control-secondary-background-hover",
            "--text-strong",
        )
    };
    let mut btn = div()
        .id(id)
        .h(px(38.))
        .px(px(16.))
        .rounded(px(8.))
        .bg(color(bg))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.));
    if disabled {
        btn = btn.opacity(0.5);
    } else {
        btn = btn
            .cursor_pointer()
            .hover(move |style| style.bg(color(hover_bg)))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                on_click(this, window, cx);
            }));
    }
    btn.child(text(14., 18., 600., fg).child(label))
        .into_any_element()
}

impl Root {
    /// Opens the fiat Buy or Send a Gift checkout modal, optionally pre-selecting `recipient_id`.
    pub(super) fn shop_open_fiat_checkout_for(
        &mut self,
        sku: &str,
        gift: bool,
        recipient_id: Option<dc_state::Id>,
        cx: &mut Context<Self>,
    ) {
        self.request_billing();
        if self.nitro.sources.is_none() {
            self.refresh_payment_sources();
        }
        let sources = sources_of(self.nitro.sources.as_ref());
        let selected_source = default_payment_source_id(&sources);
        let mut checkout = FiatCheckout::new(sku.to_owned(), gift, selected_source);

        if gift {
            let filter_editor = cx.new(|cx| {
                let mut editor = Editor::new(editor_style(), cx);
                editor.set_single_line(true);
                editor.set_placeholder(dc_intl::t("R0vK0N").to_owned());
                editor.set_reports_all_edits(true);
                editor
            });
            let filter_sub = cx.subscribe(&filter_editor, |this, _, event: &EditorEvent, cx| {
                match event {
                    EditorEvent::Edited => cx.notify(),
                    EditorEvent::Cancel => {
                        this.shop_escape_checkout(cx);
                    }
                    EditorEvent::Submit(_) => {}
                }
            });
            let msg_editor = cx.new(|cx| {
                let mut style = editor_style();
                style.text = super::super::hsla("--text-strong");
                let mut editor = Editor::new(style, cx);
                editor.set_max_utf16(GIFT_MESSAGE_LIMIT);
                editor.set_reports_all_edits(true);
                editor.set_text(DEFAULT_GIFT_MESSAGE);
                editor
            });
            let msg_sub = cx.subscribe(&msg_editor, |this, _, event: &EditorEvent, cx| {
                match event {
                    EditorEvent::Edited => cx.notify(),
                    EditorEvent::Cancel => {
                        this.shop_escape_checkout(cx);
                    }
                    EditorEvent::Submit(_) => {}
                }
            });
            checkout.recipient_filter = Some(filter_editor);
            checkout.recipient_filter_sub = Some(filter_sub);
            checkout.gift_message = Some(msg_editor);
            checkout.gift_message_sub = Some(msg_sub);
        }

        self.shop.fiat_checkout = Some(checkout);
        if gift {
            if let Some(uid) = recipient_id {
                self.shop_checkout_select_recipient(uid, cx);
            }
        } else {
            self.shop_checkout_fetch_preview(cx);
        }
        cx.notify();
    }

    /// Refreshes payment source selection after `nitro:sources` resolves.
    pub(in crate::ui) fn shop_checkout_sources_updated(&mut self, cx: &mut Context<Self>) {
        let sources = sources_of(self.nitro.sources.as_ref());
        let Some(checkout) = self.shop.fiat_checkout.as_mut() else {
            return;
        };
        let current_valid = checkout
            .payment_source_id
            .as_ref()
            .is_some_and(|id| sources.iter().any(|s| &s.id == id && !s.invalid));
        if !current_valid {
            checkout.payment_source_id = default_payment_source_id(&sources);
        }
        let should_fetch_preview = checkout.step == FiatStep::AddPaymentHandoff
            && checkout.payment_source_id.is_some();
        if should_fetch_preview {
            checkout.step = FiatStep::Review;
            checkout.error = None;
            self.shop_checkout_fetch_preview(cx);
        }
        cx.notify();
    }

    fn shop_checkout_select_recipient(&mut self, user_id: dc_state::Id, cx: &mut Context<Self>) {
        let Some(checkout) = self.shop.fiat_checkout.as_mut() else {
            return;
        };
        checkout.recipient_id = Some(user_id);
        checkout.recipient_dropdown_open = false;
        checkout.recipient_validity = RecipientValidity::Checking;
        checkout.error = None;
        let sku = checkout.sku.clone();
        let _ = self.requests.send(Request::Rest {
            key: Some(format!("shop:checkout:recipient:{sku}:{user_id}")),
            method: reqwest::Method::GET,
            route: data::validate_gift_recipient_route(&sku, user_id),
            body: None,
        });
        cx.notify();
    }

    fn shop_checkout_fetch_preview(&mut self, cx: &mut Context<Self>) {
        let Some(checkout) = self.shop.fiat_checkout.as_mut() else {
            return;
        };
        checkout.invoice_loading = true;
        checkout.error = None;
        let sku = checkout.sku.clone();
        let route = data::sku_purchase_preview_route(
            &sku,
            checkout.gift,
            checkout.payment_source_id.as_deref(),
            checkout.currency.as_deref(),
        );
        let _ = self.requests.send(Request::Rest {
            key: Some(format!("shop:checkout:preview:{sku}")),
            method: reqwest::Method::GET,
            route,
            body: None,
        });
        cx.notify();
    }

    fn shop_checkout_submit(&mut self, cx: &mut Context<Self>) {
        let sources = sources_of(self.nitro.sources.as_ref());
        let nitro = self.shop_has_nitro();
        let Some(checkout) = self.shop.fiat_checkout.as_ref() else {
            return;
        };
        let sku = checkout.sku.clone();
        let selected_source = checkout
            .payment_source_id
            .as_ref()
            .and_then(|id| sources.iter().find(|s| &s.id == id))
            .cloned();

        let Some(source) = selected_source else {
            if let Some(checkout) = self.shop.fiat_checkout.as_mut() {
                checkout.step = FiatStep::AddPaymentHandoff;
                checkout.error = None;
            }
            self.open_billing_browser_handoff("/billing/payment-sources/create");
            cx.notify();
            return;
        };
        if source.invalid {
            if let Some(checkout) = self.shop.fiat_checkout.as_mut() {
                checkout.error = Some(
                    "Selected payment method is invalid. Please select or add another payment method."
                        .to_owned(),
                );
            }
            cx.notify();
            return;
        }
        if !data::supports_direct_purchase(source.kind) {
            if let Some(checkout) = self.shop.fiat_checkout.as_mut() {
                checkout.step = FiatStep::AwaitingAuthentication;
                checkout.auth_redirect_url = None;
                checkout.error = None;
            }
            self.open_billing_browser_handoff(&format!("/shop/things/{sku}"));
            cx.notify();
            return;
        }

        let product_price = self
            .shop_product(&sku)
            .and_then(|p| p.fiat_price(nitro).cloned());
        let (expected_amount, expected_currency) = if let Some(inv) = checkout.invoice.as_ref() {
            (inv.total, inv.currency.clone())
        } else if let Some(price) = product_price.as_ref() {
            (
                price.sale_amount.unwrap_or(price.amount),
                price.currency.clone(),
            )
        } else {
            (0, checkout.currency.clone().unwrap_or_else(|| "usd".to_owned()))
        };

        let gift_info = if checkout.gift {
            let Some(recipient_id) = checkout.recipient_id else {
                if let Some(checkout) = self.shop.fiat_checkout.as_mut() {
                    checkout.step = FiatStep::GiftCustomization;
                }
                cx.notify();
                return;
            };
            let custom_message = checkout
                .gift_message
                .as_ref()
                .map(|ed| ed.read(cx).text().to_owned())
                .unwrap_or_default();
            Some(SkuGiftInfoOptions {
                recipient_id,
                custom_message,
                gift_style: Some(1),
                sound_id: checkout.sound.as_ref().map(|s| s.id.clone()),
                emoji_id: checkout.confetti.as_ref().and_then(|c| c.id),
                emoji_name: checkout
                    .confetti
                    .as_ref()
                    .map(|c| c.glyph.clone().unwrap_or_else(|| c.name.clone())),
            })
        } else {
            None
        };

        let body = data::sku_purchase_body(&SkuPurchaseParams {
            gift: checkout.gift,
            payment_source_id: &source.id,
            expected_amount,
            expected_currency: &expected_currency,
            purchase_token: &checkout.purchase_token,
            load_id: &checkout.load_id,
            country_code: self.nitro.country_code.as_deref(),
            gift_info: gift_info.as_ref(),
        });
        if let Some(checkout) = self.shop.fiat_checkout.as_mut() {
            checkout.submitting = true;
            checkout.error = None;
        }
        let _ = self.requests.send(Request::Rest {
            key: Some("shop:checkout:purchase".to_owned()),
            method: reqwest::Method::POST,
            route: format!("/store/skus/{sku}/purchase"),
            body: Some(body),
        });
        cx.notify();
    }

    fn shop_checkout_resend_email(&mut self, cx: &mut Context<Self>) {
        let Some(token) = self
            .shop
            .fiat_checkout
            .as_ref()
            .map(|c| c.purchase_token.clone())
        else {
            return;
        };
        if let Some(checkout) = self.shop.fiat_checkout.as_mut() {
            checkout.resent_notice = false;
            checkout.error = None;
        }
        let _ = self.requests.send(Request::Rest {
            key: Some("shop:checkout:resend".to_owned()),
            method: reqwest::Method::POST,
            route: "/store/email/resend-payment-verification".to_owned(),
            body: Some(data::resend_payment_verification_body(&token)),
        });
        cx.notify();
    }

    /// Handles `shop:checkout:*` REST answers (`recipient`, `preview`, `purchase`, `resend`).
    pub(super) fn shop_checkout_fetched(
        &mut self,
        key: &str,
        report: &Value,
        cx: &mut Context<Self>,
    ) {
        let ok = report["ok"] == true;
        let status = report["status"].as_u64().unwrap_or(0) as u16;
        let body = &report["body"];

        if let Some(rest) = key.strip_prefix("shop:checkout:recipient:") {
            if let Some((sku, uid_str)) = rest.split_once(':')
                && let Ok(uid) = uid_str.parse::<dc_state::Id>()
                && let Some(checkout) = self.shop.fiat_checkout.as_mut()
                && checkout.sku == sku
                && checkout.recipient_id == Some(uid)
            {
                checkout.recipient_validity = if ok && body["valid"] == true {
                    RecipientValidity::Valid
                } else {
                    RecipientValidity::Invalid
                };
            }
            cx.notify();
            return;
        }

        if let Some(sku) = key.strip_prefix("shop:checkout:preview:") {
            if let Some(checkout) = self.shop.fiat_checkout.as_mut()
                && checkout.sku == sku
            {
                checkout.invoice_loading = false;
                if ok {
                    if let Some(inv) = data::parse_otp_invoice_preview(body) {
                        if checkout.currency.is_none() {
                            checkout.currency = Some(inv.currency.clone());
                        }
                        checkout.invoice = Some(inv);
                    }
                } else {
                    let PurchaseError::Message(msg) = data::parse_purchase_error(status, body)
                    else {
                        cx.notify();
                        return;
                    };
                    if checkout.step == FiatStep::Review {
                        checkout.error = Some(msg);
                    }
                }
            }
            cx.notify();
            return;
        }

        if key == "shop:checkout:resend" {
            if let Some(checkout) = self.shop.fiat_checkout.as_mut() {
                if ok {
                    checkout.resent_notice = true;
                } else if let PurchaseError::Message(msg) = data::parse_purchase_error(status, body)
                {
                    checkout.error = Some(msg);
                }
            }
            cx.notify();
            return;
        }

        if key == "shop:checkout:purchase" {
            let mut open_url: Option<String> = None;
            let mut refresh_after_success = false;
            if let Some(checkout) = self.shop.fiat_checkout.as_mut() {
                checkout.submitting = false;
                if ok {
                    checkout.error = None;
                    checkout.gift_code = body["gift_code"]
                        .as_str()
                        .or_else(|| body["code"].as_str())
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                    checkout.step = if checkout.gift {
                        FiatStep::ConfirmGift
                    } else {
                        FiatStep::ConfirmSelf
                    };
                    refresh_after_success = true;
                } else {
                    match data::parse_purchase_error(status, body) {
                        PurchaseError::EmailVerificationRequired => {
                            checkout.step = FiatStep::AwaitingEmailAuth;
                            checkout.resent_notice = false;
                        }
                        PurchaseError::RequiresAuthentication { redirect_url } => {
                            open_url = redirect_url.clone();
                            checkout.auth_redirect_url = redirect_url;
                            checkout.step = FiatStep::AwaitingAuthentication;
                        }
                        PurchaseError::Message(msg) => {
                            checkout.error = Some(msg);
                        }
                    }
                }
            }
            #[cfg(not(feature = "capture"))]
            if let Some(url) = open_url {
                cx.open_url(&url);
            }
            #[cfg(feature = "capture")]
            let _ = open_url;
            if refresh_after_success {
                let _ = self.requests.send(Request::Fetch {
                    key: "shop:balance".to_owned(),
                    route: data::BALANCE_ROUTE.to_owned(),
                });
                if let Some(user) = self.stores.current_user.as_ref().map(|u| u.id) {
                    let _ = self.requests.send(Request::Fetch {
                        key: "shop:profile".to_owned(),
                        route: data::own_profile_route(user),
                    });
                }
            }
            cx.notify();
        }
    }

    /// Closes open pickers/dropdowns inside Shop fiat checkout, or the checkout modal itself.
    pub(in crate::ui) fn shop_escape_checkout(&mut self, cx: &mut Context<Self>) -> bool {
        if self.shop.fiat_checkout.is_none() {
            return false;
        }
        if self.soundboard.gift_picker.take().is_some() {
            cx.notify();
            return true;
        }
        if self
            .picker
            .as_ref()
            .is_some_and(|p| p.target == super::super::picker::Target::GiftConfetti)
        {
            self.picker = None;
            cx.notify();
            return true;
        }
        if let Some(checkout) = self.shop.fiat_checkout.as_mut() {
            if checkout.recipient_dropdown_open {
                checkout.recipient_dropdown_open = false;
                cx.notify();
                return true;
            }
            if checkout.payment_dropdown_open {
                checkout.payment_dropdown_open = false;
                cx.notify();
                return true;
            }
            if checkout.currency_dropdown_open {
                checkout.currency_dropdown_open = false;
                cx.notify();
                return true;
            }
        }
        self.shop.fiat_checkout = None;
        cx.notify();
        true
    }

    /// Renders the active Shop fiat Buy / Send a Gift modal over the product detail view.
    pub(super) fn shop_fiat_checkout_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let step = self.shop.fiat_checkout.as_ref()?.step;
        let sku = self.shop.fiat_checkout.as_ref()?.sku.clone();
        let product = self.shop_product(&sku)?;

        match step {
            FiatStep::GiftCustomization => {
                Some(self.shop_checkout_gift_step(&product, window, cx))
            }
            FiatStep::Review => Some(self.shop_checkout_review_step(&product, window, cx)),
            FiatStep::AddPaymentHandoff => Some(self.shop_checkout_add_payment_step(cx)),
            FiatStep::AwaitingEmailAuth => Some(self.shop_checkout_email_auth_step(cx)),
            FiatStep::AwaitingAuthentication => {
                Some(self.shop_checkout_auth_step(cx))
            }
            FiatStep::ConfirmSelf => Some(self.shop_collected(&product, false, window, cx)),
            FiatStep::ConfirmGift => Some(self.shop_checkout_confirm_gift_step(&product, window, cx)),
        }
    }

    fn checkout_shell(
        &self,
        width: f32,
        title: String,
        body: AnyElement,
        footer: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use crate::ui::motion::Posed as _;
        let pose = crate::ui::motion::modal_pose("shop-checkout");
        let panel = div()
            .id("shop-checkout")
            .parity("shop-checkout")
            .occlude()
            .w(px(width))
            .max_h(px(620.))
            .rounded(px(12.))
            .border_1()
            .border_color(color("--border-subtle"))
            .bg(color("--modal-background"))
            .shadow(vec![super::super::shadow_high()])
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px(px(24.))
                    .pt(px(20.))
                    .pb(px(14.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(text(20., 24., 700., "--text-strong").child(title))
                    .child(
                        div()
                            .id("shop-checkout-close")
                            .size(px(28.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|style| style.bg(color("--background-mod-subtle")))
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.soundboard.gift_picker = None;
                                if this.picker.as_ref().is_some_and(|p| {
                                    p.target == super::super::picker::Target::GiftConfetti
                                }) {
                                    this.picker = None;
                                }
                                this.shop.fiat_checkout = None;
                                cx.notify();
                            }))
                            .child(icon("close", 18., "--interactive-icon-default")),
                    ),
            )
            .child(body)
            .child(
                div()
                    .px(px(24.))
                    .py(px(16.))
                    .border_t_1()
                    .border_color(color("--border-subtle"))
                    .bg(color("--background-base-low"))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(footer),
            );
        div()
            .id("shop-checkout-layer")
            .occlude()
            .absolute()
            .inset_0()
            .bg(pose.dim(color("--background-scrim")))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.shop_escape_checkout(cx);
            }))
            .child(panel.posed(pose))
            .into_any_element()
    }

    fn recipient_avatar_badge(&mut self, user: &User, size: f32) -> AnyElement {
        let art = user
            .avatar
            .as_deref()
            .map(|hash| cdn::user_avatar(user.id, hash, 64, false))
            .and_then(|url| self.shop_img(&url));
        let initial = user_display(user)
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .to_string();
        div()
            .flex_none()
            .size(px(size))
            .rounded_full()
            .overflow_hidden()
            .bg(color("--background-brand"))
            .flex()
            .items_center()
            .justify_center()
            .child(match art {
                Some(image) => img(image).size_full().into_any_element(),
                None => text(size * 0.48, size * 0.6, 700., "--white")
                    .child(initial)
                    .into_any_element(),
            })
            .into_any_element()
    }

    fn shop_checkout_gift_step(
        &mut self,
        product: &Product,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (
            recipient_id,
            validity,
            dropdown_open,
            filter_editor,
            msg_editor,
            sound,
            confetti,
        ) = {
            let Some(c) = self.shop.fiat_checkout.as_ref() else {
                return div().into_any_element();
            };
            (
                c.recipient_id,
                c.recipient_validity,
                c.recipient_dropdown_open,
                c.recipient_filter.clone(),
                c.gift_message.clone(),
                c.sound.clone(),
                c.confetti.clone(),
            )
        };

        let friends: Vec<User> = self.stores.friends().into_iter().cloned().collect();
        let selected_friend = recipient_id
            .and_then(|uid| friends.iter().find(|u| u.id == uid).cloned())
            .or_else(|| recipient_id.and_then(|uid| self.stores.users.get(&uid).cloned()));
        let filter_query = filter_editor
            .as_ref()
            .map(|ed| ed.read(cx).text().trim().to_ascii_lowercase())
            .unwrap_or_default();
        let filtered_friends: Vec<User> = friends
            .into_iter()
            .filter(|user| {
                if filter_query.is_empty() {
                    return true;
                }
                user.username.to_ascii_lowercase().contains(&filter_query)
                    || user_display(user).to_ascii_lowercase().contains(&filter_query)
            })
            .take(30)
            .collect();

        let selected_badge = selected_friend.as_ref().map(|user| {
            let avatar = self.recipient_avatar_badge(user, 22.);
            let name = user_display(user);
            (avatar, name)
        });
        let friend_rows: Vec<(dc_state::Id, AnyElement, String, String)> = if dropdown_open {
            filtered_friends
                .iter()
                .map(|user| {
                    (
                        user.id,
                        self.recipient_avatar_badge(user, 28.),
                        user_display(user),
                        format!("@{}", user.username),
                    )
                })
                .collect()
        } else {
            Vec::new()
        };

        let msg_text = msg_editor
            .as_ref()
            .map(|ed| ed.read(cx).text().to_owned())
            .unwrap_or_default();
        let chars_left = characters_left(&msg_text);
        let nitro = self.shop_has_nitro();
        let price_text = product
            .fiat_price(nitro)
            .map(|p| p.text())
            .unwrap_or_default();
        let preview_art = self.shop_preview(product, "checkout-gift", 210., false, true, window, cx);

        let recipient_selector = div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(text(12., 16., 700., "--text-subtle").child(dc_intl::t("xFn72s")))
            .child(
                div()
                    .id("shop-gift-recipient-select")
                    .h(px(40.))
                    .px(px(12.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(color(if dropdown_open {
                        "--text-link"
                    } else {
                        "--border-subtle"
                    }))
                    .bg(color("--input-background-default"))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        let mut focus_filter = None;
                        if let Some(checkout) = this.shop.fiat_checkout.as_mut() {
                            checkout.recipient_dropdown_open = !checkout.recipient_dropdown_open;
                            if checkout.recipient_dropdown_open {
                                focus_filter = checkout.recipient_filter.clone();
                            }
                        }
                        if let Some(editor) = focus_filter {
                            window.focus(&gpui::Focusable::focus_handle(editor.read(cx), cx), cx);
                        }
                        cx.notify();
                    }))
                    .child(match selected_badge {
                        Some((avatar, name)) => div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(avatar)
                            .child(text(14., 18., 500., "--text-strong").child(name))
                            .into_any_element(),
                        None => text(14., 18., 400., "--text-muted")
                            .child(dc_intl::t("R0vK0N"))
                            .into_any_element(),
                    })
                    .child(icon(
                        if dropdown_open {
                            "clips_chevron_up"
                        } else {
                            "clips_chevron_down"
                        },
                        16.,
                        "--interactive-icon-default",
                    )),
            )
            .when(dropdown_open, |col| {
                col.child(
                    div()
                        .id("shop-gift-recipient-menu")
                        .w_full()
                        .max_h(px(210.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(color("--border-subtle"))
                        .bg(color("--background-surface-highest"))
                        .p(px(6.))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .children(filter_editor.map(|editor| {
                            div()
                                .px(px(8.))
                                .py(px(6.))
                                .rounded(px(6.))
                                .bg(color("--input-background-default"))
                                .child(editor)
                        }))
                        .child(
                            div()
                                .id("shop-gift-recipient-list")
                                .max_h(px(160.))
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .when(friend_rows.is_empty(), |list| {
                                    list.child(
                                        div()
                                            .px(px(8.))
                                            .py(px(10.))
                                            .child(
                                                text(13., 18., 400., "--text-muted")
                                                    .child("No matching friends found."),
                                            ),
                                    )
                                })
                                .children(friend_rows.into_iter().map(
                                    |(uid, avatar, display, tag)| {
                                        div()
                                            .id(SharedString::from(format!(
                                                "shop-gift-friend-{uid}"
                                            )))
                                            .px(px(8.))
                                            .py(px(6.))
                                            .rounded(px(6.))
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(color("--background-mod-subtle")))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.shop_checkout_select_recipient(uid, cx);
                                            }))
                                            .child(avatar)
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .flex()
                                                    .items_baseline()
                                                    .gap(px(6.))
                                                    .child(
                                                        text(14., 18., 500., "--text-strong")
                                                            .child(display),
                                                    )
                                                    .child(
                                                        text(12., 16., 400., "--text-muted")
                                                            .child(tag),
                                                    ),
                                            )
                                    },
                                )),
                        ),
                )
            })
            .children(match validity {
                RecipientValidity::Checking => Some(
                    div()
                        .pt(px(2.))
                        .child(
                            text(12., 16., 500., "--text-muted")
                                .child("Checking recipient eligibility..."),
                        )
                        .into_any_element(),
                ),
                RecipientValidity::Invalid => Some(
                    div()
                        .pt(px(4.))
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(6.))
                        .bg(color("--background-feedback-critical"))
                        .border_1()
                        .border_color(color("--status-danger"))
                        .child(
                            text(12., 16., 500., "--text-feedback-critical")
                                .child(dc_intl::t("4kgVqQ")),
                        )
                        .into_any_element(),
                ),
                _ => None,
            });

        let effect_button = |id: &'static str,
                             glyph: &'static str,
                             label: String,
                             chosen: Option<String>,
                             cx: &mut Context<Self>| {
            div()
                .id(id)
                .relative()
                .flex_1()
                .h(px(34.))
                .px(px(10.))
                .rounded(px(8.))
                .bg(color("--control-secondary-background-default"))
                .hover(|s| s.bg(color("--control-secondary-background-hover")))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .child(icon(glyph, 14., "--icon-strong"))
                .child(
                    text(13., 18., 600., "--text-strong")
                        .child(chosen.unwrap_or(label)),
                )
                .child(self.anchor_probe(id))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    let Some(anchor) = this.tip_anchors.borrow().get(id).copied() else {
                        return;
                    };
                    let at = gpui::point(anchor.left(), anchor.top());
                    if id == "shop-gift-sound-btn" {
                        this.picker = None;
                        this.soundboard_gift_open(at, window, cx);
                    } else {
                        this.soundboard_gift_close(window, cx);
                        this.open_picker(
                            super::super::picker::Target::GiftConfetti,
                            at,
                            window,
                            cx,
                        );
                    }
                    cx.notify();
                }))
        };

        let sound_chip = sound
            .as_ref()
            .map(|s| format!("{} {}", s.emoji.as_deref().unwrap_or("🔊"), s.name));
        let confetti_chip = confetti.as_ref().map(|c| {
            format!(
                "{} {}",
                c.glyph.as_deref().unwrap_or("✨"),
                c.name
            )
        });

        let left_col = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(recipient_selector)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                text(12., 16., 700., "--text-subtle")
                                    .child(dc_intl::t("B3miE8")),
                            )
                            .child(
                                text(12., 16., 500., "--text-muted")
                                    .child(format!("{chars_left}")),
                            ),
                    )
                    .child(
                        div()
                            .min_h(px(74.))
                            .px(px(10.))
                            .py(px(8.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(color("--border-subtle"))
                            .bg(color("--input-background-default"))
                            .children(msg_editor),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(effect_button(
                        "shop-gift-sound-btn",
                        "gift_sound_effect",
                        dc_intl::t("aThJz8").to_owned(),
                        sound_chip,
                        cx,
                    ))
                    .child(effect_button(
                        "shop-gift-confetti-btn",
                        "msg_react",
                        dc_intl::t("Hl2Ige").to_owned(),
                        confetti_chip,
                        cx,
                    )),
            )
            .when(sound.is_some() || confetti.is_some(), |col| {
                col.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .when(sound.is_some(), |row| {
                            row.child(
                                div()
                                    .id("shop-gift-clear-sound")
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(c) = this.shop.fiat_checkout.as_mut() {
                                            c.sound = None;
                                        }
                                        cx.notify();
                                    }))
                                    .child(
                                        text(12., 16., 500., "--text-link")
                                            .child("Clear sound"),
                                    ),
                            )
                        })
                        .when(confetti.is_some(), |row| {
                            row.child(
                                div()
                                    .id("shop-gift-clear-confetti")
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(c) = this.shop.fiat_checkout.as_mut() {
                                            c.confetti = None;
                                        }
                                        cx.notify();
                                    }))
                                    .child(
                                        text(12., 16., 500., "--text-link")
                                            .child("Clear confetti"),
                                    ),
                            )
                        }),
                )
            });

        let right_col = div()
            .flex_none()
            .w(px(270.))
            .p(px(16.))
            .rounded(px(10.))
            .border_1()
            .border_color(color("--border-subtle"))
            .bg(color("--background-base-lower"))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .size(px(210.))
                    .rounded(px(8.))
                    .overflow_hidden()
                    .bg(color("--background-base-lowest"))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(preview_art),
            )
            .child(text(15., 20., 700., "--text-strong").child(product.name.clone()))
            .when(!price_text.is_empty(), |card| {
                card.child(text(14., 18., 600., "--text-default").child(price_text))
            })
            .when(!msg_text.trim().is_empty(), |card| {
                card.child(
                    div()
                        .w_full()
                        .p(px(10.))
                        .rounded(px(8.))
                        .bg(color("--background-surface-higher"))
                        .child(text(12., 16., 400., "--text-muted").child(msg_text)),
                )
            });

        let body = div()
            .px(px(24.))
            .pb(px(20.))
            .flex()
            .gap(px(20.))
            .child(left_col)
            .child(right_col)
            .into_any_element();

        let can_continue = recipient_id.is_some()
            && matches!(validity, RecipientValidity::Valid | RecipientValidity::Checking);
        let back_btn = small_button(
            "shop-gift-back",
            dc_intl::t("13/7kX").to_owned(),
            false,
            false,
            cx,
            |this, _, cx| {
                this.soundboard.gift_picker = None;
                this.shop.fiat_checkout = None;
                cx.notify();
            },
        );
        let next_btn = small_button(
            "shop-gift-next",
            dc_intl::t("XiOHRX").to_owned(),
            true,
            !can_continue,
            cx,
            |this, _, cx| {
                this.soundboard.gift_picker = None;
                if let Some(c) = this.shop.fiat_checkout.as_mut() {
                    c.step = FiatStep::Review;
                    c.error = None;
                }
                this.shop_checkout_fetch_preview(cx);
            },
        );
        let footer = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .child(back_btn)
            .child(next_btn)
            .into_any_element();

        self.checkout_shell(
            740.,
            dc_intl::t("JCFN/y").to_owned(),
            body,
            footer,
            cx,
        )
    }

    fn shop_checkout_review_step(
        &mut self,
        product: &Product,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (
            gift,
            recipient_id,
            payment_source_id,
            payment_open,
            selected_currency,
            currency_open,
            invoice,
            invoice_loading,
            submitting,
            error,
            scroll,
        ) = {
            let Some(c) = self.shop.fiat_checkout.as_ref() else {
                return div().into_any_element();
            };
            (
                c.gift,
                c.recipient_id,
                c.payment_source_id.clone(),
                c.payment_dropdown_open,
                c.currency.clone(),
                c.currency_dropdown_open,
                c.invoice.clone(),
                c.invoice_loading,
                c.submitting,
                c.error.clone(),
                c.scroll.clone(),
            )
        };

        let sources = sources_of(self.nitro.sources.as_ref());
        let selected_source = payment_source_id
            .as_ref()
            .and_then(|id| sources.iter().find(|s| &s.id == id))
            .cloned();
        let selected_method = selected_source
            .as_ref()
            .and_then(|s| checkout_method_for_kind(s.kind));
        let nitro = self.shop_has_nitro();
        let fallback_price = product.fiat_price(nitro);
        let currency = invoice
            .as_ref()
            .map(|i| i.currency.clone())
            .or(selected_currency)
            .or_else(|| fallback_price.as_ref().map(|p| p.currency.clone()))
            .unwrap_or_else(|| "usd".to_owned());

        let (subtotal_text, tax_text, total_text, total_cents) = if let Some(inv) = invoice.as_ref() {
            (
                data::format_minor_amount(inv.subtotal, &inv.currency),
                if inv.tax_inclusive {
                    dc_intl::t("tq+6t/").to_owned()
                } else {
                    data::format_minor_amount(inv.tax, &inv.currency)
                },
                data::format_minor_amount(inv.total, &inv.currency),
                Some(inv.total),
            )
        } else if let Some(price) = fallback_price.as_ref() {
            let amt = price.sale_amount.unwrap_or(price.amount);
            let txt = data::format_minor_amount(amt, &price.currency);
            (txt.clone(), "—".to_owned(), txt, Some(amt))
        } else {
            ("—".to_owned(), "—".to_owned(), "—".to_owned(), None)
        };

        let recipient_name = recipient_id
            .and_then(|uid| self.stores.users.get(&uid))
            .map(user_display);
        let available_currencies = invoice
            .as_ref()
            .map(|i| i.available_currencies.clone())
            .unwrap_or_default();
        let show_currency = should_show_currency_select(&available_currencies, false, false, false);
        let thumb = self.shop_preview(product, "checkout-review", 68., false, true, window, cx);
        let selected_source_row = selected_source
            .as_ref()
            .map(|s| self.payment_source_view(s, false));
        let source_rows: Vec<(PaymentSource, AnyElement)> = if payment_open {
            sources
                .iter()
                .map(|s| (s.clone(), self.payment_source_view(s, false)))
                .collect()
        } else {
            Vec::new()
        };

        let body = div()
            .id("shop-checkout-review-scroll")
            .track_scroll(&scroll)
            .max_h(px(460.))
            .overflow_y_scroll()
            .px(px(24.))
            .pb(px(20.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .when_some(error, |col, err| {
                col.child(
                    div()
                        .w_full()
                        .p(px(10.))
                        .rounded(px(8.))
                        .bg(color("--background-feedback-critical"))
                        .border_1()
                        .border_color(color("--status-danger"))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(icon("circle_info", 16., "--text-feedback-critical"))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(13.))
                                .text_color(color("--text-feedback-critical"))
                                .child(err),
                        ),
                )
            })
            .child(
                div()
                    .p(px(14.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(color("--border-subtle"))
                    .bg(color("--background-base-lower"))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(text(12., 16., 700., "--text-subtle").child(dc_intl::t("eoXh7B")))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex_none()
                                    .size(px(68.))
                                    .rounded(px(8.))
                                    .overflow_hidden()
                                    .bg(color("--background-base-lowest"))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(thumb),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(
                                        text(15., 20., 600., "--text-strong")
                                            .child(product.name.clone()),
                                    )
                                    .when_some(recipient_name, |meta, who| {
                                        meta.child(
                                            text(12., 16., 500., "--text-muted")
                                                .child(format!("{}: {who}", dc_intl::t("xFn72s"))),
                                        )
                                    }),
                            ),
                    )
                    .child(div().h(px(1.)).bg(color("--border-subtle")))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(text(13., 18., 400., "--text-muted").child(dc_intl::tr("Subtotal")))
                            .child(text(13., 18., 500., "--text-default").child(subtotal_text)),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(text(13., 18., 400., "--text-muted").child(dc_intl::t("/I8zmP")))
                            .child(text(13., 18., 500., "--text-default").child(tax_text)),
                    )
                    .child(
                        div()
                            .pt(px(4.))
                            .border_t_1()
                            .border_color(color("--border-subtle"))
                            .flex()
                            .justify_between()
                            .child(text(15., 20., 700., "--text-strong").child(dc_intl::t("Zxav97")))
                            .child(text(15., 20., 700., "--text-strong").child(if invoice_loading {
                                "Calculating...".to_owned()
                            } else {
                                total_text
                            })),
                    ),
            )
            .when(show_currency, |col| {
                col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            text(12., 16., 700., "--text-subtle")
                                .child(dc_intl::t("/AAR02")),
                        )
                        .child(
                            div()
                                .id("shop-checkout-currency-select")
                                .h(px(38.))
                                .px(px(12.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(color("--border-subtle"))
                                .bg(color("--input-background-default"))
                                .flex()
                                .items_center()
                                .justify_between()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(c) = this.shop.fiat_checkout.as_mut() {
                                        c.currency_dropdown_open = !c.currency_dropdown_open;
                                        c.payment_dropdown_open = false;
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    text(13., 18., 500., "--text-strong")
                                        .child(format_currency_option(&currency)),
                                )
                                .child(icon(
                                    "clips_chevron_down",
                                    16.,
                                    "--interactive-icon-default",
                                )),
                        )
                        .when(currency_open, |wrap| {
                            wrap.child(
                                div()
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(color("--border-subtle"))
                                    .bg(color("--background-surface-highest"))
                                    .p(px(4.))
                                    .flex()
                                    .flex_col()
                                    .children(available_currencies.into_iter().map(|code| {
                                        let label = format_currency_option(&code);
                                        div()
                                            .id(SharedString::from(format!(
                                                "shop-checkout-curr-{code}"
                                            )))
                                            .px(px(8.))
                                            .py(px(6.))
                                            .rounded(px(6.))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(color("--background-mod-subtle")))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(c) = this.shop.fiat_checkout.as_mut() {
                                                    c.currency = Some(code.clone());
                                                    c.currency_dropdown_open = false;
                                                }
                                                this.shop_checkout_fetch_preview(cx);
                                            }))
                                            .child(text(13., 18., 500., "--text-strong").child(label))
                                    })),
                            )
                        }),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(text(12., 16., 700., "--text-subtle").child(dc_intl::t("u+Cw58")))
                    .child(match selected_source_row {
                        Some(view) => div()
                            .id("shop-checkout-payment-select")
                            .p(px(10.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(color(if payment_open {
                                "--text-link"
                            } else {
                                "--border-subtle"
                            }))
                            .bg(color("--input-background-default"))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(c) = this.shop.fiat_checkout.as_mut() {
                                    c.payment_dropdown_open = !c.payment_dropdown_open;
                                    c.currency_dropdown_open = false;
                                }
                                cx.notify();
                            }))
                            .child(div().flex_1().min_w_0().child(view))
                            .child(icon(
                                if payment_open {
                                    "clips_chevron_up"
                                } else {
                                    "clips_chevron_down"
                                },
                                16.,
                                "--interactive-icon-default",
                            ))
                            .into_any_element(),
                        None => div()
                            .p(px(12.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(color("--border-subtle"))
                            .bg(color("--background-base-lower"))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        text(14., 18., 600., "--text-strong")
                                            .child(dc_intl::t("eQ2bLp")),
                                    )
                                    .child(
                                        text(12., 16., 400., "--text-muted")
                                            .child(dc_intl::tr("No payment method saved")),
                                    ),
                            )
                            .child(small_button(
                                "shop-checkout-refresh-methods",
                                dc_intl::t("wzzjk9").to_owned(),
                                false,
                                false,
                                cx,
                                |this, _, cx| {
                                    this.refresh_payment_sources();
                                    cx.notify();
                                },
                            ))
                            .into_any_element(),
                    })
                    .when(payment_open, |wrap| {
                        wrap.child(
                            div()
                                .rounded(px(8.))
                                .border_1()
                                .border_color(color("--border-subtle"))
                                .bg(color("--background-surface-highest"))
                                .p(px(6.))
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .children(source_rows.into_iter().map(|(src, view)| {
                                    let sid = src.id.clone();
                                    div()
                                        .id(SharedString::from(format!("shop-checkout-ps-{sid}")))
                                        .p(px(8.))
                                        .rounded(px(6.))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(color("--background-mod-subtle")))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(c) = this.shop.fiat_checkout.as_mut() {
                                                c.payment_source_id = Some(sid.clone());
                                                c.payment_dropdown_open = false;
                                                c.error = None;
                                            }
                                            this.shop_checkout_fetch_preview(cx);
                                        }))
                                        .child(view)
                                }))
                                .child(
                                    div()
                                        .id("shop-checkout-add-new-method")
                                        .p(px(8.))
                                        .rounded(px(6.))
                                        .border_t_1()
                                        .border_color(color("--border-subtle"))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(color("--background-mod-subtle")))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(c) = this.shop.fiat_checkout.as_mut() {
                                                c.payment_dropdown_open = false;
                                                c.step = FiatStep::AddPaymentHandoff;
                                                c.error = None;
                                            }
                                            this.open_billing_browser_handoff(
                                                "/billing/payment-sources/create",
                                            );
                                            cx.notify();
                                        }))
                                        .child(
                                            text(13., 18., 600., "--text-link")
                                                .child(format!("+ {}", dc_intl::t("BLu9EI"))),
                                        ),
                                ),
                        )
                    }),
            )
            .child(render_purchase_legal_fine_print(
                if gift {
                    LegalFinePrintVariant::GiftShop
                } else {
                    LegalFinePrintVariant::Shop
                },
                selected_method,
                &product.name,
            ))
            .into_any_element();

        let back_btn = small_button(
            "shop-checkout-review-back",
            dc_intl::t("13/7kX").to_owned(),
            false,
            submitting,
            cx,
            |this, _, cx| {
                if let Some(c) = this.shop.fiat_checkout.as_mut() {
                    if c.gift {
                        c.step = FiatStep::GiftCustomization;
                        c.error = None;
                    } else {
                        this.shop.fiat_checkout = None;
                    }
                }
                cx.notify();
            },
        );
        let primary_label = if selected_source.is_none() {
            dc_intl::tr("Add Payment Method").to_owned()
        } else if submitting {
            dc_intl::t("jfKTes").to_owned()
        } else {
            review_cta_label(gift, total_cents).to_owned()
        };
        let buy_btn = small_button(
            "shop-checkout-review-submit",
            primary_label,
            true,
            submitting || invoice_loading,
            cx,
            |this, _, cx| {
                this.shop_checkout_submit(cx);
            },
        );
        let footer = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .child(back_btn)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(payment_modal_lock_badge())
                    .child(buy_btn),
            )
            .into_any_element();

        let header = if gift {
            dc_intl::t("JCFN/y").to_owned()
        } else {
            dc_intl::tr("Checkout").to_owned()
        };
        self.checkout_shell(480., header, body, footer, cx)
    }

    fn shop_checkout_add_payment_step(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let body = div()
            .px(px(24.))
            .py(px(16.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(text(14., 20., 400., "--text-default").child(dc_intl::t("xfG7Jp")))
            .child(
                div()
                    .p(px(12.))
                    .rounded(px(8.))
                    .bg(color("--background-base-lower"))
                    .border_1()
                    .border_color(color("--border-subtle"))
                    .child(
                        text(13., 18., 500., "--text-muted")
                            .child("After saving your payment method in Discord Billing, click Refresh below to return to checkout."),
                    ),
            )
            .into_any_element();

        let back = small_button(
            "shop-checkout-addpay-back",
            dc_intl::t("13/7kX").to_owned(),
            false,
            false,
            cx,
            |this, _, cx| {
                if let Some(c) = this.shop.fiat_checkout.as_mut() {
                    c.step = FiatStep::Review;
                }
                cx.notify();
            },
        );
        let open_browser = small_button(
            "shop-checkout-addpay-browser",
            dc_intl::t("4Qvmmj").to_owned(),
            false,
            false,
            cx,
            |this, _, _| {
                this.open_billing_browser_handoff("/billing/payment-sources/create");
            },
        );
        let refresh = small_button(
            "shop-checkout-addpay-refresh",
            dc_intl::t("wzzjk9").to_owned(),
            true,
            false,
            cx,
            |this, _, cx| {
                this.refresh_payment_sources();
                cx.notify();
            },
        );
        let footer = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .child(back)
            .child(div().flex().gap(px(8.)).child(open_browser).child(refresh))
            .into_any_element();

        self.checkout_shell(
            480.,
            dc_intl::tr("Add Payment Method").to_owned(),
            body,
            footer,
            cx,
        )
    }

    fn shop_checkout_email_auth_step(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (resent, error) = self
            .shop
            .fiat_checkout
            .as_ref()
            .map(|c| (c.resent_notice, c.error.clone()))
            .unwrap_or((false, None));

        let body = div()
            .px(px(24.))
            .py(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                text(14., 20., 400., "--text-default").child(
                    "We just sent a verification email to confirm this purchase. Click the link in your email, then return here to complete your order.",
                ),
            )
            .when(resent, |col| {
                col.child(
                    text(13., 18., 600., "--text-feedback-positive")
                        .child("Verification email resent."),
                )
            })
            .when_some(error, |col, err| {
                col.child(text(13., 18., 500., "--text-feedback-critical").child(err))
            })
            .into_any_element();

        let back = small_button(
            "shop-checkout-email-back",
            dc_intl::t("13/7kX").to_owned(),
            false,
            false,
            cx,
            |this, _, cx| {
                if let Some(c) = this.shop.fiat_checkout.as_mut() {
                    c.step = FiatStep::Review;
                }
                cx.notify();
            },
        );
        let resend = small_button(
            "shop-checkout-email-resend",
            dc_intl::t("WnX4J2").to_owned(),
            false,
            false,
            cx,
            |this, _, cx| {
                this.shop_checkout_resend_email(cx);
            },
        );
        let confirm = small_button(
            "shop-checkout-email-confirm",
            dc_intl::t("ExD0Ng").to_owned(),
            true,
            false,
            cx,
            |this, _, cx| {
                if let Some(c) = this.shop.fiat_checkout.as_mut() {
                    c.step = FiatStep::Review;
                }
                this.shop_checkout_submit(cx);
            },
        );
        let footer = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .child(back)
            .child(div().flex().gap(px(8.)).child(resend).child(confirm))
            .into_any_element();

        self.checkout_shell(
            480.,
            dc_intl::t("Q03WWV").to_owned(),
            body,
            footer,
            cx,
        )
    }

    fn shop_checkout_auth_step(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (redirect, error) = self
            .shop
            .fiat_checkout
            .as_ref()
            .map(|c| (c.auth_redirect_url.clone(), c.error.clone()))
            .unwrap_or((None, None));
        let inner = render_awaiting_authentication_body(
            redirect.as_deref(),
            error.as_deref(),
            cx,
        );
        let body = div().px(px(24.)).child(inner).into_any_element();
        let back = small_button(
            "shop-checkout-auth-back",
            dc_intl::t("13/7kX").to_owned(),
            false,
            false,
            cx,
            |this, _, cx| {
                if let Some(c) = this.shop.fiat_checkout.as_mut() {
                    c.step = FiatStep::Review;
                }
                cx.notify();
            },
        );
        let done = small_button(
            "shop-checkout-auth-done",
            dc_intl::tr("Done").to_owned(),
            true,
            false,
            cx,
            |this, _, cx| {
                this.shop.fiat_checkout = None;
                cx.notify();
            },
        );
        let footer = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .child(back)
            .child(done)
            .into_any_element();

        self.checkout_shell(
            480.,
            dc_intl::t("C4HYfy").to_owned(),
            body,
            footer,
            cx,
        )
    }

    fn shop_checkout_confirm_gift_step(
        &mut self,
        product: &Product,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (recipient_id, gift_code, copied) = self
            .shop
            .fiat_checkout
            .as_ref()
            .map(|c| (c.recipient_id, c.gift_code.clone(), c.copied_gift_link))
            .unwrap_or((None, None, false));
        let recipient = recipient_id
            .and_then(|uid| self.stores.users.get(&uid))
            .map(user_display)
            .unwrap_or_else(|| "your friend".to_owned());
        let art = self.shop_preview(product, "collected-gift", 200., false, true, window, cx);

        let body = div()
            .px(px(24.))
            .py(px(20.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .size(px(200.))
                    .rounded(px(10.))
                    .overflow_hidden()
                    .bg(color("--background-base-lowest"))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(art),
            )
            .child(
                text(18., 24., 700., "--text-strong")
                    .child(format!("{} {recipient}!", dc_intl::t("zOmK9N"))),
            )
            .child(text(13., 18., 500., "--text-muted").child(dc_intl::t("/s1xR7")))
            .when_some(gift_code, |col, code| {
                let url = format!("https://discord.gift/{code}");
                let url_copy = url.clone();
                col.child(
                    div()
                        .w_full()
                        .mt(px(4.))
                        .p(px(10.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(color("--border-subtle"))
                        .bg(color("--background-base-lower"))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    text(11., 14., 700., "--text-subtle")
                                        .child(dc_intl::t("/dG4NA")),
                                )
                                .child(text(13., 18., 500., "--text-link").child(url)),
                        )
                        .child(small_button(
                            "shop-checkout-copy-gift-link",
                            dc_intl::t(if copied { "XVvPjU" } else { "OpuAlK" }).to_owned(),
                            true,
                            false,
                            cx,
                            move |this, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    url_copy.clone(),
                                ));
                                if let Some(c) = this.shop.fiat_checkout.as_mut() {
                                    c.copied_gift_link = true;
                                }
                                cx.notify();
                            },
                        )),
                )
            })
            .into_any_element();

        let done = small_button(
            "shop-checkout-gift-done",
            dc_intl::tr("Done").to_owned(),
            true,
            false,
            cx,
            |this, _, cx| {
                this.shop.fiat_checkout = None;
                this.shop.modal = None;
                cx.notify();
            },
        );
        let footer = div()
            .w_full()
            .flex()
            .justify_end()
            .child(done)
            .into_any_element();

        self.checkout_shell(
            480.,
            dc_intl::t("PpoJzt").to_owned(),
            body,
            footer,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::settings::payment_sources::kind;
    use serde_json::json;

    #[test]
    fn all_shop_checkout_intl_keys_resolve() {
        for key in [
            "JCFN/y", "W685+b", "QBnNHq", "eQ2bLp", "XiOHRX", "13/7kX", "Kv6Z4I", "xFn72s",
            "R0vK0N", "B3miE8", "ZkOo1U", "aThJz8", "Hl2Ige", "PpoJzt", "4kgVqQ", "ExD0Ng",
            "ouo4FK", "302tKP", "eoXh7B", "/I8zmP", "Zxav97", "u+Cw58", "BLu9EI", "/AAR02",
            "C4HYfy", "xfG7Jp", "4Qvmmj", "eALkIR", "Q03WWV", "zOmK9N", "/s1xR7", "/dG4NA",
            "OpuAlK", "XVvPjU", "wzzjk9", "tq+6t/", "jfKTes", "WnX4J2",
        ] {
            assert!(dc_intl::has_key(key), "missing dc_intl key: {key}");
        }
    }

    #[test]
    fn checkout_method_for_kind_maps_known_types() {
        assert_eq!(checkout_method_for_kind(kind::CARD), Some(CheckoutMethod::Card));
        assert_eq!(checkout_method_for_kind(kind::PAYPAL), Some(CheckoutMethod::PayPal));
        assert_eq!(checkout_method_for_kind(kind::SEPA_DEBIT), Some(CheckoutMethod::Sofort));
        assert_eq!(checkout_method_for_kind(kind::PIX_AUTOMATICO), Some(CheckoutMethod::PixAutomatico));
        assert_eq!(checkout_method_for_kind(999), None);
    }

    #[test]
    fn fiat_checkout_transitions_and_default_source_selection_work() {
        let sources = sources_of(Some(&json!([
            { "id": "ps_bad", "type": 1, "brand": "visa", "last_4": "0000", "invalid": true, "default": true },
            { "id": "ps_ok", "type": 1, "brand": "mastercard", "last_4": "4242", "invalid": false, "default": false }
        ])));
        assert_eq!(
            default_payment_source_id(&sources),
            Some("ps_ok".to_owned())
        );

        let self_checkout = FiatCheckout::new("100".to_owned(), false, Some("ps_ok".to_owned()));
        assert_eq!(self_checkout.step, FiatStep::Review);

        let gift_checkout = FiatCheckout::new("100".to_owned(), true, None);
        assert_eq!(gift_checkout.step, FiatStep::GiftCustomization);
    }
}
