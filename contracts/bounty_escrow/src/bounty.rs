//! Bounty lifecycle (fund, release, refund, disputes) and read-only views.
//!
//! Bodies of the entry points in lib.rs; the contract surface stays in lib.rs.

use super::*;

pub(crate) fn fund_bounty(env: Env, params: FundBountyParams) -> Result<u64, Error> {
    let FundBountyParams {
        maintainer,
        repo_id,
        issue,
        token,
        amount,
        deadline,
        relayer_allowed,
    } = params;
    maintainer.require_auth();
    let cfg = storage::get_config(&env)?;
    if cfg.paused {
        return Err(Error::Paused);
    }
    let limits = storage::get_token(&env, &token).ok_or(Error::TokenNotAllowed)?;
    if amount < limits.min_amount {
        return Err(Error::AmountTooSmall);
    }
    if amount > limits.max_amount {
        return Err(Error::AmountTooLarge);
    }
    let now = env.ledger().timestamp();
    let earliest = now
        .checked_add(cfg.min_duration_secs)
        .ok_or(Error::Overflow)?;
    let latest = now
        .checked_add(cfg.max_duration_secs)
        .ok_or(Error::Overflow)?;
    if deadline < earliest || deadline > latest {
        return Err(Error::InvalidDeadline);
    }
    if storage::active_bounty(&env, repo_id, issue).is_some() {
        return Err(Error::IssueAlreadyFunded);
    }

    let id = storage::next_id(&env)?;
    storage::set_bounty(
        &env,
        &Bounty {
            id,
            maintainer: maintainer.clone(),
            repo_id,
            issue,
            token: token.clone(),
            amount,
            fee_bps: limits.fee_bps.unwrap_or(cfg.fee_bps),
            grace_secs: cfg.grace_secs,
            deadline,
            relayer_allowed,
            status: Status::Open,
            winner: None,
        },
    );
    storage::set_active(&env, repo_id, issue, id);
    let mut t = storage::get_totals(&env, &token);
    t.record_fund(amount)?;
    storage::set_totals(&env, &token, &t);

    token::Client::new(&env, &token).transfer(&maintainer, env.current_contract_address(), &amount);
    events::Funded {
        id,
        maintainer,
        repo_id,
        issue,
        token,
        amount,
        fee_bps: limits.fee_bps.unwrap_or(cfg.fee_bps),
        grace_secs: cfg.grace_secs,
        deadline,
        relayer_allowed,
    }
    .publish(&env);
    Ok(id)
}

pub(crate) fn release(
    env: Env,
    caller: Address,
    bounty_id: u64,
    winner: Address,
    pr_number: u64,
) -> Result<ReleaseSettlement, Error> {
    caller.require_auth();
    release_authorized(env, caller, bounty_id, winner, pr_number)
}

/// Release body for a caller that has already authorized this invocation.
/// `release_many` authorizes once and calls this per batch leg (#74).
pub(crate) fn release_authorized(
    env: Env,
    caller: Address,
    bounty_id: u64,
    winner: Address,
    pr_number: u64,
) -> Result<ReleaseSettlement, Error> {
    let cfg = storage::get_config(&env)?;
    let mut b = storage::get_bounty(&env, bounty_id).ok_or(Error::BountyNotFound)?;
    if b.status != Status::Open {
        return Err(Error::InvalidStatus);
    }
    if authorize_release(&env, &caller, &b, &cfg)? == ReleaseRole::Relayer {
        charge_relayer(&env, &b.token, b.amount)?;
    }
    check_winner(&env, &cfg, &b.maintainer, &winner)?;
    let fee = fees::fee(b.amount, b.fee_bps)?;
    let net = fees::net(b.amount, b.fee_bps)?;

    close_bounty(&env, &mut b, Status::Released, Some(winner.clone()));

    let tok = token::Client::new(&env, &b.token);
    let me = env.current_contract_address();
    // A winner with no trustline must not revert the release. The net stays in the contract as a
    // claim the winner can collect once the trustline exists.
    let paid = matches!(tok.try_transfer(&me, &winner, &net), Ok(Ok(())));
    if !paid {
        storage::set_claim(
            &env,
            bounty_id,
            &ClaimRecord {
                winner: winner.clone(),
                net,
                claimed: false,
            },
        );
        defer(&env, &b.token, net)?;
    }

    let mut t = storage::get_totals(&env, &b.token);
    t.record_payout(b.amount, net, fee, paid)?;
    storage::set_totals(&env, &b.token, &t);
    events::Released {
        id: bounty_id,
        winner,
        net,
        fee,
        caller,
        deferred: !paid,
        pr_number,
    }
    .publish(&env);
    Ok(ReleaseSettlement {
        net,
        fee,
        deferred: !paid,
    })
}

pub(crate) fn release_split(
    env: Env,
    caller: Address,
    bounty_id: u64,
    winners: Vec<WinnerShare>,
) -> Result<(), Error> {
    caller.require_auth();
    let cfg = storage::get_config(&env)?;
    let mut b = storage::get_bounty(&env, bounty_id).ok_or(Error::BountyNotFound)?;
    if b.status != Status::Open {
        return Err(Error::InvalidStatus);
    }
    if winners.is_empty() || winners.len() > MAX_WINNERS {
        return Err(Error::InvalidWinners);
    }
    if authorize_release(&env, &caller, &b, &cfg)? == ReleaseRole::Relayer {
        charge_relayer(&env, &b.token, b.amount)?;
    }

    let (fee, payouts) = calculate_split(&env, &b, &winners)?;
    let net = sub(b.amount, fee)?;

    close_bounty(&env, &mut b, Status::Released, None);
    let tok = token::Client::new(&env, &b.token);
    let me = env.current_contract_address();
    // A winner with no trustline must not revert the other winners. A failed share is kept under
    // that winner's own key and collected with `claim`.
    let mut deferred = Vec::new(&env);
    let mut deferred_total = 0i128;
    for payout in payouts.iter() {
        let paid = matches!(
            tok.try_transfer(&me, &payout.winner, &payout.amount),
            Ok(Ok(()))
        );
        if !paid {
            storage::set_split_claim(
                &env,
                bounty_id,
                &payout.winner,
                &ClaimRecord {
                    winner: payout.winner.clone(),
                    net: payout.amount,
                    claimed: false,
                },
            );
            defer(&env, &b.token, payout.amount)?;
            deferred.push_back(payout.winner.clone());
            deferred_total = add(deferred_total, payout.amount)?;
        }
    }
    let mut totals = storage::get_totals(&env, &b.token);
    totals.record_payout(b.amount, sub(net, deferred_total)?, fee, true)?;
    storage::set_totals(&env, &b.token, &totals);
    events::ReleasedSplit {
        id: bounty_id,
        payouts,
        fee,
        caller,
        deferred,
    }
    .publish(&env);
    Ok(())
}

pub(crate) fn refund(
    env: Env,
    maintainer: Address,
    bounty_id: u64,
) -> Result<RefundSettlement, Error> {
    maintainer.require_auth();
    storage::get_config(&env)?;
    let mut b = storage::get_bounty(&env, bounty_id).ok_or(Error::BountyNotFound)?;
    if maintainer != b.maintainer {
        return Err(Error::Unauthorized);
    }
    if b.status != Status::Open {
        return Err(Error::InvalidStatus);
    }
    // #163: use the grace snapshotted at funding time, not the live config value.
    let opens = b
        .deadline
        .checked_add(b.grace_secs)
        .ok_or(Error::Overflow)?;
    if env.ledger().timestamp() < opens {
        return Err(Error::DeadlineNotReached);
    }
    close_bounty(&env, &mut b, Status::Refunded, None);
    let mut t = storage::get_totals(&env, &b.token);
    t.record_refund(b.amount)?;
    storage::set_totals(&env, &b.token, &t);

    let me = env.current_contract_address();
    let tok = token::Client::new(&env, &b.token);
    if !matches!(tok.try_transfer(&me, &b.maintainer, &b.amount), Ok(Ok(()))) {
        defer_maintainer(&env, bounty_id, &b.maintainer, &b.token, b.amount)?;
    }
    events::Refunded {
        id: bounty_id,
        amount: b.amount,
    }
    .publish(&env);
    Ok(RefundSettlement { amount: b.amount })
}

pub(crate) fn refundable_at(env: Env, bounty_id: u64) -> Result<u64, Error> {
    let bounty = storage::get_bounty(&env, bounty_id).ok_or(Error::BountyNotFound)?;
    // #163: use the grace snapshotted at funding time.
    bounty
        .deadline
        .checked_add(bounty.grace_secs)
        .ok_or(Error::Overflow)
}

/// One-way revocation of relayer-initiated release on a single bounty (#73).
/// There is no corresponding `enable_relayer`: once off, it stays off for this bounty.
pub(crate) fn disable_relayer(env: Env, maintainer: Address, bounty_id: u64) -> Result<(), Error> {
    maintainer.require_auth();
    storage::get_config(&env)?;
    let mut b = storage::get_bounty(&env, bounty_id).ok_or(Error::BountyNotFound)?;
    if maintainer != b.maintainer {
        return Err(Error::Unauthorized);
    }
    if !b.relayer_allowed {
        return Err(Error::RelayerAlreadyDisabled);
    }
    b.relayer_allowed = false;
    storage::set_bounty(&env, &b);
    events::RelayerDisabled { id: bounty_id }.publish(&env);
    Ok(())
}

/// Cancels an `Open` bounty before its deadline on the joint signature of the maintainer and
/// the arbiter (#71). Full refund, no fee; the active `(repo_id, issue)` lock is cleared by
/// `close_bounty` exactly as it is on `refund`.
pub(crate) fn cancel_bounty(
    env: Env,
    maintainer: Address,
    arbiter: Address,
    bounty_id: u64,
) -> Result<RefundSettlement, Error> {
    maintainer.require_auth();
    arbiter.require_auth();
    let cfg = storage::get_config(&env)?;
    if arbiter != cfg.arbiter {
        return Err(Error::Unauthorized);
    }
    let mut b = storage::get_bounty(&env, bounty_id).ok_or(Error::BountyNotFound)?;
    if maintainer != b.maintainer {
        return Err(Error::Unauthorized);
    }
    if b.status != Status::Open {
        return Err(Error::InvalidStatus);
    }
    if env.ledger().timestamp() >= b.deadline {
        return Err(Error::CancelWindowClosed);
    }
    close_bounty(&env, &mut b, Status::Cancelled, None);
    let mut t = storage::get_totals(&env, &b.token);
    t.record_refund(b.amount)?;
    storage::set_totals(&env, &b.token, &t);

    let me = env.current_contract_address();
    let tok = token::Client::new(&env, &b.token);
    if !matches!(tok.try_transfer(&me, &b.maintainer, &b.amount), Ok(Ok(()))) {
        defer_maintainer(&env, bounty_id, &b.maintainer, &b.token, b.amount)?;
    }
    events::Cancelled {
        id: bounty_id,
        amount: b.amount,
    }
    .publish(&env);
    Ok(RefundSettlement { amount: b.amount })
}

pub(crate) fn open_dispute(env: Env, caller: Address, bounty_id: u64) -> Result<(), Error> {
    caller.require_auth();
    let cfg = storage::get_config(&env)?;
    let mut b = storage::get_bounty(&env, bounty_id).ok_or(Error::BountyNotFound)?;
    if caller != b.maintainer && caller != cfg.arbiter {
        return Err(Error::Unauthorized);
    }
    if b.status != Status::Open {
        return Err(Error::InvalidStatus);
    }
    // One dispute per bounty. An expired dispute returns to Open, so this stops it being reopened in a loop.
    if storage::get_dispute(&env, bounty_id).is_some() {
        return Err(Error::DisputeAlreadyUsed);
    }
    storage::set_dispute(
        &env,
        bounty_id,
        &DisputeRecord {
            opened_at: env.ledger().timestamp(),
            opened_by: Some(caller.clone()),
        },
    );
    b.status = Status::Disputed;
    storage::set_bounty_state(&env, &b);
    events::Disputed {
        id: bounty_id,
        caller,
    }
    .publish(&env);
    Ok(())
}

pub(crate) fn resolve(
    env: Env,
    arbiter: Address,
    bounty_id: u64,
    winner: Option<Address>,
    winner_bps: u32,
) -> Result<ResolveSettlement, Error> {
    settle(&env, arbiter, bounty_id, winner, winner_bps, None)
}

pub(crate) fn resolve_with_evidence(
    env: Env,
    arbiter: Address,
    bounty_id: u64,
    winner: Option<Address>,
    winner_bps: u32,
    evidence_hash: BytesN<32>,
) -> Result<ResolveSettlement, Error> {
    settle(
        &env,
        arbiter,
        bounty_id,
        winner,
        winner_bps,
        Some(evidence_hash),
    )
}

pub(crate) fn extend_deadline(
    env: Env,
    maintainer: Address,
    bounty_id: u64,
    new_deadline: u64,
) -> Result<(), Error> {
    maintainer.require_auth();
    let cfg = storage::get_config(&env)?;
    let mut b = storage::get_bounty(&env, bounty_id).ok_or(Error::BountyNotFound)?;
    if maintainer != b.maintainer {
        return Err(Error::Unauthorized);
    }
    if b.status != Status::Open {
        return Err(Error::InvalidStatus);
    }
    if new_deadline <= b.deadline {
        return Err(Error::InvalidDeadline);
    }
    let latest = env
        .ledger()
        .timestamp()
        .checked_add(cfg.max_duration_secs)
        .ok_or(Error::Overflow)?;
    if new_deadline > latest {
        return Err(Error::InvalidDeadline);
    }
    let old_deadline = b.deadline;
    b.deadline = new_deadline;
    storage::set_bounty(&env, &b);
    events::DeadlineExtended {
        id: bounty_id,
        old_deadline,
        new_deadline,
    }
    .publish(&env);
    Ok(())
}

pub(crate) fn top_up(
    env: Env,
    maintainer: Address,
    bounty_id: u64,
    extra: i128,
) -> Result<(), Error> {
    maintainer.require_auth();
    let cfg = storage::get_config(&env)?;
    if cfg.paused {
        return Err(Error::Paused);
    }
    let mut b = storage::get_bounty(&env, bounty_id).ok_or(Error::BountyNotFound)?;
    if maintainer != b.maintainer {
        return Err(Error::Unauthorized);
    }
    if b.status != Status::Open {
        return Err(Error::InvalidStatus);
    }
    // #270: top-ups close at the same point refund() opens: deadline plus the snapshotted grace.
    let closes = b
        .deadline
        .checked_add(b.grace_secs)
        .ok_or(Error::Overflow)?;
    if env.ledger().timestamp() >= closes {
        return Err(Error::RefundWindowOpen);
    }
    if extra <= 0 {
        return Err(Error::AmountTooSmall);
    }
    // A token removed from the allowlist can no longer be topped up. Release and refund still work.
    let limits = storage::get_token(&env, &b.token).ok_or(Error::TokenNotAllowed)?;
    let uses = storage::get_top_ups(&env, bounty_id);
    if uses >= MAX_TOP_UPS {
        return Err(Error::TopUpLimitReached);
    }
    let new_amount = add(b.amount, extra)?;
    // The per-token cap applies to the total, so a top-up cannot exceed it.
    if new_amount > limits.max_amount {
        return Err(Error::AmountTooLarge);
    }

    b.amount = new_amount;
    storage::set_bounty(&env, &b);
    storage::set_top_ups(&env, bounty_id, uses.checked_add(1).ok_or(Error::Overflow)?);
    let mut t = storage::get_totals(&env, &b.token);
    t.record_fund(extra)?;
    storage::set_totals(&env, &b.token, &t);

    token::Client::new(&env, &b.token).transfer(
        &maintainer,
        env.current_contract_address(),
        &extra,
    );
    events::ToppedUp {
        id: bounty_id,
        extra,
        new_amount,
    }
    .publish(&env);
    Ok(())
}

/// Returns the bounty to `Open` once the dispute timeout has passed, without a judgement.
///
/// Returns `InvalidStatus` if the bounty is not `Disputed`, or if its dispute record is missing.
/// `bump` extends the dispute record of disputed bounties, so a missing record means it expired
/// before a bump ran. In that case only the arbiter can settle the bounty through `resolve`.
pub(crate) fn expire_dispute(env: Env, caller: Address, bounty_id: u64) -> Result<(), Error> {
    caller.require_auth();
    let cfg = storage::get_config(&env)?;
    let mut b = storage::get_bounty(&env, bounty_id).ok_or(Error::BountyNotFound)?;
    if b.status != Status::Disputed {
        return Err(Error::InvalidStatus);
    }
    let record = storage::get_dispute(&env, bounty_id).ok_or(Error::InvalidStatus)?;
    let now = env.ledger().timestamp();
    let ready = record
        .opened_at
        .checked_add(storage::dispute_timeout(&env))
        .ok_or(Error::Overflow)?;
    if now < ready {
        return Err(Error::DisputeNotExpired);
    }
    // The deadline kept running while the bounty was disputed, so push it out by the time
    // spent disputed. The result is capped at `max_duration_secs` from now and never shortened.
    let disputed_for = now.saturating_sub(record.opened_at);
    let latest = now
        .checked_add(cfg.max_duration_secs)
        .ok_or(Error::Overflow)?;
    let extended = b
        .deadline
        .checked_add(disputed_for)
        .ok_or(Error::Overflow)?
        .min(latest);
    b.deadline = extended.max(b.deadline);
    b.status = Status::Open;
    storage::set_bounty(&env, &b);
    events::DisputeExpired {
        id: bounty_id,
        new_deadline: b.deadline,
    }
    .publish(&env);
    Ok(())
}

pub(crate) fn claim(env: Env, winner: Address, bounty_id: u64) -> Result<(), Error> {
    winner.require_auth();
    storage::get_config(&env)?;
    // A single-winner release stores its record under the bounty; a split stores one per winner.
    let (mut record, split) = match storage::get_claim(&env, bounty_id) {
        Some(r) => (r, false),
        None => (
            storage::get_split_claim(&env, bounty_id, &winner).ok_or(Error::NothingToClaim)?,
            true,
        ),
    };
    if record.claimed {
        return Err(Error::AlreadyClaimed);
    }
    if record.winner != winner {
        return Err(Error::Unauthorized);
    }
    let b = storage::get_bounty(&env, bounty_id).ok_or(Error::BountyNotFound)?;
    record.claimed = true;
    if split {
        storage::set_split_claim(&env, bounty_id, &winner, &record);
    } else {
        storage::set_claim(&env, bounty_id, &record);
    }
    undefer(&env, &b.token, record.net)?;
    let mut t = storage::get_totals(&env, &b.token);
    t.record_claim(record.net)?;
    storage::set_totals(&env, &b.token, &t);

    token::Client::new(&env, &b.token).transfer(
        &env.current_contract_address(),
        &winner,
        &record.net,
    );
    events::Claimed {
        id: bounty_id,
        winner,
        net: record.net,
    }
    .publish(&env);
    Ok(())
}

/// Pays a deferred maintainer credit (refund or settle maintainer leg whose transfer failed).
pub(crate) fn claim_maintainer(env: Env, maintainer: Address, bounty_id: u64) -> Result<(), Error> {
    maintainer.require_auth();
    storage::get_config(&env)?;
    let mut record =
        storage::get_split_claim(&env, bounty_id, &maintainer).ok_or(Error::NothingToClaim)?;
    if record.claimed {
        return Err(Error::AlreadyClaimed);
    }
    if record.winner != maintainer {
        return Err(Error::Unauthorized);
    }
    let b = storage::get_bounty(&env, bounty_id).ok_or(Error::BountyNotFound)?;
    record.claimed = true;
    storage::set_split_claim(&env, bounty_id, &maintainer, &record);
    undefer(&env, &b.token, record.net)?;
    let mut t = storage::get_totals(&env, &b.token);
    t.record_claim(record.net)?;
    storage::set_totals(&env, &b.token, &t);

    token::Client::new(&env, &b.token).transfer(
        &env.current_contract_address(),
        &maintainer,
        &record.net,
    );
    events::Claimed {
        id: bounty_id,
        winner: maintainer,
        net: record.net,
    }
    .publish(&env);
    Ok(())
}

pub(crate) fn get_bounty(env: Env, id: u64) -> Result<Bounty, Error> {
    storage::get_bounty(&env, id).ok_or(Error::BountyNotFound)
}

pub(crate) fn get_bounty_status(env: Env, id: u64) -> Result<(Status, Option<Address>), Error> {
    let state = storage::peek_bounty_state(&env, id).ok_or(Error::BountyNotFound)?;
    Ok((state.status, state.winner))
}

/// Returns the deferred claim for a bounty without extending any storage TTL.
pub(crate) fn get_claim(env: Env, bounty_id: u64) -> Option<ClaimRecord> {
    storage::peek_claim(&env, bounty_id)
}

/// Returns the sum of unclaimed winner credits for a token without extending any storage TTL.
pub(crate) fn claimable_total(env: Env, token: Address) -> i128 {
    storage::peek_claimable_total(&env, &token)
}

/// Returns the active bounty for an issue without extending any storage TTL.
pub(crate) fn get_bounty_by_issue(env: Env, repo_id: u64, issue: u64) -> Option<Bounty> {
    storage::get_bounty_by_issue(&env, repo_id, issue)
}

pub(crate) fn active_bounty(env: Env, repo_id: u64, issue: u64) -> Option<u64> {
    storage::active_bounty(&env, repo_id, issue)
}

pub(crate) fn get_config(env: Env) -> Result<Config, Error> {
    storage::get_config(&env)
}

pub(crate) fn get_totals(env: Env, token: Address) -> Totals {
    storage::get_totals(&env, &token)
}

pub(crate) fn token_balance(env: Env, token: Address) -> Result<(i128, i128), Error> {
    let actual = token::Client::new(&env, &token).balance(&env.current_contract_address());
    let totals = storage::get_totals(&env, &token);
    let expected = add(
        add(totals.held, storage::peek_claimable_total(&env, &token))?,
        totals.accrued_fees,
    )?;
    Ok((actual, expected))
}

pub(crate) fn get_token(env: Env, token: Address) -> Option<TokenLimits> {
    storage::get_token(&env, &token)
}

pub(crate) fn get_dispute_timeout(env: Env) -> u64 {
    storage::dispute_timeout(&env)
}

pub(crate) fn get_dispute(env: Env, bounty_id: u64) -> Result<Option<(DisputeRecord, u64)>, Error> {
    let Some(record) = storage::peek_dispute(&env, bounty_id) else {
        return Ok(None);
    };
    let expires_at = record
        .opened_at
        .checked_add(storage::dispute_timeout(&env))
        .ok_or(Error::Overflow)?;
    Ok(Some((record, expires_at)))
}

pub(crate) fn top_ups_used(env: Env, bounty_id: u64) -> u32 {
    storage::peek_top_ups(&env, bounty_id)
}

pub(crate) fn get_relayer_limit(env: Env, token: Address) -> Option<RelayerLimit> {
    storage::peek_relayer_limit(&env, &token)
}

pub(crate) fn relayer_remaining(env: Env, token: Address) -> Option<RelayerQuota> {
    let limit = storage::peek_relayer_limit(&env, &token)?;
    let now = env.ledger().timestamp();
    let usage = storage::peek_relayer_usage(&env, &token);
    let window_ends_at = usage.window_start.saturating_add(limit.window_secs);
    let (used, resets_at) = if now >= window_ends_at {
        (0, now.saturating_add(limit.window_secs))
    } else {
        (usage.released, window_ends_at)
    };
    Some(RelayerQuota {
        used,
        remaining: limit.cap.saturating_sub(used).max(0),
        resets_at,
    })
}

pub(crate) fn bounty_count(env: Env) -> u64 {
    storage::bounty_count(&env)
}

pub(crate) fn get_bounties(env: Env, start: u64, limit: u32) -> Vec<Bounty> {
    storage::get_bounties(&env, start, limit)
}

fn calculate_split(
    env: &Env,
    bounty: &Bounty,
    winners: &Vec<WinnerShare>,
) -> Result<(i128, Vec<SplitPayout>), Error> {
    if winners.is_empty() || winners.len() > MAX_WINNERS {
        return Err(Error::InvalidWinners);
    }
    let cfg = storage::get_config(env)?;
    let mut total_bps = 0u32;
    for index in 0..winners.len() {
        let entry = winners.get(index).ok_or(Error::InvalidSplit)?;
        check_winner(env, &cfg, &bounty.maintainer, &entry.winner)?;
        total_bps = total_bps
            .checked_add(entry.share_bps)
            .ok_or(Error::Overflow)?;
        for previous in 0..index {
            if winners.get(previous).ok_or(Error::InvalidSplit)?.winner == entry.winner {
                return Err(Error::InvalidWinners);
            }
        }
    }
    if total_bps != 10_000 {
        return Err(Error::InvalidSplit);
    }
    fees::split_payouts(env, bounty.amount, bounty.fee_bps, winners)
}

pub(crate) fn quote_release(env: Env, bounty_id: u64) -> Result<(i128, i128), Error> {
    let b = storage::get_bounty(&env, bounty_id).ok_or(Error::BountyNotFound)?;
    let fee = fees::fee(b.amount, b.fee_bps)?;
    let net = fees::net(b.amount, b.fee_bps)?;
    Ok((net, fee))
}

pub(crate) fn quote_resolve(
    env: Env,
    bounty_id: u64,
    winner_bps: u32,
) -> Result<(i128, i128, i128), Error> {
    let b = storage::get_bounty(&env, bounty_id).ok_or(Error::BountyNotFound)?;
    if winner_bps > 10_000 {
        return Err(Error::InvalidSplit);
    }
    let portion = fees::portion(b.amount, winner_bps)?;
    let mut fee = 0;
    let mut winner_net = 0;
    if winner_bps > 0 {
        fee = fees::fee(portion, b.fee_bps)?;
        winner_net = sub(portion, fee)?;
    }
    let maintainer_amount = sub(b.amount, portion)?;
    Ok((winner_net, fee, maintainer_amount))
}

pub(crate) fn quote_release_split(
    env: Env,
    bounty_id: u64,
    winners: Vec<WinnerShare>,
) -> Result<(i128, Vec<SplitPayout>), Error> {
    let b = storage::get_bounty(&env, bounty_id).ok_or(Error::BountyNotFound)?;
    if b.status != Status::Open {
        return Err(Error::InvalidStatus);
    }
    calculate_split(&env, &b, &winners)
}

pub(crate) fn quote_fee(_env: Env, amount: i128, fee_bps: u32) -> Result<(i128, i128), Error> {
    if amount < 0 {
        return Err(Error::AmountTooSmall);
    }
    if fee_bps > fees::MAX_FEE_BPS {
        return Err(Error::InvalidFee);
    }
    let fee = fees::fee(amount, fee_bps)?;
    let net = fees::net(amount, fee_bps)?;
    Ok((net, fee))
}

pub(crate) fn bump(env: Env, bounty_ids: Vec<u64>) -> Result<(), Error> {
    storage::get_config(&env)?;
    if bounty_ids.len() > MAX_BUMP_LIMIT {
        return Err(Error::BatchTooLarge);
    }
    for id in bounty_ids.iter() {
        if let Some(b) = storage::peek_bounty(&env, id) {
            if !b.status.is_terminal() {
                storage::bump_bounty_max(&env, id);
                let active_key = DataKey::ActiveByIssue(b.repo_id, b.issue);
                if env.storage().persistent().has(&active_key) {
                    storage::bump_persistent_max(&env, &active_key);
                }
                let totals_key = DataKey::Totals(b.token.clone());
                if env.storage().persistent().has(&totals_key) {
                    storage::bump_persistent_max(&env, &totals_key);
                }
                // Top-up count: without it a long-idle bounty resets to zero top-ups (#255).
                let top_ups_key = DataKey::TopUps(id);
                if env.storage().persistent().has(&top_ups_key) {
                    storage::bump_persistent_max(&env, &top_ups_key);
                }
                // A disputed bounty needs its dispute record alive so expire_dispute can run (#254).
                let dispute_key = DataKey::Dispute(id);
                if b.status == Status::Disputed && env.storage().persistent().has(&dispute_key) {
                    storage::bump_persistent_max(&env, &dispute_key);
                }
            }
            // A terminal bounty can still hold an unclaimed deferred payout. Keep that credit
            // and the token's ClaimableTotal alive, or the tokens stay in the contract untracked.
            if storage::get_claim(&env, id).is_some_and(|claim| !claim.claimed) {
                storage::bump_persistent_max(&env, &DataKey::Claim(id));
                let claimable_key = DataKey::ClaimableTotal(b.token.clone());
                if env.storage().persistent().has(&claimable_key) {
                    storage::bump_persistent_max(&env, &claimable_key);
                }
            }
        }
    }
    storage::bump_instance(&env);
    Ok(())
}
