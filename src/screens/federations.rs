use freya::{clipboard::Clipboard, icons::lucide, prelude::*, router::RouterContext};

use crate::{
    app::Route,
    engine::{FederationView, InviteInfo, read_invite},
    fmt,
    state::Handoff,
    ui::*,
};

/// The federations joined: one is in use at a time, and any other can be switched to. New ones
/// are joined with an invite code.
#[derive(PartialEq)]
pub struct FederationsScreen;

impl Component for FederationsScreen {
    fn render(&self) -> impl IntoElement {
        let engine = use_engine();
        let refresh = use_refresh();
        let wide = use_wide();
        // The federation being opened, while it opens.
        let opening = use_state(|| None::<String>);
        let error = use_state(|| None::<String>);

        let list = use_memo({
            let engine = engine.clone();
            move || {
                let _ = refresh();
                engine.federations()
            }
        });

        let joined: Element = match &*list.read() {
            Ok(list) if list.is_empty() => {
                empty_state("You have not joined a federation yet.").into_element()
            }
            Ok(list) => rect()
                .width(Size::fill())
                .spacing(10.)
                .children(list.iter().map(|federation| {
                    rect()
                        .key(federation.id.clone())
                        .width(Size::fill())
                        .child(FederationRow {
                            federation: federation.clone(),
                            opening,
                            error,
                        })
                        .into_element()
                }))
                .into_element(),
            Err(e) => notice(e.clone(), NEGATIVE).into_element(),
        };

        page(
            "Federations",
            false,
            columns(
                wide,
                rect()
                    .width(Size::fill())
                    .spacing(10.)
                    .child(heading("Joined"))
                    .child(
                        label()
                            .font_size(13.)
                            .color(palette().text_secondary)
                            .text("The wallet shows and pays from the federation in use. Payments and deposits of the others still settle."),
                    )
                    .maybe_child(error.read().clone().map(|e| notice(e, NEGATIVE)))
                    .child(joined),
                rect()
                    .width(Size::fill())
                    .spacing(10.)
                    .child(heading("Join a federation"))
                    .child(JoinFederation),
            ),
        )
    }
}

#[derive(PartialEq)]
struct FederationRow {
    federation: FederationView,
    opening: State<Option<String>>,
    error: State<Option<String>>,
}

impl Component for FederationRow {
    fn render(&self) -> impl IntoElement {
        let engine = use_engine();
        let refresh = use_refresh();
        let colors = palette();
        let mut copied = use_state(|| false);
        let mut confirm_leave = use_state(|| false);
        let (mut opening, mut error) = (self.opening, self.error);
        let federation = self.federation.clone();
        let busy = opening.read().is_some();
        let this_opening = opening.read().as_deref() == Some(federation.id.as_str());

        let switch = {
            let (engine, id) = (engine.clone(), federation.id.clone());
            move |_| {
                if busy {
                    return;
                }
                opening.set(Some(id.clone()));
                error.set(None);
                let (engine, id) = (engine.clone(), id.clone());
                spawn(async move {
                    match engine.switch_to(&id).await {
                        Ok(()) => {
                            bump(refresh);
                            let _ = RouterContext::get().replace(Route::Home);
                        }
                        Err(e) => {
                            error.set(Some(e));
                            bump(refresh);
                        }
                    }
                    opening.set(None);
                });
            }
        };

        let leave = {
            let (engine, id) = (engine.clone(), federation.id.clone());
            move |_| {
                let (engine, id) = (engine.clone(), id.clone());
                error.set(None);
                spawn(async move {
                    if let Err(e) = engine.leave(&id).await {
                        error.set(Some(e));
                    }
                    confirm_leave.set(false);
                    bump(refresh);
                });
            }
        };

        rect()
            .width(Size::fill())
            .padding(14.)
            .spacing(12.)
            .corner_radius(16.)
            .background(colors.surface_secondary)
            .border(
                Border::new()
                    .fill(if federation.active { ACCENT } else { Color::TRANSPARENT })
                    .width(if federation.active { 2. } else { 0. })
                    .alignment(BorderAlignment::Inner),
            )
            .child(
                rect()
                    .horizontal()
                    .width(Size::fill())
                    .content(Content::flex())
                    .spacing(12.)
                    .cross_align(Alignment::center())
                    .child(icon_badge(lucide::landmark(), 40., ACCENT, ACCENT.with_a(36)))
                    .child(
                        rect()
                            .width(Size::flex(1.))
                            .spacing(2.)
                            .child(
                                label()
                                    .font_size(16.)
                                    .font_weight(FontWeight::BOLD)
                                    .max_lines(1)
                                    .text_overflow(TextOverflow::Ellipsis)
                                    .text(federation.name.clone()),
                            )
                            .child(
                                label()
                                    .font_size(12.)
                                    .color(colors.text_secondary)
                                    .text(fmt::sats(federation.balance_sat)),
                            ),
                    )
                    .child(if federation.active {
                        pill("In use", ACCENT).into_element()
                    } else {
                        button()
                            .outline()
                            .enabled(!busy)
                            .on_press(switch)
                            .child(if this_opening { "Opening…" } else { "Use" })
                            .into_element()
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
                            .flat()
                            .on_press({
                                let id = federation.id.clone();
                                move |_| {
                                    let _ = RouterContext::get().push(Route::Federation { id: id.clone() });
                                }
                            })
                            .child("Details"),
                    )
                    .child(
                        button()
                            .width(Size::flex(1.))
                            .flat()
                            .on_press({
                                let invite = federation.invite.clone();
                                move |_| {
                                    Clipboard::set_text_deferred(invite.clone());
                                    copied.set(true);
                                }
                            })
                            .child(if copied() { "Invite copied" } else { "Copy invite" }),
                    )
                    .child(
                        button()
                            .width(Size::flex(1.))
                            .flat()
                            .enabled(!busy && federation.balance_sat == 0)
                            .on_press(move |_| confirm_leave.set(!confirm_leave()))
                            .child(if federation.balance_sat == 0 { "Leave" } else { "Leave (empty it first)" }),
                    ),
            )
            .maybe(confirm_leave(), |el| {
                el.child(notice(
                    "The wallet forgets this federation. Its files stay, so joining it again with the same recovery phrase restores it.",
                    colors.text_secondary,
                ))
                .child(wide_button("Leave this federation").outline().on_press(leave))
            })
    }
}

/// Joins a federation by invite code, and uses it. An invite of a federation joined already only
/// switches to it.
#[derive(PartialEq)]
pub struct JoinFederation;

impl Component for JoinFederation {
    fn render(&self) -> impl IntoElement {
        let engine = use_engine();
        let refresh = use_refresh();
        let mut handoff = use_consume::<Handoff>().0;
        let mut invite = use_state(|| {
            let handed = handoff.write().take();
            handed.unwrap_or_default()
        });
        let mut busy = use_state(|| false);
        let mut error = use_state(|| None::<String>);
        let joined = use_memo({
            let engine = engine.clone();
            move || {
                let _ = refresh();
                engine.federations().unwrap_or_default()
            }
        });
        // The federation of the invite, if it is joined already.
        let already = read_invite(&invite.read()).ok().and_then(|info| {
            joined
                .read()
                .iter()
                .find(|f| f.id == info.federation_id)
                .cloned()
        });

        let join = move |_| {
            let text = invite.read().trim().to_owned();
            if text.is_empty() || busy() {
                return;
            }
            busy.set(true);
            error.set(None);
            let engine = engine.clone();
            spawn(async move {
                match engine.join(&text).await {
                    Ok(_) => {
                        invite.set(String::new());
                        bump(refresh);
                        let _ = RouterContext::get().replace(Route::Home);
                    }
                    Err(e) => error.set(Some(e)),
                }
                busy.set(false);
            });
        };

        // What the invite code says, while it is being joined and when that failed.
        let info = (already.is_none() && (busy() || error.read().is_some()))
            .then(|| read_invite(&invite.read()).ok())
            .flatten();
        let in_use = already.as_ref().is_some_and(|f| f.active);
        let (action, already) = match &already {
            Some(f) if f.active => (
                "Join".to_owned(),
                Some(format!(
                    "You already joined {}: it is the one in use.",
                    f.name
                )),
            ),
            Some(f) if busy() => (
                "Switching…".to_owned(),
                Some(format!("You already joined {}.", f.name)),
            ),
            Some(f) => (
                format!("Use {}", f.name),
                Some(format!("You already joined {}.", f.name)),
            ),
            None if busy() => ("Joining…".to_owned(), None),
            None => ("Join".to_owned(), None),
        };

        rect()
            .width(Size::fill())
            .padding(14.)
            .spacing(10.)
            .corner_radius(16.)
            .background(palette().surface_secondary)
            .child(PasteInput {
                value: invite,
                placeholder: "Invite code (fed1…)",
            })
            .maybe_child(info.map(invite_details))
            .maybe_child(already.map(|text| notice(text, ACCENT)))
            .maybe_child(error.read().clone().map(|e| notice(e, NEGATIVE)))
            .child(
                wide_button(action)
                    .filled()
                    .enabled(!busy() && !in_use && !invite.read().trim().is_empty())
                    .on_press(join),
            )
    }
}

/// The federation and guardians an invite code names.
fn invite_details(info: InviteInfo) -> Rect {
    let colors = palette();
    let mut rows = vec![kv_row("Federation ID", info.federation_id)];
    rows.extend(
        info.guardians
            .into_iter()
            .map(|(peer, url)| kv_row(format!("Guardian {peer}"), url)),
    );
    if info.api_secret {
        rows.push(kv_row("API secret", "Included"));
    }
    rect()
        .width(Size::fill())
        .spacing(6.)
        .child(
            label()
                .font_size(13.)
                .font_weight(FontWeight::BOLD)
                .color(colors.text_secondary)
                .text("IN THIS INVITE")
                .margin((0., 4.)),
        )
        .child(card(rows).background(colors.background))
}
