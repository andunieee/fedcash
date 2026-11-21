use freya::prelude::*;

use crate::{
    engine::{Deposit, TxStatus},
    fmt,
    state::Handoff,
    ui::*,
};

const PRESETS: &[u64] = &[10_000, 50_000, 100_000, 500_000];

#[derive(Clone, PartialEq)]
enum DepositStage {
    Start,
    Waiting(Deposit),
    Done(u64),
    Failed(String),
}

/// Bitcoin in: the federation gives a peg-in address, and bitcoin confirmed there becomes ecash.
#[derive(PartialEq)]
pub struct DepositScreen;

impl Component for DepositScreen {
    fn render(&self) -> impl IntoElement {
        let engine = use_engine();
        let refresh = use_refresh();
        let wide = use_wide();
        let mut stage = use_state(|| DepositStage::Start);
        let mut busy = use_state(|| false);

        let create = move |_| {
            if busy() {
                return;
            }
            busy.set(true);
            let engine = engine.clone();
            spawn(async move {
                match engine.start_deposit().await {
                    Ok(deposit) => {
                        let id = deposit.id.clone();
                        stage.set(DepositStage::Waiting(deposit));
                        bump(refresh);
                        busy.set(false);
                        match engine.await_activity(&id).await {
                            Ok(row) if row.status == TxStatus::Done => {
                                bump(refresh);
                                stage.set(DepositStage::Done(row.amount_sat));
                            }
                            Ok(row) => stage.set(DepositStage::Failed(
                                row.error.unwrap_or_else(|| "The deposit failed.".into()),
                            )),
                            Err(e) => stage.set(DepositStage::Failed(e)),
                        }
                    }
                    Err(e) => {
                        stage.set(DepositStage::Failed(e));
                        busy.set(false);
                    }
                }
            });
        };

        let colors = palette();
        let body: Element = match stage.read().clone() {
            DepositStage::Start => form(
                rect()
                    .width(Size::fill())
                    .spacing(16.)
                    .child(
                        label()
                            .color(colors.text_secondary)
                            .text("The federation gives you a bitcoin address. Whatever is sent to it becomes ecash once the transaction confirms."),
                    )
                    .child(
                        wide_button(if busy() { "Asking the federation…" } else { "Get an address" })
                            .filled()
                            .enabled(!busy())
                            .on_press(create),
                    ),
            )
            .into_element(),
            DepositStage::Waiting(deposit) => columns(
                wide,
                QrCard {
                    data: deposit.address.clone(),
                },
                rect()
                    .width(Size::fill())
                    .spacing(12.)
                    .child(heading("Waiting for bitcoin"))
                    .child(
                        label()
                            .color(colors.text_secondary)
                            .text("Send bitcoin to this address. The ecash arrives once the federation sees the transaction confirmed."),
                    )
                    .child(
                        label()
                            .color(colors.text_secondary)
                            .text("You can leave this screen: the deposit is in the activity list, and the wallet keeps waiting for it whenever this federation is open."),
                    ),
            )
            .into_element(),
            DepositStage::Done(received) => form(done(
                if received > 0 {
                    format!("Received {}", fmt::sats(received))
                } else {
                    "Deposit received".to_owned()
                },
                None,
            ))
            .into_element(),
            DepositStage::Failed(error) => {
                form(failed(error, move || stage.set(DepositStage::Start))).into_element()
            }
        };

        page("Deposit bitcoin", true, body)
    }
}

#[derive(Clone, PartialEq)]
enum WithdrawStage {
    Details,
    Done { txid: String, fee_sat: u64 },
    Failed(String),
}

/// Bitcoin out: ecash pegged out to an address.
#[derive(PartialEq)]
pub struct WithdrawScreen;

impl Component for WithdrawScreen {
    fn render(&self) -> impl IntoElement {
        let engine = use_engine();
        let refresh = use_refresh();
        let mut handoff = use_consume::<Handoff>().0;
        let address = use_state(|| handoff.write().take().unwrap_or_default());
        let amount = use_state(|| 0u64);
        let mut stage = use_state(|| WithdrawStage::Details);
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

        let send = move |_| {
            let text = address.read().trim().to_owned();
            if text.is_empty() || amount() == 0 || busy() {
                return;
            }
            busy.set(true);
            let (engine, sats) = (engine.clone(), amount());
            spawn(async move {
                match engine.withdraw(&text, sats).await {
                    Ok((txid, fee_sat)) => stage.set(WithdrawStage::Done { txid, fee_sat }),
                    Err(e) => stage.set(WithdrawStage::Failed(e)),
                }
                bump(refresh);
                busy.set(false);
            });
        };

        let colors = palette();
        let body: Element = match stage.read().clone() {
            WithdrawStage::Details => form(
                rect()
                    .width(Size::fill())
                    .spacing(14.)
                    .child(PasteInput {
                        value: address,
                        placeholder: "Bitcoin address",
                    })
                    .child(AmountKeypad {
                        amount,
                        presets: PRESETS,
                        available,
                    })
                    .child(
                        label()
                            .font_size(12.)
                            .color(colors.text_secondary)
                            .text("The federation's on-chain fee is paid on top of the amount."),
                    )
                    .child(
                        wide_button(if busy() { "Withdrawing…" } else { "Withdraw" })
                            .filled()
                            .enabled(!address.read().trim().is_empty() && amount() > 0 && !busy())
                            .on_press(send),
                    ),
            )
            .into_element(),
            WithdrawStage::Done { txid, fee_sat } => form(
                rect()
                    .width(Size::fill())
                    .spacing(12.)
                    .child(done(
                        format!("Sent {}", fmt::sats(amount())),
                        (fee_sat > 0).then(|| format!("Fee: {}", fmt::sats(fee_sat))),
                    ))
                    .child(card(vec![kv_row("Transaction", txid)])),
            )
            .into_element(),
            WithdrawStage::Failed(error) => {
                form(failed(error, move || stage.set(WithdrawStage::Details))).into_element()
            }
        };

        page("Withdraw bitcoin", true, body)
    }
}
