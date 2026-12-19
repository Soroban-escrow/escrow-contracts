use soroban_sdk::{contractevent, contracttype, Address, BytesN, Symbol, Vec};

use crate::types::SplitPayout;

#[contractevent(topics = ["bounty", "fees_withdrawn"])]
pub struct FeesWithdrawn {
    #[topic]
    pub token: Address,
    pub treasury: Address,
    pub amount: i128,
}

#[contractevent(topics = ["bounty", "funded"])]
pub struct Funded {
    #[topic]
    pub id: u64,
    pub maintainer: Address,
    pub repo_id: u64,
    pub issue: u64,
    pub token: Address,
    pub amount: i128,
    pub fee_bps: u32,
    pub grace_secs: u64,
    pub deadline: u64,
    pub relayer_allowed: bool,
}

#[contractevent(topics = ["bounty", "released"])]
pub struct Released {
    #[topic]
    pub id: u64,
    pub winner: Address,
    pub net: i128,
    pub fee: i128,
    pub caller: Address,
    /// True when the winner could not be paid now and the net is claimable later.
    pub deferred: bool,
    /// The merged pull request number that triggered this payout (#70).
    pub pr_number: u64,
}

#[contractevent(topics = ["bounty", "released_split"])]
pub struct ReleasedSplit {
    #[topic]
    pub id: u64,
    pub payouts: Vec<SplitPayout>,
    pub fee: i128,
    pub caller: Address,
    /// Winners whose transfer failed; each can collect with `claim`.
    pub deferred: Vec<Address>,
}

#[contractevent(topics = ["bounty", "refunded"])]
pub struct Refunded {
    #[topic]
    pub id: u64,
    pub amount: i128,
}

#[contractevent(topics = ["bounty", "disputed"])]
pub struct Disputed {
    #[topic]
    pub id: u64,
    pub caller: Address,
}

#[contractevent(topics = ["bounty", "resolved"])]
pub struct Resolved {
    #[topic]
    pub id: u64,
    pub winner: Option<Address>,
    pub winner_net: i128,
    pub fee: i128,
    pub maintainer_amount: i128,
    pub winner_deferred: bool,
}

#[contractevent(topics = ["bounty", "initialized"])]
pub struct Initialized {
    #[topic]
    pub admin: Address,
    #[topic]
    pub relayer: Address,
    #[topic]
    pub arbiter: Address,
    #[topic]
    pub treasury: Address,
    pub fee_bps: u32,
    pub grace_secs: u64,
    pub min_duration_secs: u64,
    pub max_duration_secs: u64,
    pub paused: bool,
}

#[contractevent(topics = ["bounty", "config"])]
pub struct ConfigChanged {
    #[topic]
    pub field: Symbol,
    pub old_value: Option<ConfigValue>,
    pub new_value: Option<ConfigValue>,
}

/// Typed configuration values carried by `ConfigChanged` events.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ConfigValue {
    FeeBps(u32),
    GraceSecs(u64),
    Durations(u64, u64),
    Role(Address),
}

/// #266: emitted by `set_guardian`. `guardian` is `None` when the guardian is cleared.
#[contractevent(topics = ["bounty", "guardian_set"])]
pub struct GuardianSet {
    pub guardian: Option<Address>,
}

#[contractevent(topics = ["bounty", "token_set"])]
pub struct TokenSet {
    #[topic]
    pub token: Address,
    pub min: i128,
    pub max: i128,
    /// Per-token fee override in basis points, or `None` to use the global fee.
    pub fee_bps: Option<u32>,
}

#[contractevent(topics = ["bounty", "token_removed"])]
pub struct TokenRemoved {
    #[topic]
    pub token: Address,
}

#[contractevent(topics = ["bounty", "paused"])]
pub struct Paused {}

#[contractevent(topics = ["bounty", "unpaused"])]
pub struct Unpaused {}

#[contractevent(topics = ["bounty", "upgraded"])]
pub struct Upgraded {
    pub wasm_hash: BytesN<32>,
}

#[contractevent(topics = ["bounty", "upgrade_proposed"])]
pub struct UpgradeProposed {
    pub wasm_hash: BytesN<32>,
    pub eta: u64,
}

#[contractevent(topics = ["bounty", "upgrade_cancelled"])]
pub struct UpgradeCancelled {
    pub wasm_hash: BytesN<32>,
}

#[contractevent(topics = ["bounty", "deadline_extended"])]
pub struct DeadlineExtended {
    #[topic]
    pub id: u64,
    pub old_deadline: u64,
    pub new_deadline: u64,
}

#[contractevent(topics = ["bounty", "topped_up"])]
pub struct ToppedUp {
    #[topic]
    pub id: u64,
    pub extra: i128,
    pub new_amount: i128,
}

#[contractevent(topics = ["bounty", "dispute_expired"])]
pub struct DisputeExpired {
    #[topic]
    pub id: u64,
    /// Bounty deadline after the dispute time was added back.
    pub new_deadline: u64,
}

#[contractevent(topics = ["bounty", "claimed"])]
pub struct Claimed {
    #[topic]
    pub id: u64,
    pub winner: Address,
    pub net: i128,
}

/// The arbiter recorded the evidence behind a resolution. Emitted only by
/// `resolve_with_evidence`, right after `resolved`.
#[contractevent(topics = ["bounty", "evidence"])]
pub struct EvidenceRecorded {
    #[topic]
    pub id: u64,
    pub arbiter: Address,
    /// SHA-256 digest of the evidence bundle; see docs/CONTRACT.md.
    pub evidence_hash: BytesN<32>,
}

/// The maintainer's payout could not be transferred now; the amount is claimable with `claim_maintainer`.
#[contractevent(topics = ["bounty", "maintainer_deferred"])]
pub struct MaintainerDeferred {
    #[topic]
    pub id: u64,
    pub maintainer: Address,
    pub amount: i128,
}

/// The maintainer revoked relayer-initiated release on this bounty (#73). One-way: once
/// disabled, `relayer_allowed` cannot be turned back on for this bounty.
#[contractevent(topics = ["bounty", "relayer_disabled"])]
pub struct RelayerDisabled {
    #[topic]
    pub id: u64,
}

/// The maintainer and arbiter co-signed cancellation of an open bounty before its deadline (#71).
#[contractevent(topics = ["bounty", "cancelled"])]
pub struct Cancelled {
    #[topic]
    pub id: u64,
    pub amount: i128,
}
