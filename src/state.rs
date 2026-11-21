use freya::prelude::State;
use freya_cop::CopUri;

/// A flow to open: the order screen takes it when it appears.
#[derive(Clone, PartialEq)]
pub struct FlowRequest {
    pub uri: CopUri,
    /// The session to reopen, or none for a new one.
    pub session: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
pub struct PendingFlow(pub State<Option<FlowRequest>>);

/// Bumped when the wallet's data changed, so screens load it again.
#[derive(Clone, Copy, PartialEq)]
pub struct Refresh(pub State<u64>);

/// Text scanned or pasted on the Pay screen for another screen to start with: an address to
/// withdraw to, notes to redeem, an invite code to join.
#[derive(Clone, Copy, PartialEq)]
pub struct Handoff(pub State<Option<String>>);
