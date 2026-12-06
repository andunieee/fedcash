use freya::{clipboard::Clipboard, icons::lucide, prelude::*, router::RouterContext};

use crate::{
    app::Route,
    engine::is_invite,
    fmt,
    scan::{VIEWFINDER, Viewfinder},
    state::{FlowRequest, Handoff, PendingFlow},
    ui::*,
};

/// What a scanned or pasted text is for.
#[derive(Debug, PartialEq)]
enum Scanned {
    /// Ecash notes to redeem.
    Notes(String),
    /// An invite code of a federation to join.
    Invite(String),
    /// A bitcoin address to withdraw to.
    Address(String),
    /// A Lightning invoice or address, which the wallet does not pay.
    Lightning,
    /// Anything else: an order (`cop://…` or a web address).
    Order(String),
}

fn classify(raw: &str) -> Scanned {
    let text = raw.trim();
    let lower = text.to_ascii_lowercase();
    // Invite codes and ecash notes can both start with `fedimint`.
    if lower.starts_with("fed1") || lower.starts_with("fedimint:") || is_invite(text) {
        Scanned::Invite(text.to_owned())
    } else if lower.starts_with("fedimint") {
        Scanned::Notes(text.to_owned())
    } else if lower.starts_with("lightning:")
        || lower.starts_with("lnurl")
        || ["lnbc", "lntb", "lnbcrt", "lntbs"]
            .iter()
            .any(|p| lower.starts_with(p))
    {
        Scanned::Lightning
    } else if lower.starts_with("bitcoin:")
        || (["bc1", "tb1", "bcrt1"].iter().any(|p| lower.starts_with(p))
            && !text.contains(['/', '.']))
    {
        Scanned::Address(text.to_owned())
    } else {
        Scanned::Order(text.to_owned())
    }
}

/// Starts the scanner again when a scanned code did not open anything.
fn rescan(from_scan: bool) {
    if from_scan {
        #[cfg(target_os = "android")]
        crate::scanner::resume();
    }
}

/// Where payments start: scan or paste an order, ecash notes, an invite code or a bitcoin address.
/// Orders opened before are listed to be reopened.
#[derive(PartialEq)]
pub struct PayScreen;

impl Component for PayScreen {
    fn render(&self) -> impl IntoElement {
        let engine = use_engine();
        let refresh = use_refresh();
        let wide = use_wide();
        let mut pending_flow = use_consume::<PendingFlow>().0;
        let mut handoff = use_consume::<Handoff>().0;
        let mut input = use_state(String::new);
        let mut busy = use_state(|| false);
        let mut message = use_state(|| None::<Result<String, String>>);

        let open = {
            let engine = engine.clone();
            move |raw: String, from_scan: bool| {
                if raw.trim().is_empty() || busy() {
                    return;
                }
                message.set(None);
                match classify(&raw) {
                    Scanned::Notes(notes) => {
                        busy.set(true);
                        let engine = engine.clone();
                        spawn(async move {
                            let outcome = engine.receive_ecash(&notes).await;
                            if outcome.is_ok() {
                                input.set(String::new());
                                bump(refresh);
                            }
                            message.set(Some(
                                outcome.map(|sats| format!("Received {}", fmt::sats(sats))),
                            ));
                            busy.set(false);
                        });
                    }
                    Scanned::Invite(invite) => {
                        handoff.set(Some(invite));
                        input.set(String::new());
                        let _ = RouterContext::get().replace(Route::Federations);
                    }
                    Scanned::Address(address) => {
                        handoff.set(Some(address));
                        input.set(String::new());
                        let _ = RouterContext::get().push(Route::Withdraw);
                    }
                    Scanned::Lightning => {
                        message.set(Some(Err(
                            "This wallet does not pay over Lightning: ask for a Cassis order instead."
                                .into(),
                        )));
                        rescan(from_scan);
                    }
                    Scanned::Order(text) => {
                        busy.set(true);
                        let engine = engine.clone();
                        spawn(async move {
                            let resolved = engine
                                .run(async move {
                                    freya_cop::resolve(&text).await.map_err(|e| e.to_string())
                                })
                                .await;
                            match resolved {
                                Ok(uri) => {
                                    pending_flow.set(Some(FlowRequest { uri, session: None }));
                                    input.set(String::new());
                                    let _ = RouterContext::get().push(Route::Order);
                                }
                                Err(e) => {
                                    message.set(Some(Err(e)));
                                    rescan(from_scan);
                                }
                            }
                            busy.set(false);
                        });
                    }
                }
            }
        };

        #[cfg(target_os = "android")]
        {
            let mut scan = crate::scanner::use_scan_result();
            let mut open = open.clone();
            use_side_effect(move || {
                let scanned = scan.read().clone();
                if let Some(contents) = scanned {
                    scan.set(None);
                    open(contents, true);
                }
            });
        }

        let recent = use_future({
            let engine = engine.clone();
            move || {
                let _ = refresh();
                let engine = engine.clone();
                async move {
                    let mut flows = engine
                        .db()
                        .cop_sessions()
                        .all()
                        .map_err(|e| e.to_string())?;
                    flows.sort_by_key(|f| std::cmp::Reverse(f.last_opened));
                    flows.truncate(8);
                    Ok::<_, String>(flows)
                }
            }
        });

        let recent_rows: Vec<Element> = match &*recent.read() {
            FutureState::Fulfilled(Ok(flows)) => flows
                .iter()
                .filter_map(|flow| {
                    let uri = freya_cop::CopUri::parse(&flow.uri).ok()?;
                    let session = flow.id.0.clone();
                    let title = flow
                        .name
                        .clone()
                        .unwrap_or_else(|| fmt::short(&uri.endpoint));
                    let colors = palette();
                    Some(
                        rect()
                            .key(session.clone())
                            .horizontal()
                            .width(Size::fill())
                            .content(Content::flex())
                            .padding((10., 0.))
                            .spacing(12.)
                            .cross_align(Alignment::center())
                            .cursor(CursorIcon::Pointer)
                            .on_press(move |_| {
                                pending_flow.set(Some(FlowRequest {
                                    uri: uri.clone(),
                                    session: Some(session.clone()),
                                }));
                                let _ = RouterContext::get().push(Route::Order);
                            })
                            .child(icon_badge(lucide::store(), 38., ACCENT, ACCENT.with_a(36)))
                            .child(
                                rect()
                                    .width(Size::flex(1.))
                                    .child(label().font_size(15.).max_lines(1).text(title))
                                    .child(
                                        label()
                                            .font_size(12.)
                                            .color(colors.text_secondary)
                                            .text(fmt::when(flow.last_opened)),
                                    ),
                            )
                            .into_element(),
                    )
                })
                .collect(),
            _ => Vec::new(),
        };

        let outcome: Option<Rect> = message.read().clone().map(|m| match m {
            Ok(text) => notice(text, POSITIVE),
            Err(e) => notice(e, NEGATIVE),
        });

        let entry = rect()
            .width(Size::fill())
            .spacing(16.)
            .cross_align(Alignment::center())
            .child(Viewfinder {
                size: VIEWFINDER,
            })
            .child(
                label()
                    .color(palette().text_secondary)
                    .text_align(TextAlign::Center)
                    .text("Scan or paste a cop:// order or a web address that publishes one. Ecash notes, invite codes and bitcoin addresses work here too."),
            )
            .child(
                Input::new(input)
                    .width(Size::fill())
                    .placeholder("cop://… · shop.example.com · fedimint… · fed1…")
                    .on_submit({
                        let mut open = open.clone();
                        move |text: String| open(text, false)
                    }),
            )
            .child(
                rect()
                    .horizontal()
                    .width(Size::fill())
                    .content(Content::flex())
                    .spacing(8.)
                    .child(
                        button()
                            .width(Size::flex(1.))
                            .outline()
                            .on_press(move |_| {
                                spawn(async move {
                                    if let Ok(text) = Clipboard::get_text().await {
                                        input.set(text.trim().to_owned());
                                    }
                                });
                            })
                            .child("Paste"),
                    )
                    .child(
                        button()
                            .width(Size::flex(2.))
                            .filled()
                            .enabled(!input.read().trim().is_empty() && !busy())
                            .on_press({
                                let mut open = open.clone();
                                move |_| open(input.read().clone(), false)
                            })
                            .child(if busy() { "Opening…" } else { "Open" }),
                    ),
            )
            .maybe_child(outcome);

        let orders: Element = if recent_rows.is_empty() {
            if wide {
                section(
                    "Recent orders",
                    empty_state("Orders you open are listed here."),
                )
                .into_element()
            } else {
                rect().into_element()
            }
        } else {
            section(
                "Recent orders",
                rect().width(Size::fill()).children(recent_rows),
            )
            .into_element()
        };

        page("Pay", false, columns(wide, entry, orders))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_what_is_scanned() {
        assert_eq!(
            classify("fedimint1qqq"),
            Scanned::Notes("fedimint1qqq".into())
        );
        assert_eq!(
            classify(" fed11qgqzc "),
            Scanned::Invite("fed11qgqzc".into())
        );
        let invite = fedimint_core::invite_code::InviteCode::new(
            "wss://example.com/".parse().unwrap(),
            fedimint_core::PeerId::from(0),
            fedimint_core::config::FederationId::dummy(),
            None,
        );
        let base32 =
            fedimint_core::base32::encode_prefixed(fedimint_core::base32::FEDIMINT_PREFIX, &invite);
        assert_eq!(classify(&base32), Scanned::Invite(base32.clone()));
        let upper = invite.to_string().to_ascii_uppercase();
        assert_eq!(classify(&upper), Scanned::Invite(upper.clone()));
        assert_eq!(classify("lnbc10u1p..."), Scanned::Lightning);
        assert_eq!(classify("LIGHTNING:lnbc1"), Scanned::Lightning);
        assert_eq!(
            classify("bitcoin:bc1qxyz?amount=1"),
            Scanned::Address("bitcoin:bc1qxyz?amount=1".into())
        );
        assert_eq!(classify("tb1qabc"), Scanned::Address("tb1qabc".into()));
        assert_eq!(classify("cop://abc"), Scanned::Order("cop://abc".into()));
        assert_eq!(
            classify("shop.example.com/order"),
            Scanned::Order("shop.example.com/order".into())
        );
    }
}
