use freya::{icons::lucide, prelude::*, router::RouterContext};

use crate::{
    app::Route,
    engine::{Summary, TxView},
    fmt,
    screens::JoinFederation,
    ui::*,
};

/// How many transactions the wallet screen shows.
const RECENT: usize = 8;

/// The federation in use: what it holds, what can be done with it, and what happened there last.
#[derive(PartialEq)]
pub struct HomeScreen;

impl Component for HomeScreen {
    fn render(&self) -> impl IntoElement {
        let engine = use_engine();
        let refresh = use_refresh();
        let wide = use_wide();

        let data = use_future({
            let engine = engine.clone();
            move || {
                let _ = refresh();
                let engine = engine.clone();
                async move {
                    let Some(summary) = engine.summary().await? else {
                        return Ok(None);
                    };
                    let mut txs = engine.transactions(Some(&summary.federation.id)).await?;
                    txs.truncate(RECENT);
                    Ok::<_, String>(Some((summary, txs)))
                }
            }
        });

        let body: Element = match &*data.read() {
            FutureState::Fulfilled(Ok(Some((summary, txs)))) => columns(
                wide,
                rect()
                    .width(Size::fill())
                    .spacing(18.)
                    .child(Balance {
                        summary: summary.clone(),
                    })
                    .child(actions()),
                recent(txs),
            )
            .into_element(),
            FutureState::Fulfilled(Ok(None)) => form(
                rect()
                    .width(Size::fill())
                    .spacing(18.)
                    .child(welcome())
                    .child(JoinFederation),
            )
            .into_element(),
            FutureState::Fulfilled(Err(error)) => form(
                rect()
                    .width(Size::fill())
                    .spacing(12.)
                    .child(notice(error.clone(), NEGATIVE))
                    .child(wide_button("Pick a federation").outline().on_press(|_| {
                        let _ = RouterContext::get().replace(Route::Federations);
                    })),
            )
            .into_element(),
            _ => loading("Opening the federation…").into_element(),
        };

        page("Wallet", false, body)
    }
}

fn welcome() -> Rect {
    let colors = palette();
    rect()
        .width(Size::fill())
        .padding((12., 0.))
        .spacing(10.)
        .center()
        .child(icon_badge(lucide::landmark(), 72., ACCENT, ACCENT.with_a(36)))
        .child(
            label()
                .font_size(22.)
                .font_weight(FontWeight::BOLD)
                .text("Welcome to Fedcash"),
        )
        .child(
            label()
                .text_align(TextAlign::Center)
                .color(colors.text_secondary)
                .text("Ecash held by a federation of guardians, paid with Cassis. Join a federation with its invite code to start."),
        )
}

/// The balance, and the federation it is held at, which opens the list of federations.
#[derive(PartialEq)]
struct Balance {
    summary: Summary,
}

impl Component for Balance {
    fn render(&self) -> impl IntoElement {
        let colors = palette();
        rect()
            .width(Size::fill())
            .padding(20.)
            .spacing(14.)
            .corner_radius(20.)
            .background(colors.surface_secondary)
            .child(
                rect()
                    .horizontal()
                    .padding((6., 10.))
                    .spacing(8.)
                    .corner_radius(99.)
                    .background(colors.surface_tertiary)
                    .cross_align(Alignment::center())
                    .cursor(CursorIcon::Pointer)
                    .on_press(|_| {
                        let _ = RouterContext::get().replace(Route::Federations);
                    })
                    .child(icon(lucide::landmark(), 16., ACCENT))
                    .child(
                        label()
                            .font_size(14.)
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis)
                            .text(self.summary.federation.name.clone()),
                    )
                    .child(icon(lucide::chevrons_up_down(), 14., colors.text_secondary)),
            )
            .child(
                rect()
                    .spacing(2.)
                    .child(
                        label()
                            .font_size(13.)
                            .color(colors.text_secondary)
                            .text("Balance"),
                    )
                    .child(
                        label()
                            .font_size(42.)
                            .font_weight(FontWeight::BOLD)
                            .text(fmt::sats(self.summary.balance_sat)),
                    ),
            )
    }
}

fn actions() -> Rect {
    let colors = palette();
    let tile = |name: &'static str, hint: &'static str, glyph: Bytes, route: Route| {
        rect()
            .width(Size::flex(1.))
            .padding(14.)
            .spacing(10.)
            .corner_radius(16.)
            .background(colors.surface_secondary)
            .cursor(CursorIcon::Pointer)
            .on_press(move |_| {
                let _ = RouterContext::get().push(route.clone());
            })
            .child(icon_badge(glyph, 36., ACCENT, ACCENT.with_a(36)))
            .child(
                rect()
                    .spacing(2.)
                    .child(
                        label()
                            .font_size(15.)
                            .font_weight(FontWeight::BOLD)
                            .text(name),
                    )
                    .child(
                        label()
                            .font_size(12.)
                            .color(colors.text_secondary)
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis)
                            .text(hint),
                    ),
            )
    };
    let row = |a: Rect, b: Rect| {
        rect()
            .horizontal()
            .width(Size::fill())
            .content(Content::flex())
            .spacing(10.)
            .child(a)
            .child(b)
    };
    rect()
        .width(Size::fill())
        .spacing(10.)
        .child(row(
            tile(
                "Request",
                "Ecash notes",
                lucide::arrow_down_left(),
                Route::ReceiveEcash,
            ),
            tile(
                "Send",
                "Ecash notes",
                lucide::arrow_up_right(),
                Route::SendEcash,
            ),
        ))
        .child(row(
            tile(
                "Deposit",
                "Bitcoin, on-chain",
                lucide::bitcoin(),
                Route::Deposit,
            ),
            tile(
                "Withdraw",
                "Bitcoin, on-chain",
                lucide::send(),
                Route::Withdraw,
            ),
        ))
        .child(wide_button("Pay with Cassis").filled().on_press(|_| {
            let _ = RouterContext::get().replace(Route::Pay);
        }))
}

fn recent(txs: &[TxView]) -> Rect {
    rect()
        .width(Size::fill())
        .spacing(8.)
        .child(
            rect()
                .horizontal()
                .width(Size::fill())
                .cross_align(Alignment::center())
                .padding((0., 4.))
                .spacing(4.)
                .cursor(CursorIcon::Pointer)
                .on_press(|_| {
                    let _ = RouterContext::get().push(Route::Activity);
                })
                .child(
                    label()
                        .font_size(18.)
                        .font_weight(FontWeight::BOLD)
                        .text("Latest activity"),
                )
                .child(icon(
                    lucide::chevron_right(),
                    20.,
                    palette().text_secondary,
                )),
        )
        .child(if txs.is_empty() {
            empty_state("Nothing here yet.").into_element()
        } else {
            TxList {
                txs: txs.to_vec(),
                show_federation: false,
            }
            .into_element()
        })
}
