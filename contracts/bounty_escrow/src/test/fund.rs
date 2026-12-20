use soroban_sdk::{testutils::Address as _, token::StellarAssetClient, Address};

use super::setup::*;
use crate::{Error, Status};

#[test]
fn happy_path_stores_bounty_and_moves_tokens() {
    let c = Ctx::new();
    let before = c.bal(&c.token, &c.maintainer);
    let id = c.fund(7);
    assert_eq!(id, 1);
    let b = c.client.get_bounty(&id);
    assert_eq!(b.status, Status::Open);
    assert_eq!(b.amount, 100 * UNIT);
    assert_eq!(b.fee_bps, FEE_BPS);
    assert_eq!(b.issue, 7);
    assert_eq!(c.client.active_bounty(&REPO, &7), Some(id));
    assert_eq!(c.bal(&c.token, &c.maintainer), before - 100 * UNIT);
    assert_eq!(c.contract_bal(&c.token), 100 * UNIT);
    c.assert_invariant(&c.token);
}

#[test]
fn get_bounty_by_issue_returns_active_only() {
    let c = Ctx::new();
    assert_eq!(c.client.get_bounty_by_issue(&REPO, &7), None);
    let id = c.fund(7);
    assert_eq!(c.client.get_bounty_by_issue(&REPO, &7).unwrap().id, id);
    c.client.release(&c.maintainer, &id, &c.winner, &0u64);
    assert_eq!(c.client.get_bounty_by_issue(&REPO, &7), None);
}

#[test]
fn rejects_when_paused() {
    let c = Ctx::new();
    c.client.pause(&c.admin);
    let r = c.client.try_fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 1,
        token: c.token.clone(),
        amount: UNIT,
        deadline: c.now() + 2 * DAY,
        relayer_allowed: true,
    });
    assert_eq!(r.unwrap_err().unwrap(), Error::Paused);
}

#[test]
fn rejects_non_allowlisted_token() {
    let c = Ctx::new();
    let other = Address::generate(&c.env);
    let r = c.client.try_fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 1,
        token: other.clone(),
        amount: UNIT,
        deadline: c.now() + 2 * DAY,
        relayer_allowed: true,
    });
    assert_eq!(r.unwrap_err().unwrap(), Error::TokenNotAllowed);
}

#[test]
fn rejects_below_min_and_above_max() {
    let c = Ctx::new();
    let d = c.now() + 2 * DAY;
    let lo = c.client.try_fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 1,
        token: c.token.clone(),
        amount: UNIT - 1,
        deadline: d,
        relayer_allowed: true,
    });
    assert_eq!(lo.unwrap_err().unwrap(), Error::AmountTooSmall);
    let hi = c.client.try_fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 1,
        token: c.token.clone(),
        amount: 500 * UNIT + 1,
        deadline: d,
        relayer_allowed: true,
    });
    assert_eq!(hi.unwrap_err().unwrap(), Error::AmountTooLarge);
    // boundaries are inclusive
    c.client.fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 1,
        token: c.token.clone(),
        amount: UNIT,
        deadline: d,
        relayer_allowed: true,
    });
    c.client.fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 2,
        token: c.token.clone(),
        amount: 500 * UNIT,
        deadline: d,
        relayer_allowed: true,
    });
}

#[test]
fn fund_bounty_accepts_exactly_min_and_max_amounts() {
    let c = Ctx::new();
    let deadline = c.now() + 2 * DAY;

    // Exactly min_amount succeeds and keeps the token invariant.
    let min_id = c.client.fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 1,
        token: c.token.clone(),
        amount: UNIT,
        deadline,
        relayer_allowed: true,
    });
    let min_bounty = c.client.get_bounty(&min_id);
    assert_eq!(min_bounty.amount, UNIT);
    assert_eq!(min_bounty.status, Status::Open);
    assert_eq!(c.bal(&c.token, &c.maintainer), 10_000 * UNIT - UNIT);
    assert_eq!(c.contract_bal(&c.token), UNIT);
    assert_eq!(c.client.get_totals(&c.token).funded, UNIT);
    c.assert_invariant(&c.token);

    // Exactly max_amount succeeds and keeps the token invariant.
    let max_id = c.client.fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 2,
        token: c.token.clone(),
        amount: 500 * UNIT,
        deadline,
        relayer_allowed: true,
    });
    let max_bounty = c.client.get_bounty(&max_id);
    assert_eq!(max_bounty.amount, 500 * UNIT);
    assert_eq!(max_bounty.status, Status::Open);
    assert_eq!(c.bal(&c.token, &c.maintainer), 10_000 * UNIT - 501 * UNIT);
    assert_eq!(c.contract_bal(&c.token), 501 * UNIT);
    assert_eq!(c.client.get_totals(&c.token).funded, 501 * UNIT);
    c.assert_invariant(&c.token);
}

#[test]
fn rejects_deadline_too_soon_and_too_far() {
    let c = Ctx::new();
    let soon = c.client.try_fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 1,
        token: c.token.clone(),
        amount: UNIT,
        deadline: c.now() + DAY - 1,
        relayer_allowed: true,
    });
    assert_eq!(soon.unwrap_err().unwrap(), Error::InvalidDeadline);
    let far = c.client.try_fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 1,
        token: c.token.clone(),
        amount: UNIT,
        deadline: c.now() + 90 * DAY + 1,
        relayer_allowed: true,
    });
    assert_eq!(far.unwrap_err().unwrap(), Error::InvalidDeadline);
    c.client.fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 1,
        token: c.token.clone(),
        amount: UNIT,
        deadline: c.now() + DAY,
        relayer_allowed: true,
    });
    c.client.fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 2,
        token: c.token.clone(),
        amount: UNIT,
        deadline: c.now() + 90 * DAY,
        relayer_allowed: true,
    });
}

#[test]
fn rejects_second_bounty_on_same_issue() {
    let c = Ctx::new();
    c.fund(5);
    let r = c.client.try_fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 5,
        token: c.token.clone(),
        amount: UNIT,
        deadline: c.now() + 2 * DAY,
        relayer_allowed: true,
    });
    assert_eq!(r.unwrap_err().unwrap(), Error::IssueAlreadyFunded);
    // a different issue or repo is fine
    c.fund(6);
    c.client.fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO + 1,
        issue: 5,
        token: c.token.clone(),
        amount: UNIT,
        deadline: c.now() + 2 * DAY,
        relayer_allowed: true,
    });
}

#[test]
fn allows_new_bounty_after_previous_is_terminal() {
    let c = Ctx::new();
    let id = c.fund(5);
    c.client.release(&c.maintainer, &id, &c.winner, &0u64);
    assert_eq!(c.client.active_bounty(&REPO, &5), None);
    let id2 = c.fund(5);
    assert_eq!(id2, id + 1);
}

#[test]
fn requires_maintainer_auth() {
    let c = Ctx::new();
    c.env.set_auths(&[]);
    let r = c.client.try_fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 1,
        token: c.token.clone(),
        amount: UNIT,
        deadline: c.now() + 2 * DAY,
        relayer_allowed: true,
    });
    assert!(r.is_err());
    assert!(c.env.auths().is_empty());
}

#[test]
fn unknown_bounty_not_found() {
    let c = Ctx::new();
    assert_eq!(
        c.client.try_get_bounty(&99).unwrap_err().unwrap(),
        Error::BountyNotFound
    );
}

#[test]
fn bounty_count_tracks_created_bounties() {
    let c = Ctx::new();
    assert_eq!(c.client.bounty_count(), 0);
    c.fund(1);
    assert_eq!(c.client.bounty_count(), 1);
    c.fund(2);
    assert_eq!(c.client.bounty_count(), 2);
    c.fund(3);
    assert_eq!(c.client.bounty_count(), 3);
}

#[test]
fn totals_overflow_on_second_fund_moves_no_tokens() {
    let c = Ctx::new();
    c.client
        .set_token(&c.admin, &c.token, &UNIT, &i128::MAX, &None);
    // Ctx::new already minted 10_000 * UNIT to maintainer; top up to i128::MAX.
    let existing = c.bal(&c.token, &c.maintainer);
    StellarAssetClient::new(&c.env, &c.token).mint(&c.maintainer, &(i128::MAX - existing));

    let first = i128::MAX - 10 * UNIT;
    let first_id = c.fund_with(1, first, true);

    let maintainer_before = c.bal(&c.token, &c.maintainer);
    let contract_before = c.contract_bal(&c.token);
    let totals_before = c.client.get_totals(&c.token);

    let second = 11 * UNIT;
    let r = c.client.try_fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 2,
        token: c.token.clone(),
        amount: second,
        deadline: c.now() + 2 * DAY,
        relayer_allowed: true,
    });
    assert_eq!(r.unwrap_err().unwrap(), Error::Overflow);
    assert_eq!(c.bal(&c.token, &c.maintainer), maintainer_before);
    assert_eq!(c.contract_bal(&c.token), contract_before);
    assert_eq!(c.client.get_totals(&c.token), totals_before);
    assert_eq!(c.client.bounty_count(), 1);
    assert_eq!(c.client.active_bounty(&REPO, &1), Some(first_id));
    assert_eq!(c.client.active_bounty(&REPO, &2), None);
    c.assert_invariant(&c.token);

    // The failed funding rolled back the id counter, so the next id is still 2.
    let next_id = c.fund_with(2, UNIT, true);
    assert_eq!(next_id, first_id + 1);
    assert_eq!(c.client.bounty_count(), 2);
    assert_eq!(c.client.active_bounty(&REPO, &2), Some(next_id));
    c.assert_invariant(&c.token);
}

#[test]
fn failed_funding_leaves_bounty_count_and_active_lock_unchanged() {
    let c = Ctx::new();
    let first = c.fund(1);
    assert_eq!(c.client.bounty_count(), 1);
    assert_eq!(c.client.active_bounty(&REPO, &1), Some(first));

    let deadline = c.now() + 2 * DAY;

    // Paused: rejected before creating an id or installing the issue lock.
    c.client.pause(&c.admin);
    let paused = c.client.try_fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 2,
        token: c.token.clone(),
        amount: UNIT,
        deadline,
        relayer_allowed: true,
    });
    assert_eq!(paused.unwrap_err().unwrap(), Error::Paused);
    assert_eq!(c.client.bounty_count(), 1);
    assert_eq!(c.client.active_bounty(&REPO, &2), None);
    assert_eq!(c.client.active_bounty(&REPO, &1), Some(first));
    c.client.unpause(&c.admin);

    // Below minimum: rejected without consuming an id or locking the issue.
    let too_small = c.client.try_fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 2,
        token: c.token.clone(),
        amount: UNIT - 1,
        deadline,
        relayer_allowed: true,
    });
    assert_eq!(too_small.unwrap_err().unwrap(), Error::AmountTooSmall);
    assert_eq!(c.client.bounty_count(), 1);
    assert_eq!(c.client.active_bounty(&REPO, &2), None);
    assert_eq!(c.client.active_bounty(&REPO, &1), Some(first));

    // Locked issue: the existing bounty and its lock stay untouched.
    let locked = c.client.try_fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 1,
        token: c.token.clone(),
        amount: 100 * UNIT,
        deadline,
        relayer_allowed: true,
    });
    assert_eq!(locked.unwrap_err().unwrap(), Error::IssueAlreadyFunded);
    assert_eq!(c.client.bounty_count(), 1);
    assert_eq!(c.client.active_bounty(&REPO, &2), None);
    assert_eq!(c.client.active_bounty(&REPO, &1), Some(first));

    // The next successful funding gets the next id.
    let next = c.fund(2);
    assert_eq!(next, first + 1);
    assert_eq!(c.client.bounty_count(), 2);
    assert_eq!(c.client.active_bounty(&REPO, &2), Some(next));
    assert_eq!(c.client.active_bounty(&REPO, &1), Some(first));
    c.assert_invariant(&c.token);
}

#[test]
fn top_up_limit_reached_on_eleventh_top_up() {
    let c = Ctx::new();
    assert_eq!(c.client.top_ups_used(&999), 0);
    let id = c.fund(1);
    assert_eq!(c.client.top_ups_used(&id), 0);
    c.client.top_up(&c.maintainer, &id, &UNIT);
    assert_eq!(c.client.top_ups_used(&id), 1);
    for _ in 1..10 {
        c.client.top_up(&c.maintainer, &id, &UNIT);
    }
    assert_eq!(c.client.top_ups_used(&id), 10);
    let r = c.client.try_top_up(&c.maintainer, &id, &UNIT);
    assert_eq!(r.unwrap_err().unwrap(), Error::TopUpLimitReached);
}

#[test]
fn top_up_rejected_after_refund_window_opens() {
    let c = Ctx::new();
    let id = c.fund(1);
    let b = c.client.get_bounty(&id);
    c.set_time(b.deadline + b.grace_secs);
    let r = c.client.try_top_up(&c.maintainer, &id, &UNIT);
    assert_eq!(r.unwrap_err().unwrap(), Error::RefundWindowOpen);
}

// ── top_up flows into every settlement path (#296) ──────────────────────────

#[test]
fn top_up_then_release_takes_fee_on_total() {
    let c = Ctx::new();
    let id = c.fund(1);
    c.client.top_up(&c.maintainer, &id, &(100 * UNIT));
    assert_eq!(c.client.get_bounty(&id).amount, 200 * UNIT);
    c.client.release(&c.maintainer, &id, &c.winner, &0u64);
    // 3% of 200 = 6
    assert_eq!(c.bal(&c.token, &c.winner), 194 * UNIT);
    assert_eq!(c.client.get_totals(&c.token).accrued_fees, 6 * UNIT);
    assert_eq!(c.contract_bal(&c.token), 6 * UNIT);
    c.assert_invariant(&c.token);
}

#[test]
fn top_up_then_refund_returns_total() {
    let c = Ctx::new();
    let before = c.bal(&c.token, &c.maintainer);
    let id = c.fund(1);
    c.client.top_up(&c.maintainer, &id, &(100 * UNIT));
    c.set_time(c.client.refundable_at(&id));
    assert_eq!(c.client.refund(&c.maintainer, &id).amount, 200 * UNIT);
    assert_eq!(c.bal(&c.token, &c.maintainer), before);
    assert_eq!(c.contract_bal(&c.token), 0);
    c.assert_invariant(&c.token);
}

#[test]
fn top_up_then_resolve_half_splits_total() {
    let c = Ctx::new();
    let id = c.fund(1);
    c.client.top_up(&c.maintainer, &id, &(100 * UNIT));
    c.client.open_dispute(&c.arbiter, &id);
    let m0 = c.bal(&c.token, &c.maintainer);
    let s = c
        .client
        .resolve(&c.arbiter, &id, &Some(c.winner.clone()), &5_000);
    // portion 100 of 200, fee 3, winner 97, maintainer 100
    assert_eq!(s.winner_net, 97 * UNIT);
    assert_eq!(s.fee, 3 * UNIT);
    assert_eq!(s.maintainer_amount, 100 * UNIT);
    assert_eq!(c.bal(&c.token, &c.winner), 97 * UNIT);
    assert_eq!(c.bal(&c.token, &c.maintainer), m0 + 100 * UNIT);
    c.assert_invariant(&c.token);
}

// ── top_up against current token settings (#297) ─────────────────────────────

/// Releases the 100-unit bounty `id` and checks the payout: 3% fee, 97 net.
fn assert_releases_original_amount(c: &Ctx, id: u64) {
    assert_eq!(c.client.get_bounty(&id).amount, 100 * UNIT);
    c.client.release(&c.maintainer, &id, &c.winner, &0u64);
    assert_eq!(c.client.get_bounty(&id).status, Status::Released);
    assert_eq!(c.bal(&c.token, &c.winner), 97 * UNIT);
    c.assert_invariant(&c.token);
}

#[test]
fn top_up_above_lowered_token_max_rejected_and_release_works() {
    let c = Ctx::new();
    let id = c.fund(1);
    // The new maximum is below what the bounty already holds.
    c.client
        .set_token(&c.admin, &c.token, &UNIT, &(50 * UNIT), &None);
    let r = c.client.try_top_up(&c.maintainer, &id, &1);
    assert_eq!(r.unwrap_err().unwrap(), Error::AmountTooLarge);
    assert_releases_original_amount(&c, id);
}

#[test]
fn top_up_with_removed_token_rejected_and_release_works() {
    let c = Ctx::new();
    let id = c.fund(1);
    c.client.remove_token(&c.admin, &c.token);
    let r = c.client.try_top_up(&c.maintainer, &id, &UNIT);
    assert_eq!(r.unwrap_err().unwrap(), Error::TokenNotAllowed);
    assert_releases_original_amount(&c, id);
}

// ── extend_deadline upper bound (#294) ───────────────────────────────────────

#[test]
fn extend_deadline_upper_bound_is_inclusive() {
    let c = Ctx::new();
    let id = c.fund(1);
    // Move off the funding time so the bound is measured from the current time.
    c.set_time(c.now() + DAY);
    let original = c.client.get_bounty(&id).deadline;
    let latest = c.now() + 90 * DAY;

    let r = c
        .client
        .try_extend_deadline(&c.maintainer, &id, &(latest + 1));
    assert_eq!(r.unwrap_err().unwrap(), Error::InvalidDeadline);
    assert_eq!(c.client.get_bounty(&id).deadline, original);

    c.client.extend_deadline(&c.maintainer, &id, &latest);
    assert_eq!(c.client.get_bounty(&id).deadline, latest);
}

#[test]
fn extend_deadline_to_current_deadline_rejected() {
    let c = Ctx::new();
    let id = c.fund(1);
    let deadline = c.client.get_bounty(&id).deadline;

    let r = c.client.try_extend_deadline(&c.maintainer, &id, &deadline);
    assert_eq!(r.unwrap_err().unwrap(), Error::InvalidDeadline);

    // One second later is accepted, so equality is the exact lower edge.
    c.client
        .extend_deadline(&c.maintainer, &id, &(deadline + 1));
    assert_eq!(c.client.get_bounty(&id).deadline, deadline + 1);
}

// ── Deadline window property test (#106) ─────────────────────────────────────

mod deadline_window {
    use proptest::prelude::*;
    use std::vec;
    use std::vec::Vec;

    use super::super::setup::*;
    use crate::Error;

    /// The specification, written independently of the contract code. An
    /// overflow of either bound is reported before the deadline itself is checked.
    fn expected(now: u64, min: u64, max: u64, deadline: u64) -> Result<(), Error> {
        match (now.checked_add(min), now.checked_add(max)) {
            (Some(earliest), Some(latest)) => {
                if deadline < earliest || deadline > latest {
                    Err(Error::InvalidDeadline)
                } else {
                    Ok(())
                }
            }
            _ => Err(Error::Overflow),
        }
    }

    /// Deadlines at and around the window edges, including values that wrap.
    fn interesting_deadlines(now: u64, min: u64, max: u64) -> Vec<u64> {
        let mut out = vec![0, 1, u64::MAX - 1, u64::MAX];
        if let Some(v) = now.checked_add(min) {
            out.push(v);
            if let Some(w) = v.checked_sub(1) {
                out.push(w);
            }
        }
        if let Some(v) = now.checked_add(max) {
            out.push(v);
            if let Some(w) = v.checked_add(1) {
                out.push(w);
            }
        }
        out
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn fund_bounty_accepts_exactly_the_specified_window(
            now in any::<u64>(),
            min in any::<u64>(),
            max in any::<u64>(),
            pick in any::<prop::sample::Index>(),
            random_deadline in any::<u64>(),
        ) {
            prop_assume!(min <= max);
            let deadline = {
                let candidates = interesting_deadlines(now, min, max);
                if pick.index(2) == 0 {
                    candidates[pick.index(candidates.len())]
                } else {
                    random_deadline
                }
            };

            let c = Ctx::new();
            c.set_time(now);
            c.client.set_durations(&c.admin, &min, &max);

            let got = c.client.try_fund_bounty(&crate::FundBountyParams {
                maintainer: c.maintainer.clone(),
                repo_id: REPO,
                issue: 1,
                token: c.token.clone(),
                amount: UNIT,
                deadline,
                relayer_allowed: false,
            });

            match expected(now, min, max, deadline) {
                Ok(()) => prop_assert!(matches!(got, Ok(Ok(_)))),
                Err(err) => prop_assert_eq!(got.unwrap_err().unwrap(), err),
            }
        }
    }

    #[test]
    fn overflow_near_u64_max_is_reported_not_wrapped() {
        let c = Ctx::new();
        c.set_time(u64::MAX - DAY);
        c.client.set_durations(&c.admin, &DAY, &(2 * DAY));

        let got = c.client.try_fund_bounty(&crate::FundBountyParams {
            maintainer: c.maintainer.clone(),
            repo_id: REPO,
            issue: 1,
            token: c.token.clone(),
            amount: UNIT,
            deadline: u64::MAX,
            relayer_allowed: false,
        });
        assert_eq!(got.unwrap_err().unwrap(), Error::Overflow);
    }
}

#[test]
fn deadline_window_is_inclusive_at_both_ends() {
    let c = Ctx::new();
    let now = c.now();
    let min = DAY;
    let max = 90 * DAY;

    let too_soon = c.client.try_fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 1,
        token: c.token.clone(),
        amount: UNIT,
        deadline: now + min - 1,
        relayer_allowed: true,
    });
    assert_eq!(too_soon.unwrap_err().unwrap(), Error::InvalidDeadline);

    let at_min = c.client.fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 1,
        token: c.token.clone(),
        amount: UNIT,
        deadline: now + min,
        relayer_allowed: true,
    });
    assert_eq!(at_min, 1);

    let too_far = c.client.try_fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 2,
        token: c.token.clone(),
        amount: UNIT,
        deadline: now + max + 1,
        relayer_allowed: true,
    });
    assert_eq!(too_far.unwrap_err().unwrap(), Error::InvalidDeadline);

    let at_max = c.client.fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 2,
        token: c.token.clone(),
        amount: UNIT,
        deadline: now + max,
        relayer_allowed: true,
    });
    assert_eq!(at_max, 2);
}

#[test]
fn same_issue_in_two_repos_can_be_funded_concurrently() {
    let c = Ctx::new();
    let id_a = c.client.fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: 42,
        issue: 5,
        token: c.token.clone(),
        amount: 100 * UNIT,
        deadline: c.now() + 7 * DAY,
        relayer_allowed: true,
    });
    let id_b = c.client.fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: 43,
        issue: 5,
        token: c.token.clone(),
        amount: 100 * UNIT,
        deadline: c.now() + 7 * DAY,
        relayer_allowed: true,
    });
    assert_ne!(id_a, id_b);
    assert_eq!(c.client.active_bounty(&42, &5), Some(id_a));
    assert_eq!(c.client.active_bounty(&43, &5), Some(id_b));

    c.client.release(&c.maintainer, &id_a, &c.winner, &0u64);
    assert_eq!(c.client.active_bounty(&42, &5), None);
    assert_eq!(c.client.active_bounty(&43, &5), Some(id_b));
    assert_eq!(c.client.get_bounty(&id_b).status, Status::Open);
    c.assert_invariant(&c.token);
}

#[test]
fn stores_every_bounty_field_and_ids_are_sequential_across_tokens() {
    let c = Ctx::new();
    let deadline = c.now() + 7 * DAY;
    let first = c.client.fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: 7,
        issue: 11,
        token: c.token.clone(),
        amount: 100 * UNIT,
        deadline,
        relayer_allowed: true,
    });
    let b = c.client.get_bounty(&first);
    assert_eq!(b.id, first);
    assert_eq!(b.maintainer, c.maintainer);
    assert_eq!(b.repo_id, 7);
    assert_eq!(b.issue, 11);
    assert_eq!(b.token, c.token);
    assert_eq!(b.amount, 100 * UNIT);
    assert_eq!(b.fee_bps, FEE_BPS);
    assert_eq!(b.grace_secs, GRACE);
    assert_eq!(b.deadline, deadline);
    assert!(b.relayer_allowed);
    assert_eq!(b.status, Status::Open);
    assert_eq!(b.winner, None);

    let second = c.client.fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: 7,
        issue: 12,
        token: c.token2.clone(),
        amount: 50 * UNIT,
        deadline,
        relayer_allowed: false,
    });
    assert_eq!(second, first + 1);
    let b2 = c.client.get_bounty(&second);
    assert_eq!(b2.id, second);
    assert_eq!(b2.token, c.token2);
    assert_eq!(b2.amount, 50 * UNIT);
    assert!(!b2.relayer_allowed);
    assert_eq!(b2.status, Status::Open);
    assert_eq!(b2.winner, None);
}
