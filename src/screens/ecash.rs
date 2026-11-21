use freya::prelude::*;

use crate::{
    fmt,
    state::Handoff,
    ui::*,
};

const PRESETS: &[u64] = &[100, 1_000, 5_000, 21_000];

#[derive(Clone, PartialEq)]
enum Sent {
    Asking,
    Notes(String, u64),
    Failed(String),
}

/// Ecash out of the wallet as notes to hand to someone in the same federation.
#[derive(PartialEq)]
pub struct SendEcashScreen;

impl Component for SendEcashScreen {
    fn render(&self) -> impl IntoElement {
        let engine = use_engine();
        let refresh = use_refresh();
        let wide = use_wide();
        let amount = use_state(|| 0u64);
        let mut sent = use_state(|| Sent::Asking);
        let mut busy = use_state(|| false);

        let balance = use_future({
            let engine = engine.clone();
            move || {
                let _ = refresh();
                let engine = engine.clone();
                async move { engine.summary().await }
            }
        });
        let available = match &*balance.state() {
            FutureState::Fulfilled(Ok(Some(summary))) => Some(summary.balance_sat),
            _ => None,
        };

        let make = move |_| {
            if amount() == 0 || busy() {
                return;
            }
            busy.set(true);
            let (engine, sats) = (engine.clone(), amount());
            spawn(async move {
                match engine.send_ecash(sats).await {
                    Ok(notes) => {
                        bump(refresh);
                        sent.set(Sent::Notes(notes, sats));
                    }
                    Err(e) => sent.set(Sent::Failed(e)),
                }
                busy.set(false);
            });
        };

        let colors = palette();
        let body: Element = match sent.read().clone() {
            Sent::Asking => form(
                rect()
                    .width(Size::fill())
                    .spacing(16.)
                    .child(AmountKeypad {
                        amount,
                        presets: PRESETS,
                        available,
                    })
                    .child(
                        wide_button(if busy() { "Making the notes…" } else { "Create notes" })
                            .filled()
                            .enabled(amount() > 0 && !busy())
                            .on_press(make),
                    ),
            )
            .into_element(),
            Sent::Notes(notes, sats) => columns(
                wide,
                QrCard { data: notes },
                rect()
                    .width(Size::fill())
                    .spacing(12.)
                    .child(
                        label()
                            .font_size(32.)
                            .font_weight(FontWeight::BOLD)
                            .text(fmt::sats(sats)),
                    )
                    .child(
                        label()
                            .color(colors.text_secondary)
                            .text("Ecash notes are money: whoever has them can redeem them in this federation. They stay in the activity list until then."),
                    )
                    .child(done("Notes created", None)),
            )
            .into_element(),
            Sent::Failed(error) => form(failed(error, move || sent.set(Sent::Asking))).into_element(),
        };

        page("Send ecash", true, body)
    }
}

/// Notes somebody gave, reissued into the wallet.
#[derive(PartialEq)]
pub struct ReceiveEcashScreen;

impl Component for ReceiveEcashScreen {
    fn render(&self) -> impl IntoElement {
        let engine = use_engine();
        let refresh = use_refresh();
        let mut handoff = use_consume::<Handoff>().0;
        let mut notes = use_state(|| handoff.write().take().unwrap_or_default());
        let mut busy = use_state(|| false);
        let mut result = use_state(|| None::<Result<u64, String>>);

        let redeem = move |_| {
            let text = notes.read().trim().to_owned();
            if text.is_empty() || busy() {
                return;
            }
            busy.set(true);
            result.set(None);
            let engine = engine.clone();
            spawn(async move {
                let outcome = engine.receive_ecash(&text).await;
                if outcome.is_ok() {
                    notes.set(String::new());
                    bump(refresh);
                }
                result.set(Some(outcome));
                busy.set(false);
            });
        };

        let outcome: Option<Element> = result.read().clone().map(|r| match r {
            Ok(sats) => notice(format!("Received {}", fmt::sats(sats)), POSITIVE).into_element(),
            Err(e) => notice(e, NEGATIVE).into_element(),
        });

        page(
            "Receive ecash",
            true,
            form(
                rect()
                    .width(Size::fill())
                    .spacing(12.)
                    .child(PasteInput {
                        value: notes,
                        placeholder: "Ecash notes (fedimint…)",
                    })
                    .maybe_child(outcome)
                    .child(
                        wide_button(if busy() { "Redeeming…" } else { "Redeem" })
                            .filled()
                            .enabled(!notes.read().trim().is_empty() && !busy())
                            .on_press(redeem),
                    ),
            ),
        )
    }
}
