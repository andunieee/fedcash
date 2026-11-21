use freya::prelude::*;

use crate::ui::*;

/// Every transaction, of every federation.
#[derive(PartialEq)]
pub struct ActivityScreen;

impl Component for ActivityScreen {
    fn render(&self) -> impl IntoElement {
        let engine = use_engine();
        let refresh = use_refresh();
        let txs = use_future({
            let engine = engine.clone();
            move || {
                let _ = refresh();
                let engine = engine.clone();
                async move { engine.transactions(None).await }
            }
        });

        let body: Element = match &*txs.state() {
            FutureState::Fulfilled(Ok(list)) if list.is_empty() => {
                empty_state("No transactions yet.").into_element()
            }
            FutureState::Fulfilled(Ok(list)) => TxList {
                txs: list.clone(),
                show_federation: true,
            }
            .into_element(),
            FutureState::Fulfilled(Err(error)) => notice(error.clone(), NEGATIVE).into_element(),
            _ => loading("Loading…").into_element(),
        };

        page("Activity", false, body)
    }
}
