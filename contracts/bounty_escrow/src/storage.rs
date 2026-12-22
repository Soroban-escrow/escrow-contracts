//! Storage layout and TTL policy for `bounty_escrow`.
//!
//! Instance entries share the contract instance TTL. Persistent entries are extended to
//! `TTL_EXTEND_TO` (120 days) whenever they are read with refresh or written while fewer
//! than `TTL_THRESHOLD` (30 days) remain. The permissionless `bump` keeper extends
//! non-terminal bounties and their active lock, totals, and unclaimed single claims, plus
//! the contract instance. See the per-key table and keeper duties in
//! `docs/CONTRACT.md#storage-keys-and-ttl`.

use soroban_sdk::{Address, Env, IntoVal, TryFromVal, Val, Vec};

use crate::errors::Error;
use crate::types::{
    Bounty, BountyState, BountyTerms, ClaimRecord, Config, DataKey, DisputeRecord, PendingUpgrade,
    RelayerLimit, RelayerUsage, TokenLimits, Totals,
};

// Ledgers close about every 5 s: 17_280 per day. Testnet max entry TTL is
// 3_110_400 ledgers (180 d). Worst case a bounty must live is
// max_duration (90 d) + grace (3 d) = 93 d; we extend to 120 d whenever the
// remaining life drops under 30 d.
pub const DAY_LEDGERS: u32 = 17_280;
pub const TTL_THRESHOLD: u32 = 30 * DAY_LEDGERS;
pub const TTL_EXTEND_TO: u32 = 120 * DAY_LEDGERS;
const _: () = assert!(TTL_EXTEND_TO - TTL_THRESHOLD >= 90 * DAY_LEDGERS);
const _: () = assert!(TTL_EXTEND_TO <= 3_110_400);
pub(crate) const MAX_BOUNTIES_LIMIT: u32 = 256;

/// Up to `limit` bounties starting at id `start`, capped at MAX_BOUNTIES_LIMIT.
/// Open and disputed bounties get their TTL extended as they are read.
pub fn get_bounties(env: &Env, start: u64, limit: u32) -> Vec<Bounty> {
    let capped_limit = limit.min(MAX_BOUNTIES_LIMIT);
    let mut list = Vec::new(env);
    if capped_limit == 0 {
        return list;
    }
    let max_id: u64 = env.storage().instance().get(&DataKey::NextId).unwrap_or(1);
    let mut id = start;
    while id < max_id && list.len() < capped_limit {
        if let Some(b) = peek_bounty(env, id) {
            if !b.status.is_terminal() {
                bump_bounty(env, id);
            }
            list.push_back(b);
        }
        id = match id.checked_add(1) {
            Some(next) => next,
            None => break,
        };
    }
    list
}

/// Number of bounties ever created (ids are 1..=count).
pub fn bounty_count(env: &Env) -> u64 {
    env.storage()
        .instance()
        .get(&DataKey::NextId)
        .unwrap_or(1u64)
        .saturating_sub(1)
}

pub fn bump_instance(env: &Env) {
    env.storage()
        .instance()
        .extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);
}

pub fn has_config(env: &Env) -> bool {
    env.storage().instance().has(&DataKey::Config)
}

/// Loads the global contract configuration and extends instance TTL, or returns
/// `Error::NotInitialized` if `init` has not yet been called.
pub fn get_config(env: &Env) -> Result<Config, Error> {
    bump_instance(env);
    env.storage()
        .instance()
        .get(&DataKey::Config)
        .ok_or(Error::NotInitialized)
}

pub fn set_config(env: &Env, c: &Config) {
    env.storage().instance().set(&DataKey::Config, c);
    bump_instance(env);
}

pub fn next_id(env: &Env) -> Result<u64, Error> {
    let id: u64 = env.storage().instance().get(&DataKey::NextId).unwrap_or(1);
    let next = id.checked_add(1).ok_or(Error::Overflow)?;
    env.storage().instance().set(&DataKey::NextId, &next);
    Ok(id)
}

pub fn get_token(env: &Env, token: &Address) -> Option<TokenLimits> {
    let key = DataKey::Token(token.clone());
    if let Some(value) = env.storage().persistent().get(&key) {
        bump_persistent(env, &key);
        return Some(value);
    }
    env.storage().instance().get(&key)
}

pub fn set_token(env: &Env, token: &Address, l: &TokenLimits) {
    let key = DataKey::Token(token.clone());
    env.storage().persistent().set(&key, l);
    bump_persistent(env, &key);
    env.storage().instance().remove(&key);
}

pub fn remove_token(env: &Env, token: &Address) {
    let key = DataKey::Token(token.clone());
    env.storage().persistent().remove(&key);
    env.storage().instance().remove(&key);
}

pub fn bump_persistent(env: &Env, key: &DataKey) {
    env.storage()
        .persistent()
        .extend_ttl(key, TTL_THRESHOLD, TTL_EXTEND_TO);
}

/// Extends a persistent entry to the maximum TTL regardless of its current remaining life.
pub fn bump_persistent_max(env: &Env, key: &DataKey) {
    env.storage()
        .persistent()
        .extend_ttl(key, TTL_EXTEND_TO, TTL_EXTEND_TO);
}

/// Typed persistent lookup with optional TTL refresh. A missing key is never
/// materialized; callers retain their existing default/error behavior.
fn read_persistent<T: TryFromVal<Env, Val>>(
    env: &Env,
    key: &DataKey,
    refresh_ttl: bool,
) -> Option<T> {
    let value = env.storage().persistent().get(key);
    if refresh_ttl && value.is_some() {
        bump_persistent(env, key);
    }
    value
}

/// Typed persistent write followed by the existing TTL policy.
fn write_persistent<T: IntoVal<Env, Val>>(env: &Env, key: &DataKey, value: &T) {
    env.storage().persistent().set(key, value);
    bump_persistent(env, key);
}

/// Reads a bounty from its terms and state entries, falling back to the legacy
/// single-record layout until it is rewritten. Storage getters return `Option`;
/// entry points map absence to domain errors.
fn read_bounty(env: &Env, id: u64, refresh_ttl: bool) -> Option<Bounty> {
    let terms_key = DataKey::BountyTerms(id);
    let state_key = DataKey::BountyState(id);
    let terms: Option<BountyTerms> = read_persistent(env, &terms_key, false);
    let state: Option<BountyState> = read_persistent(env, &state_key, false);
    if let (Some(terms), Some(state)) = (terms, state) {
        if refresh_ttl {
            bump_persistent(env, &terms_key);
            bump_persistent(env, &state_key);
        }
        return Some(Bounty {
            id: terms.id,
            maintainer: terms.maintainer,
            repo_id: terms.repo_id,
            issue: terms.issue,
            token: terms.token,
            amount: terms.amount,
            fee_bps: terms.fee_bps,
            grace_secs: terms.grace_secs,
            deadline: terms.deadline,
            relayer_allowed: terms.relayer_allowed,
            status: state.status,
            winner: state.winner,
        });
    }
    let legacy_key = DataKey::Bounty(id);
    let legacy: Bounty = read_persistent(env, &legacy_key, refresh_ttl)?;
    Some(legacy)
}

pub fn get_bounty(env: &Env, id: u64) -> Option<Bounty> {
    read_bounty(env, id, true)
}

/// Reads a bounty without extending any TTL.
pub fn peek_bounty(env: &Env, id: u64) -> Option<Bounty> {
    read_bounty(env, id, false)
}

/// Reads only the mutable bounty state without extending its TTL.
pub fn peek_bounty_state(env: &Env, id: u64) -> Option<BountyState> {
    let state: Option<BountyState> = read_persistent(env, &DataKey::BountyState(id), false);
    if let Some(state) = state {
        return Some(state);
    }
    let legacy: Bounty = read_persistent(env, &DataKey::Bounty(id), false)?;
    Some(BountyState {
        status: legacy.status,
        winner: legacy.winner,
    })
}

/// Extends both entries of a bounty using the normal TTL policy.
pub fn bump_bounty(env: &Env, id: u64) {
    let legacy_key = DataKey::Bounty(id);
    if env.storage().persistent().has(&legacy_key) {
        bump_persistent(env, &legacy_key);
        return;
    }
    bump_persistent(env, &DataKey::BountyTerms(id));
    bump_persistent(env, &DataKey::BountyState(id));
}

/// Extends both entries of a bounty to the maximum TTL.
pub fn bump_bounty_max(env: &Env, id: u64) {
    let legacy_key = DataKey::Bounty(id);
    if env.storage().persistent().has(&legacy_key) {
        bump_persistent_max(env, &legacy_key);
        return;
    }
    bump_persistent_max(env, &DataKey::BountyTerms(id));
    bump_persistent_max(env, &DataKey::BountyState(id));
}

fn write_bounty_terms(env: &Env, b: &Bounty) {
    write_persistent(
        env,
        &DataKey::BountyTerms(b.id),
        &BountyTerms {
            id: b.id,
            maintainer: b.maintainer.clone(),
            repo_id: b.repo_id,
            issue: b.issue,
            token: b.token.clone(),
            amount: b.amount,
            fee_bps: b.fee_bps,
            grace_secs: b.grace_secs,
            deadline: b.deadline,
            relayer_allowed: b.relayer_allowed,
        },
    );
}

fn write_bounty_state(env: &Env, b: &Bounty) {
    write_persistent(
        env,
        &DataKey::BountyState(b.id),
        &BountyState {
            status: b.status,
            winner: b.winner.clone(),
        },
    );
}

fn remove_legacy_bounty(env: &Env, id: u64) {
    let legacy_key = DataKey::Bounty(id);
    if env.storage().persistent().has(&legacy_key) {
        env.storage().persistent().remove(&legacy_key);
    }
}

/// Writes both terms and state. Use when terms change (funding, deadline, amount).
pub fn set_bounty(env: &Env, b: &Bounty) {
    write_bounty_terms(env, b);
    write_bounty_state(env, b);
    remove_legacy_bounty(env, b.id);
}

/// Writes only status and winner, for transitions that leave the terms unchanged.
/// A legacy single-entry bounty is promoted to the split layout on this first write.
pub fn set_bounty_state(env: &Env, b: &Bounty) {
    let legacy_key = DataKey::Bounty(b.id);
    if env.storage().persistent().has(&legacy_key) {
        write_bounty_terms(env, b);
    }
    write_bounty_state(env, b);
    remove_legacy_bounty(env, b.id);
}

pub fn get_bounty_by_issue(env: &Env, repo_id: u64, issue: u64) -> Option<Bounty> {
    // Views must not extend TTL.
    let id: u64 = read_persistent(env, &DataKey::ActiveByIssue(repo_id, issue), false)?;
    peek_bounty(env, id)
}

pub fn active_bounty(env: &Env, repo_id: u64, issue: u64) -> Option<u64> {
    let key = DataKey::ActiveByIssue(repo_id, issue);
    read_persistent(env, &key, true)
}

pub fn set_active(env: &Env, repo_id: u64, issue: u64, id: u64) {
    let key = DataKey::ActiveByIssue(repo_id, issue);
    write_persistent(env, &key, &id);
}

pub fn clear_active(env: &Env, repo_id: u64, issue: u64) {
    env.storage()
        .persistent()
        .remove(&DataKey::ActiveByIssue(repo_id, issue));
}

pub fn get_totals(env: &Env, token: &Address) -> Totals {
    let key = DataKey::Totals(token.clone());
    read_persistent(env, &key, false).unwrap_or_default()
}

/// Reads deferred credits without extending their TTL.
pub fn peek_claimable_total(env: &Env, token: &Address) -> i128 {
    read_persistent(env, &DataKey::ClaimableTotal(token.clone()), false).unwrap_or(0)
}

pub fn set_totals(env: &Env, token: &Address, t: &Totals) {
    let key = DataKey::Totals(token.clone());
    write_persistent(env, &key, t);
}

/// Used when no timeout has been set. 14 days: long enough for a maintainer to reach the arbiter, short enough
/// that a lost arbiter key does not freeze funds for long.
pub const DEFAULT_DISPUTE_TIMEOUT_SECS: u64 = 14 * 86_400;

pub fn dispute_timeout(env: &Env) -> u64 {
    env.storage()
        .instance()
        .get(&DataKey::DisputeTimeout)
        .unwrap_or(DEFAULT_DISPUTE_TIMEOUT_SECS)
}

pub fn set_dispute_timeout(env: &Env, secs: u64) {
    env.storage()
        .instance()
        .set(&DataKey::DisputeTimeout, &secs);
    bump_instance(env);
}

pub fn get_dispute(env: &Env, id: u64) -> Option<DisputeRecord> {
    let key = DataKey::Dispute(id);
    let v = env.storage().persistent().get(&key);
    if v.is_some() {
        bump_persistent(env, &key);
    }
    v
}

pub fn peek_dispute(env: &Env, id: u64) -> Option<DisputeRecord> {
    read_persistent(env, &DataKey::Dispute(id), false)
}

pub fn set_dispute(env: &Env, id: u64, r: &DisputeRecord) {
    let key = DataKey::Dispute(id);
    env.storage().persistent().set(&key, r);
    bump_persistent(env, &key);
}

pub fn get_top_ups(env: &Env, id: u64) -> u32 {
    let key = DataKey::TopUps(id);
    match env.storage().persistent().get(&key) {
        Some(n) => {
            bump_persistent(env, &key);
            n
        }
        None => 0,
    }
}

pub fn peek_top_ups(env: &Env, id: u64) -> u32 {
    read_persistent(env, &DataKey::TopUps(id), false).unwrap_or(0)
}

pub fn set_top_ups(env: &Env, id: u64, n: u32) {
    let key = DataKey::TopUps(id);
    env.storage().persistent().set(&key, &n);
    bump_persistent(env, &key);
}

pub fn get_claim(env: &Env, id: u64) -> Option<ClaimRecord> {
    let key = DataKey::Claim(id);
    let v = env.storage().persistent().get(&key);
    if v.is_some() {
        bump_persistent(env, &key);
    }
    v
}

pub fn peek_claim(env: &Env, id: u64) -> Option<ClaimRecord> {
    env.storage().persistent().get(&DataKey::Claim(id))
}

pub fn set_claim(env: &Env, id: u64, r: &ClaimRecord) {
    let key = DataKey::Claim(id);
    env.storage().persistent().set(&key, r);
    bump_persistent(env, &key);
}

pub fn get_split_claim(env: &Env, id: u64, winner: &Address) -> Option<ClaimRecord> {
    let key = DataKey::SplitClaim(id, winner.clone());
    let v = env.storage().persistent().get(&key);
    if v.is_some() {
        bump_persistent(env, &key);
    }
    v
}

pub fn set_split_claim(env: &Env, id: u64, winner: &Address, r: &ClaimRecord) {
    let key = DataKey::SplitClaim(id, winner.clone());
    env.storage().persistent().set(&key, r);
    bump_persistent(env, &key);
}

pub fn get_claimable_total(env: &Env, token: &Address) -> i128 {
    let key = DataKey::ClaimableTotal(token.clone());
    match env.storage().persistent().get(&key) {
        Some(v) => {
            bump_persistent(env, &key);
            v
        }
        None => 0,
    }
}

pub fn set_claimable_total(env: &Env, token: &Address, v: i128) {
    let key = DataKey::ClaimableTotal(token.clone());
    env.storage().persistent().set(&key, &v);
    bump_persistent(env, &key);
}

pub fn get_relayer_limit(env: &Env, token: &Address) -> Option<RelayerLimit> {
    // Instance storage shares the contract TTL, so an idle relayer cannot let the cap lapse.
    let key = DataKey::RelayerLimit(token.clone());
    if let Some(limit) = env.storage().instance().get(&key) {
        return Some(limit);
    }
    // Legacy deployments kept the limit in persistent storage; keep reading it.
    let value = env.storage().persistent().get(&key);
    if value.is_some() {
        bump_persistent(env, &key);
    }
    value
}

pub fn peek_relayer_limit(env: &Env, token: &Address) -> Option<RelayerLimit> {
    let key = DataKey::RelayerLimit(token.clone());
    env.storage()
        .instance()
        .get(&key)
        .or_else(|| env.storage().persistent().get(&key))
}

pub fn set_relayer_limit(env: &Env, token: &Address, limit: &RelayerLimit) {
    let key = DataKey::RelayerLimit(token.clone());
    env.storage().instance().set(&key, limit);
    bump_instance(env);
}

pub fn remove_relayer_limit(env: &Env, token: &Address) {
    let key = DataKey::RelayerLimit(token.clone());
    env.storage().instance().remove(&key);
    // Legacy deployments kept the limit in persistent storage.
    env.storage().persistent().remove(&key);
    // Drop the usage window too, so a later limit starts from a fresh window.
    let usage = DataKey::RelayerUsage(token.clone());
    env.storage().persistent().remove(&usage);
}

pub fn get_relayer_usage(env: &Env, token: &Address) -> RelayerUsage {
    let key = DataKey::RelayerUsage(token.clone());
    let value = env.storage().persistent().get(&key);
    if value.is_some() {
        bump_persistent(env, &key);
    }
    value.unwrap_or_default()
}

pub fn peek_relayer_usage(env: &Env, token: &Address) -> RelayerUsage {
    read_persistent(env, &DataKey::RelayerUsage(token.clone()), false).unwrap_or_default()
}

pub fn set_relayer_usage(env: &Env, token: &Address, usage: &RelayerUsage) {
    let key = DataKey::RelayerUsage(token.clone());
    env.storage().persistent().set(&key, usage);
    bump_persistent(env, &key);
}

pub fn upgrade_delay(env: &Env, fallback: u64) -> u64 {
    env.storage()
        .instance()
        .get(&DataKey::UpgradeDelay)
        .unwrap_or(fallback)
}

pub fn set_upgrade_delay(env: &Env, delay: u64) {
    env.storage().instance().set(&DataKey::UpgradeDelay, &delay);
    bump_instance(env);
}

pub fn pending_upgrade(env: &Env) -> Option<PendingUpgrade> {
    env.storage().instance().get(&DataKey::PendingUpgrade)
}

pub fn set_pending_upgrade(env: &Env, pending: &PendingUpgrade) {
    env.storage()
        .instance()
        .set(&DataKey::PendingUpgrade, pending);
    bump_instance(env);
}

pub fn clear_pending_upgrade(env: &Env) {
    env.storage().instance().remove(&DataKey::PendingUpgrade);
}

/// Relayers allowed besides `Config.relayer` (#69). Empty on deployments that never added one.
pub fn get_extra_relayers(env: &Env) -> Vec<Address> {
    env.storage()
        .instance()
        .get(&DataKey::Relayers)
        .unwrap_or_else(|| Vec::new(env))
}

pub fn set_extra_relayers(env: &Env, relayers: &Vec<Address>) {
    if relayers.is_empty() {
        env.storage().instance().remove(&DataKey::Relayers);
    } else {
        env.storage().instance().set(&DataKey::Relayers, relayers);
    }
    bump_instance(env);
}
