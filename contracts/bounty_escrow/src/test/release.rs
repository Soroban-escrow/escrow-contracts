use soroban_sdk::{testutils::Address as _, token::StellarAssetClient, Address, Vec as SVec};

use super::setup::*;
use crate::{Error, Status, WinnerShare};

fn split(c: &Ctx, shares: &[(Address, u32)]) -> SVec<WinnerShare> {
    let mut result = SVec::new(&c.env);
    for (winner, share_bps) in shares {
        result.push_back(WinnerShare {
            winner: winner.clone(),
            share_bps: *share_bps,
        });
    }
    result
}

#[test]
fn maintainer_releases_with_correct_fee() {
    let c = Ctx::new();
    let id = c.fund(1);
    let settlement = c.client.release(&c.maintainer, &id, &c.winner);
    assert_eq!(settlement.net, 97 * UNIT);
    assert_eq!(settlement.fee, 3 * UNIT);
    assert!(!settlement.deferred);
    assert_eq!(c.bal(&c.token, &c.winner), 97 * UNIT);
    assert_eq!(c.bal(&c.token, &c.treasury), 0);
    assert_eq!(c.contract_bal(&c.token), 3 * UNIT);
    assert_eq!(c.client.get_totals(&c.token).accrued_fees, 3 * UNIT);
    let b = c.client.get_bounty(&id);
    assert_eq!(b.status, Status::Released);
    assert_eq!(b.winner, Some(c.winner.clone()));
    c.assert_invariant(&c.token);
    assert_eq!(c.client.withdraw_fees(&c.treasury, &c.token), 3 * UNIT);
    assert_eq!(c.bal(&c.token, &c.treasury), 3 * UNIT);
    assert_eq!(c.contract_bal(&c.token), 0);
    assert_eq!(c.client.get_totals(&c.token).accrued_fees, 0);
    c.assert_invariant(&c.token);
}

#[test]
fn relayer_releases_when_allowed() {
    let c = Ctx::new();
    let id = c.fund_with(1, 100 * UNIT, true);
    c.client.release(&c.relayer, &id, &c.winner);
    assert_eq!(c.bal(&c.token, &c.winner), 97 * UNIT);
}

#[test]
fn release_authorization_returns_each_authorized_role() {
    let c = Ctx::new();
    let id = c.fund_with(1, 100 * UNIT, false);
    let bounty = c.client.get_bounty(&id);
    let config = c.client.get_config();

    assert_eq!(
        crate::authorize_release(&c.maintainer, &bounty, &config),
        Ok(crate::ReleaseRole::Maintainer)
    );
    assert_eq!(
        crate::authorize_release(&c.relayer, &bounty, &config),
        Err(Error::RelayerNotAllowed)
    );

    let relayer_bounty = {
        let id = c.fund_with(2, 100 * UNIT, true);
        c.client.get_bounty(&id)
    };
    assert_eq!(
        crate::authorize_release(&c.relayer, &relayer_bounty, &config),
        Ok(crate::ReleaseRole::Relayer)
    );
    assert_eq!(
        crate::authorize_release(&Address::generate(&c.env), &bounty, &config),
        Err(Error::Unauthorized)
    );
}

#[test]
fn relayer_rejected_when_not_allowed() {
    let c = Ctx::new();
    let id = c.fund_with(1, 100 * UNIT, false);
    let r = c.client.try_release(&c.relayer, &id, &c.winner);
    assert_eq!(r.unwrap_err().unwrap(), Error::RelayerNotAllowed);
    c.client.release(&c.maintainer, &id, &c.winner);
}

#[test]
fn random_address_rejected() {
    let c = Ctx::new();
    let id = c.fund(1);
    let r = c
        .client
        .try_release(&Address::generate(&c.env), &id, &c.winner);
    assert_eq!(r.unwrap_err().unwrap(), Error::Unauthorized);
}

#[test]
fn self_payout_rejected() {
    let c = Ctx::new();
    let id = c.fund(1);
    let r = c.client.try_release(&c.maintainer, &id, &c.maintainer);
    assert_eq!(r.unwrap_err().unwrap(), Error::SelfPayout);
}

#[test]
fn release_after_deadline_before_refund_works() {
    let c = Ctx::new();
    let id = c.fund(1);
    c.set_time(c.now() + 7 * DAY + GRACE + 10 * DAY);
    c.client.release(&c.maintainer, &id, &c.winner);
    assert_eq!(c.client.get_bounty(&id).status, Status::Released);
}

#[test]
fn release_keeps_working_while_paused() {
    let c = Ctx::new();
    let id = c.fund(1);
    c.client.pause(&c.admin);
    c.client.release(&c.maintainer, &id, &c.winner);
    assert_eq!(c.client.get_bounty(&id).status, Status::Released);
    let blocked = c.client.try_fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue: 2,
        token: c.token.clone(),
        amount: UNIT,
        deadline: c.now() + 7 * DAY,
        relayer_allowed: true,
    });
    assert_eq!(blocked.unwrap_err().unwrap(), Error::Paused);
}

#[test]
fn double_release_rejected() {
    let c = Ctx::new();
    let id = c.fund(1);
    c.client.release(&c.maintainer, &id, &c.winner);
    let r = c.client.try_release(&c.maintainer, &id, &c.winner);
    assert_eq!(r.unwrap_err().unwrap(), Error::InvalidStatus);
    assert_eq!(c.bal(&c.token, &c.winner), 97 * UNIT);
}

#[test]
fn release_on_disputed_rejected() {
    let c = Ctx::new();
    let id = c.fund(1);
    c.client.open_dispute(&c.maintainer, &id);
    let r = c.client.try_release(&c.maintainer, &id, &c.winner);
    assert_eq!(r.unwrap_err().unwrap(), Error::InvalidStatus);
}

#[test]
fn fee_snapshot_survives_fee_change_and_dust_goes_to_winner() {
    let c = Ctx::new();
    let id = c.fund_with(1, 33 * UNIT / 10 + 1, true); // fee rounds down
    c.client.set_fee(&c.admin, &1_000);
    c.client.release(&c.maintainer, &id, &c.winner);
    let amount = 33 * UNIT / 10 + 1;
    let fee = amount * 300 / 10_000;
    assert_eq!(c.bal(&c.token, &c.treasury), 0);
    assert_eq!(c.client.get_totals(&c.token).accrued_fees, fee);
    assert_eq!(c.bal(&c.token, &c.winner), amount - fee);
    c.client.withdraw_fees(&c.treasury, &c.token);
    assert_eq!(c.bal(&c.token, &c.treasury), fee);
}

#[test]
fn release_requires_caller_auth() {
    let c = Ctx::new();
    let id = c.fund(1);
    c.env.set_auths(&[]);
    assert!(c.client.try_release(&c.maintainer, &id, &c.winner).is_err());
}

#[test]
fn zero_fee_pays_treasury_nothing() {
    let c = Ctx::new();
    c.client.set_fee(&c.admin, &0);
    let id = c.fund(1);
    c.client.release(&c.maintainer, &id, &c.winner);
    assert_eq!(c.bal(&c.token, &c.treasury), 0);
    assert_eq!(c.bal(&c.token, &c.winner), 100 * UNIT);
}

#[test]
fn tiny_amount_rounds_fee_to_zero() {
    let c = CtxBuilder::new().fee_bps(300).limits(1, 500 * UNIT).build();
    let id = c.fund_with(99, 33, true);

    let settlement = c.client.release(&c.maintainer, &id, &c.winner);
    assert_eq!(settlement.fee, 0);
    assert_eq!(settlement.net, 33);
    assert_eq!(c.bal(&c.token, &c.winner), 33);
    assert_eq!(c.bal(&c.token, &c.treasury), 0);
    c.assert_invariant(&c.token);
}

#[test]
fn contract_address_as_winner_rejected() {
    let c = Ctx::new();
    let id = c.fund(1);
    let r = c.client.try_release(&c.maintainer, &id, &c.client.address);
    assert_eq!(r.unwrap_err().unwrap(), Error::SelfPayout);
    assert_eq!(c.contract_bal(&c.token), 100 * UNIT);
}

#[test]
fn split_release_assigns_dust_to_first_winner() {
    let c = Ctx::new();
    let second = Address::generate(&c.env);
    let id = c.fund_with(1, UNIT + 1, true);
    c.client.release_split(
        &c.maintainer,
        &id,
        &split(&c, &[(c.winner.clone(), 3_333), (second.clone(), 6_667)]),
    );
    let net = UNIT + 1 - (UNIT + 1) * FEE_BPS as i128 / 10_000;
    let second_amount = net * 6_667 / 10_000;
    assert_eq!(c.bal(&c.token, &second), second_amount);
    assert_eq!(c.bal(&c.token, &c.winner), net - second_amount);
    c.assert_invariant(&c.token);
}

#[test]
fn split_release_validates_count_sum_and_duplicates() {
    let c = Ctx::new();
    let id = c.fund(1);
    assert_eq!(
        c.client
            .try_release_split(&c.maintainer, &id, &SVec::new(&c.env))
            .unwrap_err()
            .unwrap(),
        Error::InvalidWinners
    );
    let duplicate = split(&c, &[(c.winner.clone(), 5_000), (c.winner.clone(), 5_000)]);
    assert_eq!(
        c.client
            .try_release_split(&c.maintainer, &id, &duplicate)
            .unwrap_err()
            .unwrap(),
        Error::InvalidWinners
    );
    let bad_sum = split(&c, &[(c.winner.clone(), 9_999)]);
    assert_eq!(
        c.client
            .try_release_split(&c.maintainer, &id, &bad_sum)
            .unwrap_err()
            .unwrap(),
        Error::InvalidSplit
    );
}

#[test]
fn split_release_supports_five_winners() {
    let c = Ctx::new();
    let winners = [
        c.winner.clone(),
        Address::generate(&c.env),
        Address::generate(&c.env),
        Address::generate(&c.env),
        Address::generate(&c.env),
    ];
    let id = c.fund(1);
    c.client.release_split(
        &c.maintainer,
        &id,
        &split(
            &c,
            &[
                (winners[0].clone(), 2_000),
                (winners[1].clone(), 2_000),
                (winners[2].clone(), 2_000),
                (winners[3].clone(), 2_000),
                (winners[4].clone(), 2_000),
            ],
        ),
    );
    assert_eq!(
        winners
            .iter()
            .map(|winner| c.bal(&c.token, winner))
            .sum::<i128>(),
        97 * UNIT
    );
}

#[test]
fn relayer_limit_caps_and_rolls_over_but_maintainer_bypasses() {
    let c = Ctx::new();
    c.client
        .set_relayer_limit(&c.admin, &c.token, &DAY, &(100 * UNIT));
    let first = c.fund(1);
    c.client.release(&c.relayer, &first, &c.winner);
    let second = c.fund(2);
    assert_eq!(
        c.client
            .try_release(&c.relayer, &second, &c.winner)
            .unwrap_err()
            .unwrap(),
        Error::RelayerLimitExceeded
    );
    c.client.release(&c.maintainer, &second, &c.winner);
    let third = c.fund(3);
    c.set_time(c.now() + DAY);
    c.client.release(&c.relayer, &third, &c.winner);
}

// ── Cross-maintainer isolation ────────────────────────────────────────

#[test]
fn maintainer_b_cannot_release_or_dispute_maintainer_as_bounty() {
    let c = Ctx::new();
    let maintainer_b = c.second_maintainer();
    let id_a = c.fund(1);

    let r = c.client.try_release(&maintainer_b, &id_a, &c.winner);
    assert_eq!(r.unwrap_err().unwrap(), Error::Unauthorized);
    let r = c.client.try_open_dispute(&maintainer_b, &id_a);
    assert_eq!(r.unwrap_err().unwrap(), Error::Unauthorized);

    // B's own funds and bounty are untouched by the rejected attempts.
    assert_eq!(c.bal(&c.token, &maintainer_b), 10_000 * UNIT);
    assert_eq!(c.client.get_bounty(&id_a).status, Status::Open);

    // The real maintainer can still release normally.
    c.client.release(&c.maintainer, &id_a, &c.winner);
    assert_eq!(c.bal(&c.token, &c.winner), 97 * UNIT);
}

// ── Fee extremes end to end ───────────────────────────────────────────

// ── Relayer configured as its own bounty's maintainer ────────────────

#[test]
fn relayer_release_as_its_own_bounty_maintainer_takes_maintainer_path() {
    let c = Ctx::new();
    // The bounty opts out of relayer release...
    let id = c.fund_with(1, 100 * UNIT, false);
    // ...but the configured relayer is also this bounty's maintainer.
    c.client.set_relayer(&c.admin, &c.maintainer);

    // `authorize_release` checks `caller == maintainer` first, so this takes
    // the maintainer path and succeeds even though `relayer_allowed` is
    // false and no relayer rate limit applies here.
    let settlement = c.client.release(&c.maintainer, &id, &c.winner);
    assert!(!settlement.deferred);
    assert_eq!(c.bal(&c.token, &c.winner), 97 * UNIT);

    // SelfPayout is still enforced in this configuration.
    let id2 = c.fund_with(2, 100 * UNIT, false);
    let r = c.client.try_release(&c.maintainer, &id2, &c.maintainer);
    assert_eq!(r.unwrap_err().unwrap(), Error::SelfPayout);
}

#[test]
fn release_at_max_fee_pays_ninety_percent_and_accrues_ten_percent() {
    let c = Ctx::new();
    c.client.set_fee(&c.admin, &crate::fees::MAX_FEE_BPS);
    let id = c.fund(1);

    let settlement = c.client.release(&c.maintainer, &id, &c.winner);

    assert_eq!(settlement.net, 90 * UNIT);
    assert_eq!(settlement.fee, 10 * UNIT);
    assert!(!settlement.deferred);
    assert_eq!(c.bal(&c.token, &c.winner), 90 * UNIT);
    assert_eq!(c.client.get_totals(&c.token).accrued_fees, 10 * UNIT);
    c.assert_invariant(&c.token);
}

#[test]
fn claim_without_deferred_payout_returns_nothing_to_claim() {
    let c = Ctx::new();
    let id = c.fund(1);
    let r = c.client.try_claim(&c.winner, &id);
    assert_eq!(r.unwrap_err().unwrap(), Error::NothingToClaim);
}

#[test]
fn deferred_claim_succeeds_once_and_rejects_second_claim() {
    let c = Ctx::new();
    let id = c.fund(1);
    StellarAssetClient::new(&c.env, &c.token).set_authorized(&c.winner, &false);
    let settlement = c.client.release(&c.maintainer, &id, &c.winner);
    assert!(settlement.deferred);

    let record_before = c.client.get_claim(&id).unwrap();
    let total_before = c.client.claimable_total(&c.token);
    let balance_before = c.contract_bal(&c.token);
    let stranger = Address::generate(&c.env);
    assert_eq!(
        c.client.try_claim(&stranger, &id).unwrap_err().unwrap(),
        Error::Unauthorized
    );
    assert_eq!(c.client.get_claim(&id), Some(record_before.clone()));
    assert_eq!(c.client.claimable_total(&c.token), total_before);
    assert_eq!(c.contract_bal(&c.token), balance_before);

    StellarAssetClient::new(&c.env, &c.token).set_authorized(&c.winner, &true);
    c.client.claim(&c.winner, &id);
    assert_eq!(c.bal(&c.token, &c.winner), 97 * UNIT);
    assert_eq!(c.client.claimable_total(&c.token), 0);

    let r = c.client.try_claim(&c.winner, &id);
    assert_eq!(r.unwrap_err().unwrap(), Error::AlreadyClaimed);
}

#[test]
fn deferred_claimable_total_accumulates_and_claims_out_of_order() {
    let c = Ctx::new();
    let first = c.fund(1);
    let second = c.fund(2);
    StellarAssetClient::new(&c.env, &c.token).set_authorized(&c.winner, &false);

    assert!(c.client.release(&c.maintainer, &first, &c.winner).deferred);
    assert_eq!(c.client.claimable_total(&c.token), 97 * UNIT);
    assert!(c.client.release(&c.maintainer, &second, &c.winner).deferred);
    assert_eq!(c.client.claimable_total(&c.token), 194 * UNIT);

    StellarAssetClient::new(&c.env, &c.token).set_authorized(&c.winner, &true);
    c.client.claim(&c.winner, &second);
    assert_eq!(c.client.claimable_total(&c.token), 97 * UNIT);
    c.client.claim(&c.winner, &first);
    assert_eq!(c.client.claimable_total(&c.token), 0);
    assert_eq!(c.bal(&c.token, &c.winner), 194 * UNIT);
    assert_eq!(c.contract_bal(&c.token), 6 * UNIT);
    c.assert_invariant(&c.token);
}

#[test]
fn deferred_claim_works_while_paused() {
    let c = Ctx::new();
    let id = c.fund(1);
    StellarAssetClient::new(&c.env, &c.token).set_authorized(&c.winner, &false);
    c.client.release(&c.maintainer, &id, &c.winner);
    StellarAssetClient::new(&c.env, &c.token).set_authorized(&c.winner, &true);

    c.client.pause(&c.admin);
    c.client.claim(&c.winner, &id);

    assert_eq!(c.bal(&c.token, &c.winner), 97 * UNIT);
    assert_eq!(c.client.claimable_total(&c.token), 0);
}

#[test]
fn deferred_claim_works_after_token_is_removed() {
    let c = Ctx::new();
    let id = c.fund(1);
    StellarAssetClient::new(&c.env, &c.token).set_authorized(&c.winner, &false);
    c.client.release(&c.maintainer, &id, &c.winner);
    StellarAssetClient::new(&c.env, &c.token).set_authorized(&c.winner, &true);

    c.client.remove_token(&c.admin, &c.token);
    c.client.claim(&c.winner, &id);

    assert_eq!(c.bal(&c.token, &c.winner), 97 * UNIT);
    assert_eq!(c.client.claimable_total(&c.token), 0);
    assert_eq!(c.contract_bal(&c.token), 3 * UNIT);
    c.assert_invariant(&c.token);
}

#[test]
fn deferred_claim_requires_winner_auth_without_mocked_auth() {
    let c = Ctx::new();
    let id = c.fund(1);
    StellarAssetClient::new(&c.env, &c.token).set_authorized(&c.winner, &false);
    c.client.release(&c.maintainer, &id, &c.winner);
    StellarAssetClient::new(&c.env, &c.token).set_authorized(&c.winner, &true);

    c.env.set_auths(&[]);
    assert!(c.client.try_claim(&c.winner, &id).is_err());
    assert_eq!(c.client.claimable_total(&c.token), 97 * UNIT);
    assert_eq!(c.bal(&c.token, &c.winner), 0);
}

// ── Relayer limit coverage ─────────────────────────

fn fund_token2(c: &Ctx, issue: u64) -> u64 {
    c.client.fund_bounty(&crate::FundBountyParams {
        maintainer: c.maintainer.clone(),
        repo_id: REPO,
        issue,
        token: c.token2.clone(),
        amount: 100 * UNIT,
        deadline: c.now() + 7 * DAY,
        relayer_allowed: true,
    })
}

#[test]
fn set_relayer_limit_rejects_zero_window_and_zero_cap() {
    let c = Ctx::new();
    assert_eq!(
        c.client
            .try_set_relayer_limit(&c.admin, &c.token, &0, &(100 * UNIT))
            .unwrap_err()
            .unwrap(),
        Error::InvalidDeadline
    );
    assert_eq!(
        c.client
            .try_set_relayer_limit(&c.admin, &c.token, &DAY, &0)
            .unwrap_err()
            .unwrap(),
        Error::InvalidDeadline
    );
    // No limit was stored: the relayer can still release more than any cap.
    let id = c.fund_with(1, 500 * UNIT, true);
    c.client.release(&c.relayer, &id, &c.winner);
}

#[test]
fn set_relayer_limit_is_admin_only() {
    let c = Ctx::new();
    for caller in [
        c.maintainer.clone(),
        c.relayer.clone(),
        Address::generate(&c.env),
    ] {
        assert_eq!(
            c.client
                .try_set_relayer_limit(&caller, &c.token, &DAY, &(100 * UNIT))
                .unwrap_err()
                .unwrap(),
            Error::Unauthorized
        );
    }
    c.client
        .set_relayer_limit(&c.admin, &c.token, &DAY, &(100 * UNIT));
}

#[test]
fn relayer_usage_is_isolated_per_token() {
    let c = Ctx::new();
    c.client
        .set_relayer_limit(&c.admin, &c.token, &DAY, &(100 * UNIT));
    c.client
        .set_relayer_limit(&c.admin, &c.token2, &DAY, &(100 * UNIT));

    // Exhaust token A's cap.
    let a1 = c.fund(1);
    c.client.release(&c.relayer, &a1, &c.winner);
    let a2 = c.fund(2);
    assert_eq!(
        c.client
            .try_release(&c.relayer, &a2, &c.winner)
            .unwrap_err()
            .unwrap(),
        Error::RelayerLimitExceeded
    );

    // Token B's cap is untouched.
    let b1 = fund_token2(&c, 3);
    c.client.release(&c.relayer, &b1, &c.winner);
    assert_eq!(c.bal(&c.token2, &c.winner), 97 * UNIT);
    let b2 = fund_token2(&c, 4);
    assert_eq!(
        c.client
            .try_release(&c.relayer, &b2, &c.winner)
            .unwrap_err()
            .unwrap(),
        Error::RelayerLimitExceeded
    );
}

#[test]
fn relayer_quota_views_report_usage_and_expired_windows() {
    let c = Ctx::new();
    assert_eq!(c.client.get_relayer_limit(&c.token), None);
    assert_eq!(c.client.relayer_remaining(&c.token), None);

    let cap = 200 * UNIT;
    c.client.set_relayer_limit(&c.admin, &c.token, &DAY, &cap);
    assert_eq!(
        c.client.get_relayer_limit(&c.token),
        Some(crate::RelayerLimit {
            window_secs: DAY,
            cap,
        })
    );
    assert_eq!(
        c.client.relayer_remaining(&c.token),
        Some(crate::RelayerQuota {
            used: 0,
            remaining: cap,
            resets_at: c.now() + DAY,
        })
    );

    let id = c.fund(1);
    c.client.release(&c.relayer, &id, &c.winner);
    assert_eq!(
        c.client.relayer_remaining(&c.token),
        Some(crate::RelayerQuota {
            used: 100 * UNIT,
            remaining: 100 * UNIT,
            resets_at: c.now() + DAY,
        })
    );

    c.set_time(c.now() + DAY);
    assert_eq!(
        c.client.relayer_remaining(&c.token),
        Some(crate::RelayerQuota {
            used: 0,
            remaining: cap,
            resets_at: c.now() + DAY,
        })
    );
}

#[test]
fn relayer_limit_window_anchored_at_zero_when_ledger_time_is_small() {
    let c = Ctx::new();
    // Ledger time well below window_secs, usage never initialised.
    c.set_time(1_000);
    c.client
        .set_relayer_limit(&c.admin, &c.token, &DAY, &(100 * UNIT));
    let first = c.fund(1);
    let second = c.fund(2);
    let third = c.fund(3);

    c.client.release(&c.relayer, &first, &c.winner);
    // Same window: the second release goes over the cap.
    assert_eq!(
        c.client
            .try_release(&c.relayer, &second, &c.winner)
            .unwrap_err()
            .unwrap(),
        Error::RelayerLimitExceeded
    );

    // One second before window_secs the window anchored at 0 is still open.
    c.set_time(DAY - 1);
    assert_eq!(
        c.client
            .try_release(&c.relayer, &second, &c.winner)
            .unwrap_err()
            .unwrap(),
        Error::RelayerLimitExceeded
    );

    // Exactly at window_secs the window rolls over: anchoring is at 0, not at
    // the first release (1_000), so the reset happens at DAY, not DAY + 1_000.
    c.set_time(DAY);
    c.client.release(&c.relayer, &second, &c.winner);
    // The new window is anchored at DAY and is already full.
    assert_eq!(
        c.client
            .try_release(&c.relayer, &third, &c.winner)
            .unwrap_err()
            .unwrap(),
        Error::RelayerLimitExceeded
    );
    c.set_time(2 * DAY);
    c.client.release(&c.relayer, &third, &c.winner);
}

#[test]
fn release_split_is_charged_against_relayer_limit() {
    let c = Ctx::new();
    let second = Address::generate(&c.env);
    let shares = split(&c, &[(c.winner.clone(), 5_000), (second.clone(), 5_000)]);
    c.client
        .set_relayer_limit(&c.admin, &c.token, &DAY, &(50 * UNIT));

    // Over the cap: fails and moves nothing.
    let over = c.fund(1);
    let before = c.contract_bal(&c.token);
    assert_eq!(
        c.client
            .try_release_split(&c.relayer, &over, &shares)
            .unwrap_err()
            .unwrap(),
        Error::RelayerLimitExceeded
    );
    assert_eq!(c.contract_bal(&c.token), before);
    assert_eq!(c.bal(&c.token, &c.winner), 0);
    assert_eq!(c.bal(&c.token, &second), 0);
    assert_eq!(c.client.get_bounty(&over).status, Status::Open);

    // The maintainer is not charged.
    c.client.release_split(&c.maintainer, &over, &shares);
    assert_eq!(c.client.get_bounty(&over).status, Status::Released);

    // Within the cap: succeeds and consumes usage (150 cap, 100 used).
    c.client
        .set_relayer_limit(&c.admin, &c.token, &DAY, &(150 * UNIT));
    let within = c.fund(2);
    c.client.release_split(&c.relayer, &within, &shares);
    assert_eq!(c.client.get_bounty(&within).status, Status::Released);
    let next = c.fund(3);
    assert_eq!(
        c.client
            .try_release_split(&c.relayer, &next, &shares)
            .unwrap_err()
            .unwrap(),
        Error::RelayerLimitExceeded
    );
    c.assert_invariant(&c.token);
}

#[test]
fn release_split_rejects_relayer_when_not_allowed() {
    let c = Ctx::new();
    let shares = split(&c, &[(c.winner.clone(), 10_000)]);
    let id = c.fund_with(1, 100 * UNIT, false);
    assert_eq!(
        c.client
            .try_release_split(&c.relayer, &id, &shares)
            .unwrap_err()
            .unwrap(),
        Error::RelayerNotAllowed
    );
    assert_eq!(c.bal(&c.token, &c.winner), 0);
    c.client.release_split(&c.maintainer, &id, &shares);
    assert_eq!(c.bal(&c.token, &c.winner), 97 * UNIT);
}
