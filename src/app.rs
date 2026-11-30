use freya::{icons::lucide, prelude::*, router::*};

use crate::{
    engine::Engine,
    screens::*,
    state::{Handoff, PendingFlow, Refresh},
    ui::{ACCENT, NEGATIVE, icon, notice, palette, use_wide},
};

/// Extra breathing room under the nav tabs. On Android the system bar insets are
/// applied as padding on the root element, so no extra space is needed.
const BOTTOM_INSET: f32 = if cfg!(target_os = "android") { 0. } else { 6. };
/// The width of the navigation rail of wide windows.
const RAIL: f32 = 232.;

pub fn wallet_theme(dark: bool) -> Theme {
    let mut theme = if dark { dark_theme() } else { light_theme() };
    theme.name = if dark { "dark" } else { "light" };
    theme.colors = if dark {
        ColorsSheet {
            primary: ACCENT,
            secondary: Color::from_rgb(40, 80, 150),
            tertiary: Color::from_rgb(58, 112, 205),
            background: Color::from_rgb(13, 14, 22),
            surface_primary: Color::from_rgb(42, 44, 62),
            surface_secondary: Color::from_rgb(25, 27, 40),
            surface_tertiary: Color::from_rgb(19, 20, 31),
            border: Color::from_rgb(44, 46, 64),
            text_secondary: Color::from_rgb(150, 152, 175),
            text_highlight: ACCENT,
            ..DARK_COLORS
        }
    } else {
        ColorsSheet {
            primary: ACCENT,
            secondary: Color::from_rgb(40, 80, 150),
            tertiary: Color::from_rgb(58, 112, 205),
            background: Color::from_rgb(243, 244, 250),
            surface_primary: Color::from_rgb(218, 220, 235),
            surface_secondary: Color::WHITE,
            surface_tertiary: Color::from_rgb(232, 234, 245),
            text_secondary: Color::from_rgb(98, 100, 125),
            text_highlight: ACCENT,
            ..LIGHT_COLORS
        }
    };
    theme
}

/// Where the wallet keeps its files.
fn data_dir() -> std::path::PathBuf {
    #[cfg(target_os = "android")]
    {
        use freya::prelude::GlobalContexts;
        use winit::platform::android::activity::AndroidApp;
        if let Some(dir) = GlobalContexts::get()
            .try_get_context::<AndroidApp>()
            .and_then(|app| app.internal_data_path())
        {
            return dir;
        }
    }
    default_dir()
}

#[cfg(not(target_os = "android"))]
fn default_dir() -> std::path::PathBuf {
    std::env::var_os("FEDCASH_HOME")
        .map(Into::into)
        .or_else(|| {
            std::env::var_os("XDG_DATA_HOME").map(|d| std::path::PathBuf::from(d).join("fedcash"))
        })
        .or_else(|| {
            std::env::var_os("HOME")
                .map(|d| std::path::PathBuf::from(d).join(".local/share/fedcash"))
        })
        .unwrap_or_else(|| std::path::PathBuf::from("fedcash-data"))
}

#[cfg(target_os = "android")]
fn default_dir() -> std::path::PathBuf {
    std::path::PathBuf::from("fedcash-data")
}

pub fn app() -> impl IntoElement {
    use_init_theme(|| wallet_theme(true));
    let flow = use_state(|| None);
    use_provide_context(move || PendingFlow(flow));
    let handoff = use_state(|| None::<String>);
    use_provide_context(move || Handoff(handoff));
    let refresh = use_state(|| 0u64);
    use_provide_context(move || Refresh(refresh));

    // Opening the wallet takes the database and the node; it happens once, with the first frame.
    let engine = use_hook(|| Engine::start(&data_dir()));
    match engine {
        Ok(engine) => {
            use_provide_context(move || engine.clone());
            Router::<Route>::new(RouterConfig::default).into_element()
        }
        Err(error) => rect()
            .expanded()
            .theme_background()
            .padding(24.)
            .center()
            .child(notice(
                format!("The wallet could not start: {error}"),
                NEGATIVE,
            ))
            .into_element(),
    }
}

mod route {
    // The router parses each path segment with `map_err`, and a `String` segment cannot fail, so
    // the closure it writes takes an uninhabited error and the compiler calls the body
    // unreachable. Only scoping the allow over the derive's output silences it.
    #![allow(unreachable_code)]

    use super::*;

    #[derive(Routable, Clone, PartialEq)]
    #[rustfmt::skip]
    pub enum Route {
        #[layout(Shell)]
            #[route("/", HomeScreen)]
            Home,
            #[route("/deposit", DepositScreen)]
            Deposit,
            #[route("/withdraw", WithdrawScreen)]
            Withdraw,
            #[route("/send", SendEcashScreen)]
            SendEcash,
            #[route("/receive", ReceiveEcashScreen)]
            ReceiveEcash,
            #[route("/federations", FederationsScreen)]
            Federations,
            #[route("/activity", ActivityScreen)]
            Activity,
            #[route("/pay", PayScreen)]
            Pay,
            #[route("/order", OrderScreen)]
            Order,
            #[route("/settings", SettingsScreen)]
            Settings,
    }
}

pub use route::Route;

impl Route {
    /// The tab a screen belongs to.
    fn tab(&self) -> Route {
        match self {
            Route::Deposit | Route::Withdraw | Route::SendEcash | Route::ReceiveEcash => {
                Route::Home
            }
            Route::Order => Route::Pay,
            other => other.clone(),
        }
    }
}

const TABS: [(Route, &str, fn() -> Bytes); 5] = [
    (Route::Home, "Wallet", lucide::wallet),
    (Route::Pay, "Pay", lucide::qr_code),
    (Route::Activity, "Activity", lucide::list),
    (Route::Federations, "Federations", lucide::landmark),
    (Route::Settings, "Settings", lucide::settings),
];

#[derive(PartialEq)]
struct Shell;

impl Component for Shell {
    fn render(&self) -> impl IntoElement {
        let colors = palette();
        let insets = crate::insets::use_insets();
        let wide = use_wide();
        let outlet = rect()
            .width(if wide { Size::flex(1.) } else { Size::fill() })
            .height(if wide { Size::fill() } else { Size::flex(1.) })
            .child(Outlet::<Route>::new());

        let root = rect()
            .native_router()
            .expanded()
            .content(Content::flex())
            .theme_background()
            .theme_color()
            .padding((insets.top, insets.right, insets.bottom, insets.left));

        if wide {
            root.horizontal()
                .child(
                    rect()
                        .width(Size::px(RAIL))
                        .height(Size::fill())
                        .padding((20., 12.))
                        .spacing(6.)
                        .background(colors.surface_tertiary)
                        .border(
                            Border::new()
                                .fill(colors.border)
                                .width(BorderWidth {
                                    right: 1.,
                                    ..Default::default()
                                })
                                .alignment(BorderAlignment::Inner),
                        )
                        .child(
                            rect()
                                .horizontal()
                                .spacing(10.)
                                .padding((0., 8., 18., 8.))
                                .cross_align(Alignment::center())
                                .child(icon(lucide::landmark(), 24., ACCENT))
                                .child(
                                    label()
                                        .font_size(20.)
                                        .font_weight(FontWeight::BOLD)
                                        .text("Fedcash"),
                                ),
                        )
                        .children(TABS.map(|(route, name, glyph)| {
                            NavItem {
                                route,
                                label: name,
                                icon: glyph(),
                                wide: true,
                            }
                            .into_element()
                        })),
                )
                .child(outlet)
        } else {
            root.child(outlet).child(
                // Over the keyboard the tabs would only take room from the field being typed in.
                if insets.keyboard {
                    rect()
                } else {
                    rect()
                        .horizontal()
                        .width(Size::fill())
                        .content(Content::flex())
                        .padding((8., 4., BOTTOM_INSET, 4.))
                        .background(colors.surface_tertiary)
                        .border(
                            Border::new()
                                .fill(colors.border)
                                .width(BorderWidth {
                                    top: 1.,
                                    ..Default::default()
                                })
                                .alignment(BorderAlignment::Inner),
                        )
                        .children(TABS.map(|(route, name, glyph)| {
                            NavItem {
                                route,
                                label: name,
                                icon: glyph(),
                                wide: false,
                            }
                            .into_element()
                        }))
                },
            )
        }
    }
}

/// A tab: a column of the bottom bar, or a row of the rail.
#[derive(PartialEq)]
struct NavItem {
    route: Route,
    label: &'static str,
    icon: Bytes,
    wide: bool,
}

impl Component for NavItem {
    fn render(&self) -> impl IntoElement {
        let current = use_route::<Route>();
        let colors = palette();
        let active = current.tab() == self.route;
        let color = if active {
            ACCENT
        } else {
            colors.text_secondary
        };
        let route = self.route.clone();
        let item = rect()
            .corner_radius(12.)
            .cursor(CursorIcon::Pointer)
            .on_press(move |_| {
                if RouterContext::get().current::<Route>() != route {
                    let _ = RouterContext::get().replace(route.clone());
                }
            });

        if self.wide {
            item.horizontal()
                .width(Size::fill())
                .padding((10., 12.))
                .spacing(12.)
                .cross_align(Alignment::center())
                .maybe(active, |el| el.background(ACCENT.with_a(30)))
                .child(icon(self.icon.clone(), 20., color))
                .child(
                    label()
                        .font_size(15.)
                        .font_weight(if active {
                            FontWeight::BOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .color(if active {
                            colors.text_primary
                        } else {
                            colors.text_secondary
                        })
                        .text(self.label),
                )
        } else {
            item.width(Size::flex(1.))
                .center()
                .spacing(4.)
                .padding((6., 0.))
                .child(icon(self.icon.clone(), 22., color))
                .child(
                    label()
                        .font_size(11.)
                        .max_lines(1)
                        .color(color)
                        .text(self.label),
                )
        }
    }
}
