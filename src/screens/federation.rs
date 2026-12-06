use freya::{icons::lucide, prelude::*};

use crate::{
    engine::{FederationInfo, FederationStatus, Fee},
    fmt,
    ui::*,
};

/// One federation: who runs it, what it charges, and how it is doing now.
#[derive(PartialEq)]
pub struct FederationScreen {
    pub id: String,
}

impl Component for FederationScreen {
    fn render(&self) -> impl IntoElement {
        let engine = use_engine();
        let wide = use_wide();
        // How many times the federation was asked again, past what was kept of it.
        let checks = use_state(|| 0u32);

        let info = use_future({
            let (engine, id) = (engine.clone(), self.id.clone());
            move || {
                let (engine, id) = (engine.clone(), id.clone());
                async move { engine.federation_info(&id).await }
            }
        });
        let status = use_future({
            let (engine, id) = (engine.clone(), self.id.clone());
            move || {
                let again = checks() > 0;
                let (engine, id) = (engine.clone(), id.clone());
                async move { engine.federation_status(&id, again).await }
            }
        });

        let (title, body): (String, Element) = match &*info.read() {
            FutureState::Fulfilled(Ok(info)) => (
                info.federation.name.clone(),
                columns(wide, about(info), now(info, &status.read(), checks)).into_element(),
            ),
            FutureState::Fulfilled(Err(error)) => (
                "Federation".to_owned(),
                notice(error.clone(), NEGATIVE).into_element(),
            ),
            _ => (
                "Federation".to_owned(),
                loading("Reading the federation…").into_element(),
            ),
        };

        page(title, true, body)
    }
}

/// What the federation is: known without asking it.
fn about(info: &FederationInfo) -> Rect {
    let colors = palette();
    let now = cassis_core::unix_now();
    let mut warnings = Vec::new();
    if let Some(popup) = info.popup.as_ref().filter(|p| p.ends_at > now) {
        warnings.push(popup.message.clone().unwrap_or_else(|| {
            format!(
                "The guardians announce an end on {}.",
                fmt::when(popup.ends_at)
            )
        }));
    }
    if let Some(expires_at) = info.expires_at {
        warnings.push(if expires_at > now {
            format!(
                "This federation plans to shut down on {}. Move your money out before then.",
                fmt::when(expires_at)
            )
        } else {
            format!(
                "This federation was due to shut down on {}.",
                fmt::when(expires_at)
            )
        });
    }

    let mut details = vec![
        kv_row("Balance here", fmt::sats(info.federation.balance_sat)),
        // Cut short where the row ends, but selected and copied whole.
        kv_row("Federation ID", info.federation.id.clone()),
    ];
    details.push(kv_row(
        "Guardians",
        format!("{}, {} must agree", info.guardians.len(), info.threshold),
    ));
    details.push(tags_row("Modules", &info.modules));
    details.push(kv_row("Consensus version", info.consensus_version.clone()));
    if let Some(tos) = &info.tos_url {
        details.push(kv_row("Terms of service", tos.clone()));
    }

    let mut fees = Vec::new();
    if let Some(fee) = info.ecash_fee {
        fees.push(kv_row("Ecash notes", fee_text(fee)));
    }
    if let Some(fee) = info.lightning_fee {
        fees.push(kv_row("Cassis payments", fee_text(fee)));
    }
    if let Some(fee) = info.onchain_fee {
        fees.push(kv_row(
            "Peg-in, peg-out",
            format!("{} + on-chain fee", fee_text(fee)),
        ));
    }
    if let Some(dust) = info.dust_limit_sat {
        fees.push(kv_row("Smallest peg-out", fmt::sats(dust)));
    }

    rect()
        .width(Size::fill())
        .spacing(16.)
        .child(
            rect()
                .horizontal()
                .width(Size::fill())
                .content(Content::flex())
                .spacing(14.)
                .cross_align(Alignment::center())
                .child(FederationIcon {
                    url: info.icon_url.clone(),
                })
                .child(
                    rect()
                        .width(Size::flex(1.))
                        .spacing(6.)
                        .child(
                            label()
                                .font_size(20.)
                                .font_weight(FontWeight::BOLD)
                                .text(info.federation.name.clone()),
                        )
                        .child(
                            rect()
                                .horizontal()
                                .spacing(6.)
                                .maybe_child(info.federation.active.then(|| pill("In use", ACCENT)))
                                .maybe_child(
                                    info.network
                                        .clone()
                                        .map(|network| pill(network, colors.text_secondary)),
                                ),
                        ),
                ),
        )
        .maybe_child(info.welcome_message.clone().map(|message| {
            label()
                .width(Size::fill())
                .color(colors.text_secondary)
                .text(message)
        }))
        .children(
            warnings
                .into_iter()
                .map(|warning| notice(warning, NEGATIVE).into_element()),
        )
        .child(section("Federation", divided(details)))
        .maybe_child((!fees.is_empty()).then(|| section("Fees", divided(fees))))
}

/// What the federation and the Cassis routes say of it now, and its guardians.
fn now(
    info: &FederationInfo,
    status: &FutureState<Result<FederationStatus, String>>,
    mut checks: State<u32>,
) -> Rect {
    let colors = palette();
    let unknown = || "Unavailable".to_owned();
    let (state, guardians, checked): (Element, Vec<Rect>, Option<String>) = match status {
        FutureState::Fulfilled(Ok(status)) => {
            let online = status
                .guardians
                .iter()
                .filter(|(_, version)| version.is_some())
                .count();
            let sats = |n: Option<u64>| n.map(fmt::sats).unwrap_or_else(unknown);
            let count = |n: Option<u64>| n.map(fmt::group_thousands).unwrap_or_else(unknown);
            let mut rows = vec![
                kv_row(
                    "Guardians online",
                    format!("{online} of {}", info.guardians.len()),
                ),
                kv_row("On-chain reserves", sats(status.reserves_sat)),
                kv_row("Peg-in fee now", sats(status.peg_in_fee_sat)),
                kv_row("Peg-out fee now", sats(status.peg_out_fee_sat)),
                kv_row("Block height", count(status.block_height)),
                kv_row("Consensus sessions", count(status.sessions)),
            ];
            match &status.routes {
                Some(routes) => rows.extend([
                    kv_row("Cassis nodes", routes.nodes.to_string()),
                    tags_row("Paid from", &routes.from),
                    tags_row("Pays to", &routes.to),
                ]),
                None => rows.push(kv_row("Cassis routes", unknown())),
            }
            let guardians = info
                .guardians
                .iter()
                .map(|guardian| {
                    let version = status
                        .guardians
                        .iter()
                        .find(|(peer, _)| *peer == guardian.peer)
                        .and_then(|(_, version)| version.clone());
                    guardian_row(&guardian.name, &guardian.url, version.as_deref())
                })
                .collect();
            (
                divided(rows).into_element(),
                guardians,
                Some(format!("Checked {} UTC", fmt::when(status.checked_at))),
            )
        }
        FutureState::Fulfilled(Err(error)) => (
            label()
                .padding((10., 0.))
                .color(NEGATIVE)
                .text(error.clone())
                .into_element(),
            Vec::new(),
            None,
        ),
        _ => (
            loading("Asking the guardians…").into_element(),
            Vec::new(),
            None,
        ),
    };
    let guardians = if guardians.is_empty() {
        info.guardians
            .iter()
            .map(|g| kv_row(g.name.clone(), g.url.clone()))
            .collect()
    } else {
        guardians
    };
    let asking = !matches!(status, FutureState::Fulfilled(_));

    rect()
        .width(Size::fill())
        .spacing(16.)
        .child(section("Now", state))
        .child(
            rect()
                .horizontal()
                .width(Size::fill())
                .content(Content::flex())
                .spacing(12.)
                .cross_align(Alignment::center())
                .padding((0., 4.))
                .child(
                    label()
                        .width(Size::flex(1.))
                        .font_size(12.)
                        .color(colors.text_secondary)
                        .text(checked.unwrap_or_default()),
                )
                .child(
                    button()
                        .outline()
                        .enabled(!asking)
                        .on_press(move |_| checks.set(checks() + 1))
                        .child(if asking { "Asking…" } else { "Check again" }),
                ),
        )
        .child(section("Guardians", divided(guardians)))
}

/// A guardian, and whether it answered: the version it runs, or offline.
fn guardian_row(name: &str, url: &str, version: Option<&str>) -> Rect {
    let colors = palette();
    rect()
        .horizontal()
        .width(Size::fill())
        .content(Content::flex())
        .padding((10., 0.))
        .spacing(12.)
        .cross_align(Alignment::center())
        .child(
            rect()
                .width(Size::flex(1.))
                .spacing(2.)
                .child(label().max_lines(1).text(name.to_owned()))
                .child(
                    label()
                        .font_size(12.)
                        .color(colors.text_secondary)
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis)
                        .text(url.to_owned()),
                ),
        )
        .child(match version {
            Some(version) => pill(format!("v{}", version.trim_start_matches('v')), POSITIVE),
            None => pill("Offline", NEGATIVE),
        })
}

/// `Free`, `1 sat`, `0.01 sat + 0.1%`.
fn fee_text(fee: Fee) -> String {
    match (fee.base_msat, fee.ppm) {
        (0, 0) => "Free".to_owned(),
        (base, 0) => fmt::msats(base),
        (0, ppm) => fmt::ppm(ppm),
        (base, ppm) => format!("{} + {}", fmt::msats(base), fmt::ppm(ppm)),
    }
}

/// The federation's icon, or a generic one while it loads, when it cannot be shown or when the
/// federation has none.
#[derive(PartialEq)]
struct FederationIcon {
    url: Option<String>,
}

impl Component for FederationIcon {
    fn render(&self) -> impl IntoElement {
        let engine = use_engine();
        let icon = use_future({
            let url = self.url.clone();
            move || {
                let (engine, url) = (engine.clone(), url.clone());
                async move {
                    match url {
                        Some(url) => engine.federation_icon(&url).await.ok().map(|b| (url, b)),
                        None => None,
                    }
                }
            }
        });
        let badge = || icon_badge(lucide::landmark(), 56., ACCENT, ACCENT.with_a(36));
        match &*icon.read() {
            FutureState::Fulfilled(Some((url, bytes))) => {
                let source: ImageSource = (url.clone(), Bytes::from(bytes.clone())).into();
                ImageViewer::new(source)
                    .width(Size::px(56.))
                    .height(Size::px(56.))
                    .corner_radius(16.)
                    .error_renderer(move |_| badge().into_element())
                    .into_element()
            }
            _ => badge().into_element(),
        }
    }
}

/// A name and a few short values, each a tag, at the end of the row like a value, and wrapping
/// onto more lines as they need.
fn tags_row(key: impl Into<String>, tags: &[String]) -> Rect {
    let colors = palette();
    rect()
        .horizontal()
        .width(Size::fill())
        .padding((10., 0.))
        .spacing(12.)
        .child(label().color(colors.text_secondary).text(key.into()))
        .child(if tags.is_empty() {
            label()
                .width(Size::flex(1.))
                .text_align(TextAlign::End)
                .text("None")
                .into_element()
        } else {
            Tags {
                tags: tags.to_vec(),
            }
            .into_element()
        })
}

/// Tags laid out in lines that end at the right, the first tags on the first line. A wrapping
/// rect would start each line at the left, so the lines are broken here, from the measured widths
/// of the tags and of the room they have.
#[derive(PartialEq)]
struct Tags {
    tags: Vec<String>,
}

impl Component for Tags {
    fn render(&self) -> impl IntoElement {
        const GAP: f32 = 6.;
        let colors = palette();
        let mut room = use_state(|| f32::INFINITY);
        let mut widths = use_state(Vec::<f32>::new);

        // Unmeasured yet, a tag takes no room: one frame later it is measured.
        let mut lines: Vec<Vec<usize>> = Vec::new();
        let mut used = 0.;
        for i in 0..self.tags.len() {
            let width = widths.read().get(i).copied().unwrap_or(0.);
            match lines.last_mut() {
                Some(line) if used + GAP + width <= room() => {
                    line.push(i);
                    used += GAP + width;
                }
                _ => {
                    lines.push(vec![i]);
                    used = width;
                }
            }
        }

        rect()
            .width(Size::flex(1.))
            .spacing(GAP)
            .cross_align(Alignment::end())
            .on_sized(move |e: Event<SizedEventData>| room.set_if_modified(e.area.width()))
            .children(lines.into_iter().map(|line| {
                rect()
                    .horizontal()
                    .spacing(GAP)
                    .children(line.into_iter().map(|i| {
                        rect()
                            .key(self.tags[i].clone())
                            .on_sized(move |e: Event<SizedEventData>| {
                                let width = e.area.width();
                                if widths.peek().get(i) != Some(&width) {
                                    let mut widths = widths.write();
                                    if widths.len() <= i {
                                        widths.resize(i + 1, 0.);
                                    }
                                    widths[i] = width;
                                }
                            })
                            .child(pill(self.tags[i].clone(), colors.text_primary))
                            .into_element()
                    }))
                    .into_element()
            }))
    }
}
