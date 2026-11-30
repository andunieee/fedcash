use freya::prelude::*;

use crate::{
    engine::{DEFAULT_RELAYS, display_relay, normalize_relay},
    ui::*,
};

/// The relays as the setting shows them, without the `wss://` they all have.
fn shown(relays: &[String]) -> String {
    relays
        .iter()
        .map(|relay| display_relay(relay))
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(PartialEq)]
pub struct SettingsScreen;

impl Component for SettingsScreen {
    fn render(&self) -> impl IntoElement {
        let engine = use_engine();
        let mut show_phrase = use_state(|| false);
        let colors = palette();
        let mut relays = use_state({
            let engine = engine.clone();
            move || shown(&engine.relays())
        });
        let mut relay_message = use_state(|| None::<Result<String, String>>);

        let current = shown(&engine.relays());

        let phrase = if show_phrase() {
            engine.recovery_phrase()
        } else {
            "•••• •••• •••• •••• •••• •••• •••• •••• •••• •••• •••• ••••".to_owned()
        };

        page(
            "Settings",
            false,
            form(
                rect()
                    .width(Size::fill())
                    .spacing(20.)
                    .child(section(
                        "Route sources",
                        rect()
                            .width(Size::fill())
                            .padding((12., 0.))
                            .spacing(10.)
                            .child(Input::new(relays).width(Size::fill()).placeholder("nos.lol, relay.primal.net"))
                            .maybe_child(relay_message.read().clone().map(|m| match m {
                                Ok(text) => notice(text, POSITIVE),
                                Err(text) => notice(text, NEGATIVE),
                            }))
                            .child(
                                button()
                                    .outline()
                                    .enabled(relays.read().trim() != current)
                                    .on_press({
                                        let engine = engine.clone();
                                        move |_| {
                                            let list: Vec<String> = relays
                                                .read()
                                                .split(|c: char| c == '\n' || c == ',' || c.is_whitespace())
                                                .filter_map(normalize_relay)
                                                .collect();
                                            relay_message.set(Some(
                                                engine.set_relays(list.clone()).map(|_| "Saved.".to_owned()),
                                            ));
                                            relays.set(shown(&list));
                                        }
                                    })
                                    .child("Save relays"),
                            )
                            .child(
                                button().outline().on_press({
                                    let mut relays = relays;
                                    move |_| {
                                        let defaults: Vec<String> =
                                            DEFAULT_RELAYS.iter().map(|r| (*r).to_owned()).collect();
                                        relays.set(shown(&defaults));
                                        relay_message.set(None);
                                    }
                                })
                                .child("Use the defaults"),
                            ),
                    ))
                    .child(section(
                        "Recovery phrase",
                        rect()
                            .width(Size::fill())
                            .padding((12., 0.))
                            .spacing(10.)
                            .child(if show_phrase() {
                                SelectableText::new().span(phrase).into_element()
                            } else {
                                label().text(phrase).into_element()
                            })
                            .child(
                                label()
                                    .font_size(12.)
                                    .color(colors.text_secondary)
                                    .text("These twelve words are the keys to your funds, in every federation and on Cassis. Write them down and keep them private."),
                            )
                            .child(
                                button()
                                    .outline()
                                    .on_press(move |_| show_phrase.set(!show_phrase()))
                                    .child(if show_phrase() { "Hide" } else { "Show" }),
                            ),
                    ))
                    .child(section(
                        "About this wallet",
                        rect()
                            .width(Size::fill())
                            .child(kv_row("Cassis node", engine.node_id()))
                            .child(divider())
                            .child(kv_row("Data", engine.data_dir().display().to_string())),
                    )),
            ),
        )
    }
}
