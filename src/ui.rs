use freya::{clipboard::Clipboard, icons::lucide, prelude::*, router::RouterContext};
use qrcode::{QrCode, render::svg};

use crate::{
    engine::{Engine, TxKind, TxStatus, TxView},
    fmt,
    scan::scan_sheet,
    state::Refresh,
};

pub const ACCENT: Color = Color::from_rgb(64, 132, 255);
pub const POSITIVE: Color = Color::from_rgb(64, 196, 128);
pub const NEGATIVE: Color = Color::from_rgb(235, 95, 95);

/// From this window width on, the layout is the desktop one: a navigation rail on the side and
/// screens in columns.
pub const WIDE: f32 = 760.;
/// The widest the content of a screen gets.
pub const MAX_CONTENT: f32 = 1040.;
/// The widest a form (keypad, inputs) gets.
pub const MAX_FORM: f32 = 520.;

/// The theme colors this wallet draws with.
#[derive(Clone, Copy)]
pub struct Palette {
    pub background: Color,
    pub border: Color,
    pub primary: Color,
    pub surface_primary: Color,
    pub surface_secondary: Color,
    pub surface_tertiary: Color,
    pub text_placeholder: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
}

pub fn palette() -> Palette {
    let theme = get_theme_or_default();
    let theme = theme.read();
    Palette {
        background: theme.color(ColorRole::Background),
        border: theme.color(ColorRole::Border),
        primary: theme.color(ColorRole::Primary),
        surface_primary: theme.color(ColorRole::SurfacePrimary),
        surface_secondary: theme.color(ColorRole::SurfaceSecondary),
        surface_tertiary: theme.color(ColorRole::SurfaceTertiary),
        text_placeholder: theme.color(ColorRole::TextPlaceholder),
        text_primary: theme.color(ColorRole::TextPrimary),
        text_secondary: theme.color(ColorRole::TextSecondary),
    }
}

/// Whether the window is wide enough for the desktop layout. Screens using it render again
/// when the window is resized.
pub fn use_wide() -> bool {
    Platform::get().current_window().root_size.read().width >= WIDE
}

pub fn use_engine() -> Engine {
    use_consume::<Engine>()
}

pub fn use_refresh() -> State<u64> {
    use_consume::<Refresh>().0
}

/// Tell every screen the wallet's data changed.
pub fn bump(mut refresh: State<u64>) {
    let next = refresh() + 1;
    refresh.set(next);
}

pub fn icon(bytes: Bytes, size: f32, color: Color) -> SvgViewer {
    SvgViewer::new(bytes)
        .stroke(color)
        .width(Size::px(size))
        .height(Size::px(size))
}

/// Round icon badge used for list rows and actions.
pub fn icon_badge(bytes: Bytes, size: f32, color: Color, background: Color) -> Rect {
    rect()
        .width(Size::px(size))
        .height(Size::px(size))
        .corner_radius(size / 2.)
        .background(background)
        .center()
        .child(icon(bytes, size * 0.5, color))
}

/// Screen title row, with an optional back button.
pub fn page_header(title: impl Into<String>, back: bool) -> Rect {
    let colors = palette();
    rect()
        .horizontal()
        .width(Size::fill())
        .padding((14., 16., 10., 16.))
        .spacing(8.)
        .cross_align(Alignment::center())
        .maybe(back, |el| {
            el.child(
                rect()
                    .padding(6.)
                    .corner_radius(99.)
                    .background(colors.surface_secondary)
                    .cursor(CursorIcon::Pointer)
                    .on_press(|_| RouterContext::get().go_back())
                    .child(icon(lucide::chevron_left(), 22., colors.text_primary)),
            )
        })
        .child(
            label()
                .font_size(24.)
                .font_weight(FontWeight::BOLD)
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis)
                .text(title.into()),
        )
}

/// A whole screen: its title, and `body` under it, scrolling, centered and no wider than
/// [`MAX_CONTENT`].
pub fn page(title: impl Into<String>, back: bool, body: impl IntoElement) -> ScrollView {
    ScrollView::new()
        .width(Size::fill())
        .height(Size::fill())
        .child(
            rect()
                .width(Size::fill())
                .cross_align(Alignment::center())
                .child(
                    rect()
                        .width(Size::fill())
                        .max_width(Size::px(MAX_CONTENT))
                        .child(page_header(title, back))
                        .child(
                            rect()
                                .width(Size::fill())
                                .padding((4., 16., 24., 16.))
                                .child(body),
                        ),
                ),
        )
}

/// `content` centered and no wider than [`MAX_FORM`], for screens that are one form.
pub fn form(content: impl IntoElement) -> Rect {
    rect()
        .width(Size::fill())
        .cross_align(Alignment::center())
        .child(
            rect()
                .width(Size::fill())
                .max_width(Size::px(MAX_FORM))
                .child(content),
        )
}

/// Two columns side by side when the window is wide, one above the other when it is not.
pub fn columns(wide: bool, left: impl IntoElement, right: impl IntoElement) -> Rect {
    let column = |content: Element| {
        rect()
            .width(if wide { Size::flex(1.) } else { Size::fill() })
            .spacing(18.)
            .child(content)
    };
    rect()
        .width(Size::fill())
        .spacing(if wide { 24. } else { 18. })
        .maybe(wide, |el| el.horizontal().content(Content::flex()))
        .child(column(left.into_element()))
        .child(column(right.into_element()))
}

/// The title of a list on a screen.
pub fn heading(text: &'static str) -> Label {
    label()
        .font_size(18.)
        .font_weight(FontWeight::BOLD)
        .margin((0., 4.))
        .text(text)
}

/// A rounded surface with `rows` under each other, divided.
pub fn card(rows: Vec<Rect>) -> Rect {
    divided(rows)
        .padding((4., 14.))
        .corner_radius(16.)
        .background(palette().surface_secondary)
}

/// `rows` under each other, divided.
pub fn divided(rows: Vec<Rect>) -> Rect {
    rect()
        .width(Size::fill())
        .children(rows.into_iter().enumerate().map(|(i, row)| {
            rect()
                .width(Size::fill())
                .maybe(i > 0, |el| el.child(divider()))
                .child(row)
                .into_element()
        }))
}

/// A titled group of content on a rounded surface.
pub fn section(title: &'static str, content: impl Into<Element>) -> Rect {
    let colors = palette();
    rect()
        .width(Size::fill())
        .spacing(8.)
        .child(
            label()
                .font_size(13.)
                .font_weight(FontWeight::BOLD)
                .color(colors.text_secondary)
                .text(title.to_uppercase())
                .margin((0., 4.)),
        )
        .child(
            rect()
                .width(Size::fill())
                .background(colors.surface_secondary)
                .corner_radius(16.)
                .padding((4., 14.))
                .child(content),
        )
}

pub fn kv_row(key: impl Into<String>, value: impl Into<String>) -> Rect {
    let colors = palette();
    let value = value.into();
    rect()
        .horizontal()
        .width(Size::fill())
        .padding((10., 0.))
        .spacing(12.)
        .cross_align(Alignment::center())
        .child(label().color(colors.text_secondary).text(key.into()))
        .child(
            SelectableText::new()
                .width(Size::flex(1.))
                .text_align(TextAlign::End)
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis)
                .span(value),
        )
}

pub fn divider() -> Rect {
    rect()
        .width(Size::fill())
        .height(Size::px(1.))
        .background(palette().border)
}

pub fn pill(text: impl Into<String>, color: Color) -> Rect {
    rect()
        .padding((3., 8.))
        .corner_radius(99.)
        .background(color.with_a(40))
        .child(
            label()
                .font_size(11.)
                .font_weight(FontWeight::BOLD)
                .color(color)
                .text(text.into()),
        )
}

pub fn loading(text: impl Into<String>) -> Rect {
    rect()
        .width(Size::fill())
        .padding(32.)
        .center()
        .child(label().color(palette().text_secondary).text(text.into()))
}

pub fn notice(text: impl Into<String>, color: Color) -> Rect {
    let text = text.into();
    rect()
        .horizontal()
        .width(Size::fill())
        .content(Content::flex())
        .cross_align(Alignment::center())
        .spacing(10.)
        .padding(12.)
        .corner_radius(12.)
        .background(color.with_a(36))
        .child(
            SelectableText::new()
                .width(Size::flex(1.))
                .font_size(14.)
                .color(color)
                .span(text.clone()),
        )
        // A failure's detail is the error, worth copying into a bug report.
        .maybe_child((color == NEGATIVE).then(|| CopyButton { text }))
}

/// A small button that copies `text` to the clipboard and shows a check once it has.
#[derive(PartialEq)]
pub struct CopyButton {
    pub text: String,
}

impl Component for CopyButton {
    fn render(&self) -> impl IntoElement {
        let mut copied = use_state(|| false);
        let colors = palette();
        let text = self.text.clone();
        rect()
            .padding(8.)
            .corner_radius(99.)
            .background(colors.surface_primary)
            .cursor(CursorIcon::Pointer)
            .on_press(move |_| {
                Clipboard::set_text_deferred(text.clone());
                copied.set(true);
            })
            .child(if copied() {
                icon(lucide::check(), 16., POSITIVE)
            } else {
                icon(lucide::copy(), 16., ACCENT)
            })
    }
}

/// A large, tinted mark at the top of a payment screen: its icon, the state the payment is in,
/// and a line of detail. Pending payments pass [`ACCENT`], failed ones [`NEGATIVE`].
pub fn status_hero(
    bytes: Bytes,
    color: Color,
    title: impl Into<String>,
    detail: Option<String>,
) -> Rect {
    rect()
        .width(Size::fill())
        .center()
        .spacing(8.)
        .padding((20., 16.))
        .corner_radius(18.)
        .background(color.with_a(24))
        .child(icon_badge(bytes, 72., color, color.with_a(40)))
        .child(
            label()
                .font_size(22.)
                .font_weight(FontWeight::BOLD)
                .color(color)
                .text(title.into()),
        )
        .maybe_child(detail.map(|detail| {
            paragraph()
                .width(Size::fill())
                .text_align(TextAlign::Center)
                .font_size(13.)
                .color(palette().text_secondary)
                .span(detail)
        }))
}

pub fn empty_state(text: &'static str) -> Rect {
    rect()
        .width(Size::fill())
        .padding((28., 12.))
        .center()
        .child(
            label()
                .text_align(TextAlign::Center)
                .color(palette().text_secondary)
                .text(text),
        )
}

/// A big check mark and what happened, with a way back.
pub fn done(title: impl Into<String>, detail: Option<String>) -> Rect {
    rect()
        .width(Size::fill())
        .padding((24., 0.))
        .spacing(14.)
        .center()
        .child(icon_badge(lucide::check(), 72., Color::WHITE, POSITIVE))
        .child(
            label()
                .font_size(24.)
                .font_weight(FontWeight::BOLD)
                .text_align(TextAlign::Center)
                .text(title.into()),
        )
        .maybe_child(detail.map(|d| {
            label()
                .color(palette().text_secondary)
                .text_align(TextAlign::Center)
                .text(d)
        }))
        .child(wide_button("Done").filled().on_press(|_| {
            RouterContext::get().go_back();
        }))
}

/// An error and a way to start over.
pub fn failed(error: String, mut retry: impl FnMut() + 'static) -> Rect {
    rect()
        .width(Size::fill())
        .spacing(12.)
        .child(notice(error, NEGATIVE))
        .child(
            wide_button("Try again")
                .outline()
                .on_press(move |_| retry()),
        )
}

pub fn qr_svg(data: &str) -> Option<Bytes> {
    // Upper case fits the QR alphanumeric mode; every code the wallet shows reads either way.
    let code = QrCode::new(data.to_uppercase().as_bytes()).ok()?;
    let image = code
        .render::<svg::Color>()
        .quiet_zone(true)
        .dark_color(svg::Color("#000000"))
        .light_color(svg::Color("#ffffff"))
        .build();
    Some(Bytes::from(image))
}

/// A QR code of `data`, and a row that copies it.
#[derive(PartialEq)]
pub struct QrCard {
    pub data: String,
}

impl Component for QrCard {
    fn render(&self) -> impl IntoElement {
        let mut copied = use_state(|| false);
        let colors = palette();
        let data = self.data.clone();
        let qr = use_memo({
            let data = self.data.clone();
            move || qr_svg(&data)
        });

        rect()
            .width(Size::fill())
            .spacing(14.)
            .cross_align(Alignment::center())
            .child(
                rect()
                    .padding(14.)
                    .corner_radius(24.)
                    .background(Color::WHITE)
                    .map(qr.read().clone(), |el, bytes| {
                        el.child(
                            SvgViewer::new((self.data.clone(), bytes))
                                .width(Size::px(260.))
                                .height(Size::px(260.)),
                        )
                    }),
            )
            .child(
                rect()
                    .horizontal()
                    .width(Size::fill())
                    .content(Content::flex())
                    .cross_align(Alignment::center())
                    .spacing(10.)
                    .padding((12., 14.))
                    .corner_radius(14.)
                    .background(colors.surface_secondary)
                    .cursor(CursorIcon::Pointer)
                    .on_press(move |_| {
                        Clipboard::set_text_deferred(data.clone());
                        copied.set(true);
                    })
                    .child(
                        label()
                            .width(Size::flex(1.))
                            .font_size(13.)
                            .max_lines(1)
                            .text(fmt::short(&self.data)),
                    )
                    .child(icon(
                        if copied() {
                            lucide::check()
                        } else {
                            lucide::copy()
                        },
                        18.,
                        if copied() { POSITIVE } else { ACCENT },
                    )),
            )
    }
}

/// A button that shows a pointer cursor on hover.
pub fn button() -> Button {
    Button::new().cursor(CursorIcon::Pointer)
}

/// A wide button.
pub fn wide_button(text: impl Into<String>) -> Button {
    button().expanded().width(Size::fill()).child(text.into())
}

/// Actions laid out two to a line: a pair shares the line, and a third goes below them.
pub fn action_rows(actions: Vec<Element>) -> Rect {
    rect()
        .width(Size::fill())
        .spacing(8.)
        .children(actions.chunks(2).map(|row| {
            rect()
                .horizontal()
                .width(Size::fill())
                .content(Content::flex())
                .spacing(8.)
                .children(
                    row.iter()
                        .cloned()
                        .map(|action| rect().width(Size::flex(1.)).child(action).into_element()),
                )
        }))
}

/// A text input with Paste (and, on Android, Scan) under it.
#[derive(PartialEq)]
pub struct PasteInput {
    pub value: State<String>,
    pub placeholder: &'static str,
}

impl Component for PasteInput {
    fn render(&self) -> impl IntoElement {
        let mut value = self.value;
        let mut scanning = use_state(|| false);
        #[cfg(target_os = "android")]
        {
            let mut scan = crate::scanner::use_scan_result();
            use_side_effect(move || {
                let scanned = scan.read().clone();
                if let Some(contents) = scanned {
                    scan.set(None);
                    scanning.set(false);
                    value.set(contents.trim().to_owned());
                }
            });
        }
        rect()
            .width(Size::fill())
            .spacing(8.)
            .child(
                Input::new(value)
                    .width(Size::fill())
                    .placeholder(self.placeholder),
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
                                        value.set(text.trim().to_owned());
                                    }
                                });
                            })
                            .child("Paste"),
                    )
                    .maybe(cfg!(target_os = "android"), |el| {
                        el.child(
                            button()
                                .width(Size::flex(1.))
                                .outline()
                                .on_press(move |_| scanning.set(true))
                                .child(icon(lucide::scan_line(), 18., palette().primary)),
                        )
                    }),
            )
            .maybe_child(scan_sheet(scanning, "Point the camera at the QR code."))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Key {
    Digit(u64),
    DoubleZero,
    Backspace,
}

const KEYPAD: [[Key; 3]; 4] = [
    [Key::Digit(1), Key::Digit(2), Key::Digit(3)],
    [Key::Digit(4), Key::Digit(5), Key::Digit(6)],
    [Key::Digit(7), Key::Digit(8), Key::Digit(9)],
    [Key::DoubleZero, Key::Digit(0), Key::Backspace],
];

const MAX_DIGITS: usize = 10;

/// The amount in sats, typed on a keypad: the soft keyboard of Android is too limited to type
/// into fields there.
#[derive(PartialEq)]
pub struct AmountKeypad {
    pub amount: State<u64>,
    pub presets: &'static [u64],
    /// What can be spent, shown under the amount; tapping it takes all of it.
    pub available: Option<u64>,
}

impl Component for AmountKeypad {
    fn render(&self) -> impl IntoElement {
        let mut amount = self.amount;
        let colors = palette();
        let value = amount();
        let press_key = move |key: Key| {
            let current = amount();
            let next = match key {
                Key::Digit(d) if current.to_string().len() < MAX_DIGITS => current * 10 + d,
                Key::DoubleZero if current.to_string().len() + 2 <= MAX_DIGITS => current * 100,
                Key::Backspace => current / 10,
                _ => current,
            };
            amount.set_if_modified(next);
        };
        let over = self.available.is_some_and(|a| value > a);

        rect()
            .width(Size::fill())
            .spacing(16.)
            .child(
                rect()
                    .width(Size::fill())
                    .padding((8., 0.))
                    .center()
                    .spacing(10.)
                    .child(
                        label()
                            .font_size(44.)
                            .font_weight(FontWeight::BOLD)
                            .color(if value == 0 {
                                colors.text_placeholder
                            } else if over {
                                NEGATIVE
                            } else {
                                colors.text_primary
                            })
                            .text(fmt::sats(value)),
                    )
                    .maybe_child(self.available.map(|available| {
                        label()
                            .font_size(13.)
                            .color(colors.text_secondary)
                            .cursor(CursorIcon::Pointer)
                            .on_press(move |_| amount.set(available))
                            .text(format!("{} available", fmt::sats(available)))
                    }))
                    .child(
                        rect()
                            .horizontal()
                            .spacing(8.)
                            .children(self.presets.iter().map(|&preset| {
                                Chip::new()
                                    .cursor(CursorIcon::Pointer)
                                    .selected(value == preset)
                                    .on_press(move |_| amount.set(preset))
                                    .child(fmt::group_thousands(preset))
                            })),
                    ),
            )
            .child(
                rect()
                    .width(Size::fill())
                    .spacing(8.)
                    .children(KEYPAD.map(|row| {
                        rect()
                            .horizontal()
                            .width(Size::fill())
                            .content(Content::flex())
                            .spacing(8.)
                            .children(row.map(|key| keypad_button(key, press_key)))
                    })),
            )
    }
}

fn keypad_button(key: Key, mut on_press: impl FnMut(Key) + 'static) -> Rect {
    let colors = palette();
    rect()
        .width(Size::flex(1.))
        .height(Size::px(52.))
        .center()
        .corner_radius(14.)
        .background(colors.surface_secondary)
        .cursor(CursorIcon::Pointer)
        .on_press(move |_| on_press(key))
        .child(match key {
            Key::Digit(d) => label()
                .font_size(22.)
                .font_weight(FontWeight::BOLD)
                .text(d.to_string())
                .into_element(),
            Key::DoubleZero => label()
                .font_size(22.)
                .font_weight(FontWeight::BOLD)
                .text("00")
                .into_element(),
            Key::Backspace => icon(lucide::delete(), 24., colors.text_primary).into_element(),
        })
}

fn tx_glyph(kind: TxKind) -> (Bytes, Color) {
    match kind {
        TxKind::Deposit => (lucide::bitcoin(), POSITIVE),
        TxKind::Withdraw => (lucide::bitcoin(), NEGATIVE),
        TxKind::EcashSent => (lucide::banknote(), NEGATIVE),
        TxKind::EcashReceived => (lucide::banknote(), POSITIVE),
        TxKind::CassisSent => (lucide::arrow_up_right(), NEGATIVE),
        TxKind::CassisReceived => (lucide::arrow_down_left(), POSITIVE),
    }
}

fn tx_amount(tx: &TxView) -> String {
    if tx.kind == TxKind::Deposit && tx.amount_sat == 0 {
        return "—".to_owned();
    }
    fmt::signed_sats(tx.amount_sat, tx.kind.incoming())
}

/// One transaction in a list.
#[derive(PartialEq)]
struct TxRow {
    tx: TxView,
    show_federation: bool,
}

impl Component for TxRow {
    fn render(&self) -> impl IntoElement {
        let colors = palette();
        let tx = &self.tx;
        let (glyph, tint) = tx_glyph(tx.kind);
        let amount_color = match tx.status {
            TxStatus::Failed => colors.text_secondary,
            _ if tx.kind.incoming() => POSITIVE,
            _ => colors.text_primary,
        };
        let status = match tx.status {
            TxStatus::Pending => Some(pill("Pending", ACCENT)),
            TxStatus::Failed => Some(pill("Failed", NEGATIVE)),
            TxStatus::Done => None,
        };

        rect()
            .horizontal()
            .width(Size::fill())
            .content(Content::flex())
            .padding((10., 0.))
            .spacing(12.)
            .cross_align(Alignment::center())
            .child(icon_badge(glyph, 40., tint, tint.with_a(36)))
            .child(
                rect()
                    .width(Size::flex(1.))
                    .spacing(3.)
                    .child(
                        rect()
                            .horizontal()
                            .spacing(8.)
                            .cross_align(Alignment::center())
                            .child(
                                label()
                                    .font_size(12.)
                                    .font_weight(FontWeight::BOLD)
                                    .color(tint)
                                    .text(tx.kind.label()),
                            )
                            .maybe_child(status),
                    )
                    .child(
                        label()
                            .font_size(15.)
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis)
                            .text(tx.description.clone()),
                    )
                    .child(
                        label()
                            .font_size(12.)
                            .color(colors.text_secondary)
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis)
                            .text(if self.show_federation {
                                format!("{} · {}", tx.federation_name, fmt::when(tx.at))
                            } else {
                                fmt::when(tx.at)
                            }),
                    ),
            )
            .child(
                label()
                    .font_size(16.)
                    .font_weight(FontWeight::BOLD)
                    .color(amount_color)
                    .text(tx_amount(tx)),
            )
    }
}

/// A list of transactions on a card; tapping one shows all there is to know about it.
#[derive(PartialEq)]
pub struct TxList {
    pub txs: Vec<TxView>,
    pub show_federation: bool,
}

impl Component for TxList {
    fn render(&self) -> impl IntoElement {
        let mut open = use_state(|| None::<TxView>);
        rect()
            .width(Size::fill())
            .padding((4., 14.))
            .corner_radius(16.)
            .background(palette().surface_secondary)
            .children(self.txs.iter().enumerate().map(|(i, tx)| {
                let shown = tx.clone();
                rect()
                    .key(tx.id.clone())
                    .width(Size::fill())
                    .cursor(CursorIcon::Pointer)
                    .on_press(move |_| open.set(Some(shown.clone())))
                    .maybe(i > 0, |el| el.child(divider()))
                    .child(TxRow {
                        tx: tx.clone(),
                        show_federation: self.show_federation,
                    })
                    .into_element()
            }))
            .maybe_child(
                open.read()
                    .clone()
                    .map(|tx| overlay(sheet().child(TxDetail { tx, open }))),
            )
    }
}

#[derive(PartialEq)]
struct TxDetail {
    tx: TxView,
    open: State<Option<TxView>>,
}

impl Component for TxDetail {
    fn render(&self) -> impl IntoElement {
        let colors = palette();
        let tx = &self.tx;
        let mut open = self.open;
        let (glyph, tint) = tx_glyph(tx.kind);
        let status = match tx.status {
            TxStatus::Pending => "Pending",
            TxStatus::Done => "Done",
            TxStatus::Failed => "Failed",
        };
        let error = tx
            .details
            .iter()
            .rev()
            .find(|(key, _)| *key == "Error")
            .map(|(_, value)| value.clone());
        let hero = match tx.status {
            TxStatus::Pending => Some(status_hero(
                lucide::clock(),
                ACCENT,
                "Pending",
                Some("Waiting for it to settle.".to_string()),
            )),
            TxStatus::Failed => Some(status_hero(
                lucide::circle_alert(),
                NEGATIVE,
                "Failed",
                Some(
                    error
                        .clone()
                        .unwrap_or_else(|| "The payment did not go through.".to_string()),
                ),
            )),
            TxStatus::Done => None,
        };
        rect()
            .width(Size::fill())
            .spacing(12.)
            .maybe_child(hero)
            .child(
                rect()
                    .horizontal()
                    .spacing(12.)
                    .cross_align(Alignment::center())
                    .child(icon_badge(glyph, 44., tint, tint.with_a(36)))
                    .child(
                        rect()
                            .child(label().font_size(13.).color(tint).text(tx.kind.label()))
                            .child(
                                label()
                                    .font_size(28.)
                                    .font_weight(FontWeight::BOLD)
                                    .text(tx_amount(tx)),
                            ),
                    ),
            )
            .child(
                rect()
                    .width(Size::fill())
                    .child(kv_row("Status", status))
                    .child(kv_row("Federation", tx.federation_name.clone()))
                    .child(kv_row("When", fmt::when(tx.at)))
                    .child(kv_row("What", tx.description.clone()))
                    .maybe(tx.fee_sat > 0, |el| {
                        el.child(kv_row("Fee", fmt::sats(tx.fee_sat)))
                    })
                    .children(
                        tx.details
                            .iter()
                            .map(|(k, v)| kv_row(*k, v.clone()).into_element()),
                    ),
            )
            .maybe_child(tx.notes.clone().map(|notes| {
                rect()
                    .width(Size::fill())
                    .spacing(8.)
                    .child(
                        label()
                            .font_size(12.)
                            .color(colors.text_secondary)
                            .text("The notes, if they were not redeemed yet:"),
                    )
                    .child(QrCard { data: notes })
            }))
            .child(
                wide_button("Close")
                    .outline()
                    .on_press(move |_| open.set(None)),
            )
    }
}

/// The surface of a dialog.
pub fn sheet() -> Rect {
    rect()
        .vertical()
        .width(Size::fill())
        .max_width(Size::px(440.))
        .padding(20.)
        .spacing(14.)
        .corner_radius(20.)
        .background(palette().surface_secondary)
}

/// A dimmed overlay over the window with `content` centered on it: the wallet's own screens that
/// a page cannot imitate (payments). Taps on the dim part do nothing.
pub fn overlay(content: impl Into<Element>) -> Rect {
    rect()
        .layer(Layer::Overlay)
        .position(Position::new_global().top(0.).left(0.))
        .width(Size::window_percent(100.))
        .height(Size::window_percent(100.))
        .padding(16.)
        .background(Color::BLACK.with_a(170))
        .child(
            ScrollView::new()
                .width(Size::fill())
                .height(Size::fill())
                .child(
                    rect()
                        .width(Size::fill())
                        .padding((32., 0.))
                        .cross_align(Alignment::center())
                        .child(content),
                ),
        )
}
