use std::{cell::RefCell, rc::Rc};

use crate::skin::FedcashSkin;
use freya::{icons::lucide, prelude::*};
use freya_cop::{CopEvent, CopSession, CopView, InvoiceOffer, InvoiceRequest};

use crate::{
    engine::{
        Engine, PaymentNotes, PaymentOffer,
        store::{CopSession as StoredSession, CopSessionId, unix_now},
    },
    fmt,
    state::PendingFlow,
    ui::*,
};

/// What the wallet asks the payer, over the page.
#[derive(Clone)]
enum Sheet {
    Pay {
        offer: PaymentOffer,
    },
    /// The server offers money.
    Receive {
        request: InvoiceRequest,
        /// The federation in use, if one is open: Cassis routes the payment to it.
        federation: Option<String>,
    },
    Message(Result<String, String>),
}

/// An order flow: the server's page, and the wallet's own screens for what it asks to be paid.
#[derive(PartialEq)]
pub struct OrderScreen;

impl Component for OrderScreen {
    fn render(&self) -> impl IntoElement {
        let engine = use_engine();
        let mut pending = use_consume::<PendingFlow>().0;
        let sheet = use_state(|| None::<Sheet>);

        // The session lives as long as this screen: leaving it ends the flow.
        let session = use_hook({
            let engine = engine.clone();
            move || {
                let request = pending.write().take()?;
                let endpoint = engine.peer_endpoint(&request.uri.endpoint);
                let session =
                    CopSession::open_from(&engine.handle(), request.uri, request.session, endpoint);
                remember(&engine, &session);
                Some(Rc::new(RefCell::new(session)))
            }
        });
        let Some(session) = session else {
            return rect()
                .expanded()
                .child(page_header("Order", true))
                .child(
                    rect()
                        .padding(16.)
                        .child(notice("There is no order to open.", NEGATIVE)),
                )
                .into_element();
        };

        let on_event = {
            let (engine, session) = (engine.clone(), session.clone());
            move |event: CopEvent| {
                remember(&engine, &session.borrow());
                handle_event(&engine, sheet, event);
            }
        };

        let (name, endpoint, via_relay) = {
            let mut s = session.borrow_mut();
            let name = s.name();
            (name, s.uri().endpoint.clone(), s.uri().relay.is_some())
        };
        let colors = palette();

        rect()
            .expanded()
            .child(page(
                name.clone().unwrap_or_else(|| "Order".to_owned()),
                true,
                form(
                    rect()
                        .width(Size::fill())
                        .spacing(14.)
                        .child(
                            // What identifies a server is its key, not what it calls itself.
                            rect()
                                .horizontal()
                                .width(Size::fill())
                                .spacing(8.)
                                .cross_align(Alignment::center())
                                .child(icon(lucide::shield_check(), 16., colors.text_secondary))
                                .child(
                                    label()
                                        .font_size(12.)
                                        .color(colors.text_secondary)
                                        .max_lines(1)
                                        .text(format!(
                                            "Server {}{}",
                                            fmt::short(&endpoint),
                                            if via_relay { " · custom relay" } else { "" }
                                        )),
                                ),
                        )
                        .child(CopView::new(session.clone(), on_event).skin(FedcashSkin::shared())),
                ),
            ))
            .maybe_child(sheet.read().clone().map(|s| {
                SheetView {
                    sheet: s,
                    state: sheet,
                    session: session.clone(),
                    peer: name,
                }
                .into_element()
            }))
            .into_element()
    }
}

/// Keep the flow in the list of orders, so it can be reopened with the same session.
fn remember(engine: &Engine, session: &CopSession) {
    let stored = StoredSession {
        id: CopSessionId(session.session().to_owned()),
        uri: session.uri().to_string(),
        name: session.uri().name().map(str::to_owned),
        last_opened: unix_now(),
    };
    let _ = engine.db().cop_sessions().upsert(&stored);
}

fn handle_event(engine: &Engine, mut sheet: State<Option<Sheet>>, event: CopEvent) {
    match event {
        CopEvent::Invoice(InvoiceOffer { invoice }) => {
            let engine = engine.clone();
            spawn(async move {
                match engine.offer(invoice).await {
                    Ok(offer) => sheet.set(Some(Sheet::Pay { offer })),
                    Err(e) => sheet.set(Some(Sheet::Message(Err(e)))),
                }
            });
        }
        CopEvent::InvoiceRequest(request) => {
            // Cassis routes the payment, so the federation in use can receive it however the
            // server names the networks it pays on.
            let federation = engine.receiving_federation();
            sheet.set(Some(Sheet::Receive {
                request,
                federation,
            }));
        }
        CopEvent::Closed(_) => {}
    }
}

struct SheetView {
    sheet: Sheet,
    state: State<Option<Sheet>>,
    session: Rc<RefCell<CopSession>>,
    peer: Option<String>,
}

impl PartialEq for SheetView {
    fn eq(&self, other: &Self) -> bool {
        self.sheet == other.sheet
            && self.state == other.state
            && Rc::ptr_eq(&self.session, &other.session)
            && self.peer == other.peer
    }
}

impl PartialEq for Sheet {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Sheet::Pay { offer: a }, Sheet::Pay { offer: b }) => a == b,
            (
                Sheet::Receive {
                    request: a,
                    federation: x,
                },
                Sheet::Receive {
                    request: b,
                    federation: y,
                },
            ) => a == b && x == y,
            (Sheet::Message(a), Sheet::Message(b)) => a == b,
            _ => false,
        }
    }
}

impl Component for SheetView {
    fn render(&self) -> impl IntoElement {
        let mut state = self.state;
        let dismiss = move |_| state.set(None);
        let card = sheet();

        match &self.sheet {
            Sheet::Pay { offer } => overlay(card.child(PayCard {
                offer: offer.clone(),
                state,
                peer: self.peer.clone(),
                cop_session: self.session.borrow().session().to_owned(),
            })),
            Sheet::Receive {
                request,
                federation,
            } => overlay(card.child(ReceiveCard {
                request: request.clone(),
                federation: federation.clone(),
                state,
                session: self.session.clone(),
                peer: self.peer.clone(),
            })),
            Sheet::Message(result) => {
                let (text, color) = match result {
                    Ok(t) => (t.clone(), POSITIVE),
                    Err(e) => (e.clone(), NEGATIVE),
                };
                overlay(
                    card.child(notice(text, color))
                        .child(wide_button("Close").outline().on_press(dismiss)),
                )
            }
        }
    }
}

/// The wallet's payment screen: amount and payee from the invoice, never from the page.
#[derive(PartialEq)]
struct PayCard {
    offer: PaymentOffer,
    state: State<Option<Sheet>>,
    peer: Option<String>,
    cop_session: String,
}

impl Component for PayCard {
    fn render(&self) -> impl IntoElement {
        let engine = use_engine();
        let refresh = use_refresh();
        let colors = palette();
        let mut busy = use_state(|| false);
        let mut state = self.state;
        let offer = self.offer.clone();
        let can_pay = offer.enough && !busy();
        // The sheet can be closed while it pays: the payment continues in the background.
        let status = busy().then(|| {
            status_hero(
                lucide::loader(),
                ACCENT,
                "Payment pending",
                Some(
                    "Locking your coins and paying the invoice. You can close this, the payment \
                     continues in the background."
                        .to_string(),
                ),
            )
        });

        let pay = {
            let (engine, offer) = (engine.clone(), offer.clone());
            let notes = PaymentNotes {
                peer: self.peer.clone(),
                cop_session: Some(self.cop_session.clone()),
            };
            move |_| {
                busy.set(true);
                let (engine, offer, notes) = (engine.clone(), offer.clone(), notes.clone());
                spawn(async move {
                    let outcome = engine.pay(&offer, notes).await;
                    bump(refresh);
                    busy.set(false);
                    state.set(Some(Sheet::Message(outcome.map(|paid| {
                        if paid.fee_sat > 0 {
                            format!(
                                "Paid {} (fee {})",
                                fmt::sats(paid.amount_sat),
                                fmt::sats(paid.fee_sat)
                            )
                        } else {
                            format!("Paid {}", fmt::sats(paid.amount_sat))
                        }
                    }))));
                });
            }
        };

        rect()
            .width(Size::fill())
            .spacing(14.)
            .maybe_child(status)
            .child(
                label()
                    .font_size(13.)
                    .color(colors.text_secondary)
                    .text("Payment request"),
            )
            .child(
                label()
                    .font_size(34.)
                    .font_weight(FontWeight::BOLD)
                    .text(fmt::sats(offer.amount_sat)),
            )
            .child(
                rect()
                    .width(Size::fill())
                    .child(kv_row("To", fmt::short(&offer.payee)))
                    .maybe_child(
                        offer
                            .description
                            .clone()
                            .map(|d| kv_row("Description", d).into_element()),
                    )
                    .child(kv_row("Expires", fmt::when(offer.expires_at))),
            )
            .child(match &offer.federation {
                None => notice("Open a federation to pay from first.", NEGATIVE).into_element(),
                Some(name) => rect()
                    .horizontal()
                    .width(Size::fill())
                    .content(Content::flex())
                    .padding((10., 12.))
                    .spacing(8.)
                    .corner_radius(12.)
                    .background(colors.surface_tertiary)
                    .child(icon(lucide::landmark(), 16., ACCENT))
                    .child(
                        label()
                            .width(Size::flex(1.))
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis)
                            .text(name.clone()),
                    )
                    .child(
                        label()
                            .color(if offer.enough {
                                colors.text_secondary
                            } else {
                                NEGATIVE
                            })
                            .text(if offer.enough {
                                fmt::sats(offer.balance_sat)
                            } else {
                                format!("{} · not enough", fmt::sats(offer.balance_sat))
                            }),
                    )
                    .into_element(),
            })
            .child(action_rows(vec![
                wide_button(if busy() { "Paying…" } else { "Pay" })
                    .filled()
                    .enabled(can_pay)
                    .on_press(pay)
                    .into_element(),
                wide_button(if busy() { "Close" } else { "Not now" })
                    .flat()
                    .on_press(move |_| state.set(None))
                    .into_element(),
            ]))
    }
}

/// The server offers money: the wallet makes an invoice for it, if the payer accepts.
struct ReceiveCard {
    request: InvoiceRequest,
    federation: Option<String>,
    state: State<Option<Sheet>>,
    session: Rc<RefCell<CopSession>>,
    peer: Option<String>,
}

impl PartialEq for ReceiveCard {
    fn eq(&self, other: &Self) -> bool {
        self.request == other.request
            && self.federation == other.federation
            && self.state == other.state
            && Rc::ptr_eq(&self.session, &other.session)
            && self.peer == other.peer
    }
}

impl Component for ReceiveCard {
    fn render(&self) -> impl IntoElement {
        let engine = use_engine();
        let refresh = use_refresh();
        let colors = palette();
        let mut busy = use_state(|| false);
        let mut state = self.state;
        let request = self.request.clone();

        let accept = {
            let (engine, request, session, peer) = (
                engine.clone(),
                request.clone(),
                self.session.clone(),
                self.peer.clone(),
            );
            move |_| {
                busy.set(true);
                let (engine, request, session, peer) = (
                    engine.clone(),
                    request.clone(),
                    session.clone(),
                    peer.clone(),
                );
                spawn(async move {
                    let outcome = engine
                        .invoice_for_offer(
                            request.amount_sat,
                            request.description.clone(),
                            None,
                            peer,
                        )
                        .await;
                    bump(refresh);
                    busy.set(false);
                    state.set(Some(Sheet::Message(outcome.map(|invoice| {
                        session.borrow_mut().send_invoice(invoice);
                        format!(
                            "Invoice sent. {} will arrive when the server pays it.",
                            fmt::sats(request.amount_sat)
                        )
                    }))));
                });
            }
        };

        rect()
            .width(Size::fill())
            .spacing(14.)
            .child(
                label()
                    .font_size(13.)
                    .color(colors.text_secondary)
                    .text("The server offers you"),
            )
            .child(
                label()
                    .font_size(34.)
                    .font_weight(FontWeight::BOLD)
                    .color(POSITIVE)
                    .text(fmt::sats(request.amount_sat)),
            )
            .maybe_child(
                request
                    .description
                    .clone()
                    .map(|d| kv_row("Description", d).into_element()),
            )
            .child(match &self.federation {
                None => notice("Open a federation to receive first.", NEGATIVE).into_element(),
                Some(name) => kv_row("Received at", name.clone()).into_element(),
            })
            .child(
                wide_button(if busy() {
                    "Making the invoice…"
                } else {
                    "Accept"
                })
                .filled()
                .enabled(self.federation.is_some() && !busy())
                .on_press(accept),
            )
            .child(
                wide_button("Decline")
                    .flat()
                    .enabled(!busy())
                    .on_press(move |_| state.set(None)),
            )
    }
}
