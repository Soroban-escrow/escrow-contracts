use soroban_sdk::{contracttype, Address, BytesN};

use crate::{
    math::{add, sub},
    Error,
};

/// Lifecycle state of a funded bounty.
#[contracttype]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    /// Funded and eligible for release, refund after deadline plus grace, or dispute.
    Open,
    /// Paid out to one or more winners (terminal).
    Released,
    /// Returned in full to the maintainer after deadline plus grace (terminal).
    Refunded,
    /// Frozen pending arbiter resolution or dispute timeout expiry.
    Disputed,
    /// Split between winner and maintainer by the arbiter (terminal).
    Resolved,
}

impl Status {
    /// Returns whether the bounty has reached a final lifecycle state.
    pub const fn is_terminal(&self) -> bool {
        match self {
            Self::Released | Self::Refunded | Self::Resolved => true,
            Self::Open | Self::Disputed => false,
        }
    }
}

/// Full on-chain view of a bounty combining its funding terms and current settlement state.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Bounty {
    /// Monotonically increasing bounty identifier assigned when funded.
    pub id: u64,
    /// Account that funded the bounty and may release, refund, extend, or top it up.
    pub maintainer: Address,
    /// External GitHub repository identifier linked to the bounty.
    pub repo_id: u64,
    /// External GitHub issue number within `repo_id` locked while the bounty is active.
    pub issue: u64,
    /// Stellar token contract address (SAC or SEP-41) held in escrow.
    pub token: Address,
    /// Total funded principal in smallest token units (e.g. stroops).
    pub amount: i128,
    /// Platform fee rate snapshotted at funding, in basis points (1/10_000; fee rounded down via floor).
    pub fee_bps: u32,
    /// Post-deadline grace period snapshotted at funding in seconds so later `set_grace` calls do not affect existing bounties (#163).
    pub grace_secs: u64,
    /// Bounty deadline as a Unix timestamp in seconds.
    pub deadline: u64,
    /// Whether the configured relayer may trigger release on the maintainer's behalf.
    pub relayer_allowed: bool,
    /// Current lifecycle state of the bounty.
    pub status: Status,
    /// Single-winner payout recipient once released or resolved, or `None`.
    pub winner: Option<Address>,
    // #183: created_at removed — derivable from the Funded event emitted
    // at creation time. Dropping it shrinks the serialised Bounty by ~16 bytes
    // (u64 + alignment), reducing rent and CPU on every set_bounty rewrite.
    // Migration cost: a one-time read of the Funded event for each bounty
    // if a historical timestamp is ever needed; not stored on-chain.
}

/// Immutable terms are kept separately from settlement state so status-only
/// transitions do not rewrite the full bounty record.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BountyTerms {
    /// Monotonically increasing bounty identifier assigned when funded.
    pub id: u64,
    /// Account that funded the bounty.
    pub maintainer: Address,
    /// External GitHub repository identifier linked to the bounty.
    pub repo_id: u64,
    /// External GitHub issue number within `repo_id`.
    pub issue: u64,
    /// Stellar token contract address held in escrow.
    pub token: Address,
    /// Total funded principal in smallest token units (e.g. stroops).
    pub amount: i128,
    /// Snapshotted platform fee rate in basis points (1/10_000; fee rounded down via floor).
    pub fee_bps: u32,
    /// Snapshotted post-deadline grace period before refund eligibility, in seconds.
    pub grace_secs: u64,
    /// Bounty deadline as a Unix timestamp in seconds.
    pub deadline: u64,
    /// Whether the configured relayer may trigger release on this bounty.
    pub relayer_allowed: bool,
}

/// Mutable settlement state stored separately from `BountyTerms`.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BountyState {
    /// Current lifecycle state of the bounty.
    pub status: Status,
    /// Single-winner payout recipient once released or resolved, or `None`.
    pub winner: Option<Address>,
}

/// Per-token allowlist bounds and optional fee override.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TokenLimits {
    /// Minimum allowed funding amount in smallest token units.
    pub min_amount: i128,
    /// Maximum allowed total bounty principal (including top-ups) in smallest token units.
    pub max_amount: i128,
    /// Optional per-token fee override in basis points (1/10_000; defaults to `Config.fee_bps` when `None`).
    pub fee_bps: Option<u32>,
}

/// Single recipient share entry passed to `release_split`.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WinnerShare {
    /// Account address receiving this split share.
    pub winner: Address,
    /// Recipient share in basis points (1/10_000); all shares in a split must sum to 10_000.
    pub share_bps: u32,
}

/// Computed per-winner payout entry returned by `release_split`.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SplitPayout {
    /// Recipient account address.
    pub winner: Address,
    /// Net payout in smallest token units (`floor(net * share_bps / 10_000)`; rounding dust goes to the first winner).
    pub amount: i128,
}

/// Rolling release volume cap configured for the relayer on a token.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelayerLimit {
    /// Rolling window duration in seconds over which relayer releases are summed.
    pub window_secs: u64,
    /// Maximum cumulative principal the relayer may release per window, in smallest token units.
    pub cap: i128,
}

/// Current relayer release quota snapshot for a token.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelayerQuota {
    /// Principal already released by the relayer in the active window, in smallest token units.
    pub used: i128,
    /// Remaining principal the relayer may release in the active window, in smallest token units.
    pub remaining: i128,
    /// Unix timestamp in seconds when the current rolling window resets.
    pub resets_at: u64,
}

/// Stored rolling-window usage tracker for relayer releases on a token.
#[contracttype]
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RelayerUsage {
    /// Unix timestamp in seconds when the current rolling window started.
    pub window_start: u64,
    /// Cumulative principal released by the relayer during the active window, in smallest token units.
    pub released: i128,
}

/// Timelocked contract Wasm upgrade proposal awaiting execution or cancellation.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PendingUpgrade {
    /// 32-byte SHA-256 hash of the uploaded target Wasm binary.
    pub wasm_hash: BytesN<32>,
    /// Earliest Unix timestamp in seconds at which `execute_upgrade` may run.
    pub eta: u64,
    /// Unix timestamp in seconds after which the proposal expires and can no longer execute.
    pub expires_at: u64,
}

/// Combined contract roles, fee and timing policy, pause state, and optional guardian.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Config {
    /// Account authorized to update configuration, pause/unpause, and propose upgrades.
    pub admin: Address,
    /// Account authorized to release opted-in bounties within configured rolling caps.
    pub relayer: Address,
    /// Account authorized to open disputes and resolve disputed bounties.
    pub arbiter: Address,
    /// Account receiving withdrawn protocol fees.
    pub treasury: Address,
    /// Default platform fee rate in basis points (1/10_000; max 1_000; fee rounded down via floor).
    pub fee_bps: u32,
    /// Default post-deadline grace period before refund eligibility, in seconds.
    pub grace_secs: u64,
    /// Shortest allowed duration from funding time to deadline, in seconds.
    pub min_duration_secs: u64,
    /// Longest allowed duration from funding time to deadline, in seconds.
    pub max_duration_secs: u64,
    /// Whether new bounty funding and top-ups are currently paused.
    pub paused: bool,
    /// Optional fast-pause key that can call `pause` only and never unpause or move funds (#175).
    pub guardian: Option<Address>,
}

/// Initialization arguments grouped into one Soroban ABI value (#114).
///
/// This changes the function input shape but not the stored `Config` layout.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InitParams {
    /// Initial admin account address.
    pub admin: Address,
    /// Initial relayer account address.
    pub relayer: Address,
    /// Initial arbiter account address.
    pub arbiter: Address,
    /// Initial treasury account address receiving withdrawn fees.
    pub treasury: Address,
    /// Initial default platform fee rate in basis points (1/10_000; max 1_000).
    pub fee_bps: u32,
    /// Initial post-deadline grace period before refund eligibility, in seconds.
    pub grace_secs: u64,
    /// Minimum allowed bounty duration from funding time to deadline, in seconds.
    pub min_duration_secs: u64,
    /// Maximum allowed bounty duration from funding time to deadline, in seconds.
    pub max_duration_secs: u64,
}

/// Funding arguments grouped into one Soroban ABI value (#114).
///
/// This changes the function input shape but not the stored `Bounty` layout.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FundBountyParams {
    /// Account funding the bounty and authorizing the token transfer.
    pub maintainer: Address,
    /// External GitHub repository identifier linked to the bounty.
    pub repo_id: u64,
    /// External GitHub issue number within `repo_id`.
    pub issue: u64,
    /// Allowlisted Stellar token contract address to lock in escrow.
    pub token: Address,
    /// Principal amount to lock in smallest token units (within token min/max limits).
    pub amount: i128,
    /// Bounty deadline as a Unix timestamp in seconds.
    pub deadline: u64,
    /// Whether the configured relayer may trigger release on this bounty.
    pub relayer_allowed: bool,
}

/// Stored administrative and operational role addresses.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RolesConfig {
    /// Admin account address.
    pub admin: Address,
    /// Relayer account address.
    pub relayer: Address,
    /// Arbiter account address.
    pub arbiter: Address,
    /// Treasury account address receiving withdrawn fees.
    pub treasury: Address,
}

/// Stored default fee and duration policy applied to newly funded bounties.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PolicyConfig {
    /// Default platform fee rate in basis points (1/10_000; fee rounded down via floor).
    pub fee_bps: u32,
    /// Default post-deadline grace period before refund eligibility, in seconds.
    pub grace_secs: u64,
    /// Shortest allowed bounty duration from funding time to deadline, in seconds.
    pub min_duration_secs: u64,
    /// Longest allowed bounty duration from funding time to deadline, in seconds.
    pub max_duration_secs: u64,
}

/// Per-token accounting.
///
/// Books invariant: `funded == released_net + fees + refunded + held`.
/// Real balance invariant: `held + ClaimableTotal(token) + accrued_fees == token.balance(contract)`.
/// `fees` is cumulative fees accrued (including withdrawn); `accrued_fees` is the part still
/// held in the contract and paid out by `withdraw_fees`.
#[contracttype]
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Totals {
    /// Cumulative principal funded across all bounties, in smallest token units.
    pub funded: i128,
    /// Cumulative net payouts actually transferred to winners (including claimed deferred payouts), in smallest token units.
    pub released_net: i128,
    /// Cumulative protocol fees accrued (including withdrawn fees), in smallest token units (`floor(amount * fee_bps / 10_000)`).
    pub fees: i128,
    /// Cumulative principal returned to maintainers via refunds or dispute splits, in smallest token units.
    pub refunded: i128,
    /// Active bounty principal currently escrowed (excluding deferred claims and accrued fees), in smallest token units.
    pub held: i128,
    /// Unwithdrawn protocol fees currently held in the contract awaiting `withdraw_fees`, in smallest token units.
    pub accrued_fees: i128,
}

impl Totals {
    pub(crate) fn record_fund(&mut self, amount: i128) -> Result<(), Error> {
        let funded = add(self.funded, amount)?;
        let held = add(self.held, amount)?;
        self.funded = funded;
        self.held = held;
        Ok(())
    }

    pub(crate) fn record_payout(
        &mut self,
        amount: i128,
        net: i128,
        fee: i128,
        paid: bool,
    ) -> Result<(), Error> {
        let released_net = if paid {
            add(self.released_net, net)?
        } else {
            self.released_net
        };
        let fees = add(self.fees, fee)?;
        let accrued_fees = add(self.accrued_fees, fee)?;
        let held = sub(self.held, amount)?;
        self.released_net = released_net;
        self.fees = fees;
        self.accrued_fees = accrued_fees;
        self.held = held;
        Ok(())
    }

    pub(crate) fn record_refund(&mut self, amount: i128) -> Result<(), Error> {
        let refunded = add(self.refunded, amount)?;
        let held = sub(self.held, amount)?;
        self.refunded = refunded;
        self.held = held;
        Ok(())
    }

    pub(crate) fn record_claim(&mut self, net: i128) -> Result<(), Error> {
        self.released_net = add(self.released_net, net)?;
        Ok(())
    }

    pub(crate) fn record_fee_withdrawal(&mut self) -> i128 {
        let amount = self.accrued_fees;
        self.accrued_fees = 0;
        amount
    }

    pub(crate) fn record_resolution(
        &mut self,
        amount: i128,
        winner_net: i128,
        fee: i128,
        maintainer_amount: i128,
        winner_paid: bool,
    ) -> Result<(), Error> {
        let released_net = if winner_net > 0 && winner_paid {
            add(self.released_net, winner_net)?
        } else {
            self.released_net
        };
        let fees = add(self.fees, fee)?;
        let accrued_fees = add(self.accrued_fees, fee)?;
        let refunded = add(self.refunded, maintainer_amount)?;
        let held = sub(self.held, amount)?;
        self.released_net = released_net;
        self.fees = fees;
        self.accrued_fees = accrued_fees;
        self.refunded = refunded;
        self.held = held;
        Ok(())
    }
}

/// Written by `open_dispute`. Its presence means the bounty has used its one dispute.
/// `opened_by` is the maintainer or arbiter that opened it; `None` only for records
/// written before #273.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DisputeRecord {
    /// Unix timestamp in seconds when the dispute was opened.
    pub opened_at: u64,
    /// Maintainer or arbiter that opened the dispute (`None` only for records written before #273).
    pub opened_by: Option<Address>,
}

/// A winner payout that could not be transferred at release time (for example, no trustline).
/// The net stays in the contract until `claim` pays it.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClaimRecord {
    /// Account address eligible to claim the deferred payout.
    pub winner: Address,
    /// Deferred net payout in smallest token units (after fee floor deduction).
    pub net: i128,
    /// Whether the deferred payout has already been claimed.
    pub claimed: bool,
}

/// Settlement breakdown returned by `release` and `release_quote`.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReleaseSettlement {
    /// Winner's net payout in smallest token units (`amount - fee`; rounding dust goes to the winner).
    pub net: i128,
    /// Protocol fee in smallest token units (`floor(amount * fee_bps / 10_000)`).
    pub fee: i128,
    /// Whether direct transfer failed and `net` was deferred to a claimable balance.
    pub deferred: bool,
}

/// Settlement breakdown returned by `refund`.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RefundSettlement {
    /// Full principal refunded to the maintainer in smallest token units (no fee deducted).
    pub amount: i128,
}

/// Settlement breakdown returned by `resolve` and `resolve_quote`.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolveSettlement {
    /// Winner's net payout in smallest token units (`portion - fee`, where `portion = floor(amount * winner_bps / 10_000)`).
    pub winner_net: i128,
    /// Protocol fee on the winner's portion in smallest token units (`floor(portion * fee_bps / 10_000)`).
    pub fee: i128,
    /// Remainder returned to the maintainer in smallest token units (`amount - portion`; split rounding dust stays with the maintainer).
    pub maintainer_amount: i128,
    /// Whether transfer to the winner failed and `winner_net` was deferred to a claimable balance.
    pub winner_deferred: bool,
}

/// Storage keys for the bounty escrow contract.
///
/// # Important: Variants must only be appended
///
/// DataKey variants are encoded by position (discriminant). Inserting a variant
/// in the middle of the enum would renumber every later variant and cause all
/// existing contract data to be misinterpreted after an upgrade, leading to
/// silent data corruption. New variants must always be appended to the end.
/// The snapshot test `storage_key_encoding_snapshot` in `test/mod.rs` will
/// fail if this rule is violated, preventing accidental data loss.
#[contracttype]
pub enum DataKey {
    /// Legacy combined `Config` record in instance storage.
    Config,
    /// Split `RolesConfig` record in instance storage.
    Roles,
    /// Split `PolicyConfig` record in instance storage.
    Policy,
    /// Pause flag in instance storage.
    Paused,
    /// Monotonic counter for the next bounty ID in instance storage.
    NextId,
    /// Legacy combined `Bounty` record keyed by bounty ID.
    Bounty(u64),
    /// Immutable `BountyTerms` record keyed by bounty ID.
    BountyTerms(u64),
    /// Mutable `BountyState` record keyed by bounty ID.
    BountyState(u64),
    /// Active bounty ID lock keyed by `(repo_id, issue)`.
    ActiveByIssue(u64, u64),
    /// Allowlisted `TokenLimits` keyed by token address.
    Token(Address),
    /// Per-token `Totals` accounting record keyed by token address.
    Totals(Address),
    /// Instance storage dispute timeout duration in seconds; kept out of `Config` so existing deployments keep decoding their config.
    DisputeTimeout,
    /// `DisputeRecord` keyed by bounty ID.
    Dispute(u64),
    /// Top-up count keyed by bounty ID.
    TopUps(u64),
    /// Single-winner deferred `ClaimRecord` keyed by bounty ID.
    Claim(u64),
    /// Deferred share of a `release_split` payout, keyed by `(bounty_id, winner)`.
    SplitClaim(u64, Address),
    /// Sum of unclaimed winner credits per token in smallest token units (`held + claimable_total + accrued_fees == balance`).
    ClaimableTotal(Address),
    /// Per-token `RelayerLimit` cap keyed by token address.
    RelayerLimit(Address),
    /// Per-token `RelayerUsage` rolling-window tracker keyed by token address.
    RelayerUsage(Address),
    /// Timelock delay in seconds for contract upgrades in instance storage.
    UpgradeDelay,
    /// Currently active `PendingUpgrade` proposal in instance storage.
    PendingUpgrade,
}
