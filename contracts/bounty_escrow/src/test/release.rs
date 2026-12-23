use soroban_sdk::{
    testutils::{Address as _, Events as _, MockAuth, MockAuthInvoke},
    token::StellarAssetClient,
    Address, Event, IntoVal, Vec as SVec,
};

use super::setup::*;
use crate::{Error, ReleaseBatchItem, Status, WinnerShare, MAX_RELEASE_BATCH};

#[test]
fn admin_cannot_release() {
    // #82: admin power is config/upgrade only; mock a real, specifically-
    // addressed admin signature (not `mock_all_auths`' blanket pass) to prove
    // the rejection is the maintainer/relayer check, not a missing signature.
    let c = Ctx::new();
    let id = c.fund(1);
    c.env.mock_auths(&[MockAuth {
        address: &c.admin,
        invoke: &MockAuthInvoke {
            contract: &c.client.address,
            fn_name: "release",
            args: (c.admin.clone(), id, c.winner.clone(), 0u64).into_val(&c.env),
            sub_invokes: &[],
        },
    }]);
    assert_eq!(
        c.client
            .try_release(&c.admin, &id, &c.winner, &0u64)
            .unwrap_err()
            .unwrap(),
        Error::Unauthorized
    );
}

#[test]
fn any_listed_relayer_can_release_and_a_removed_one_cannot() {
    // #69: an added relayer releases alongside the primary one; once removed it is rejected.
    let c = Ctx::new();
    let first = c.fund(1);
    let second = c.fund(2);
    let third = c.fund(3);
    let r2 = Address::generate(&c.env);
    c.client.add_relayer(&c.admin, &r2);

    c.client.release(&r2, &first, &c.winner, &1u64);
    c.client.release(&c.relayer, &second, &c.winner, &2u64);
    assert_eq!(c.client.get_bounty(&first).status, Status::Released);
    assert_eq!(c.client.get_bounty(&second).status, Status::Released);

    c.client.remove_relayer(&c.admin, &r2);
    assert_eq!(
        c.client
            .try_release(&r2, &third, &c.winner, &3u64)
            .unwrap_err()
            .unwrap(),
        Error::Unauthorized
    );
    assert_eq!(c.client.get_bounty(&third).status, Status::Open);
}

#[test]
fn an_added_relayer_still_needs_relayer_opt_in() {
    let c = Ctx::new();
    let id = c.fund(1);
    let r2 = Address::generate(&c.env);
    c.client.add_relayer(&c.admin, &r2);
    c.client.disable_relayer(&c.maintainer, &id);
    assert_eq!(
        c.client
            .try_release(&r2, &id, &c.winner, &0u64)
            .unwrap_err()
            .unwrap(),
        Error::RelayerNotAllowed
    );
}

#[test]
fn set_relayer_rotation_moves_release_power() {
    // #83: after `set_relayer`, the old relayer loses all power over bounties
    // funded before the rotation; the new relayer gains it immediately.
    let c = Ctx::new();
    let id = c.fund(1); // relayer_allowed = true, funded under the old relayer
    let new_relayer = Address::generate(&c.env);
    c.client.set_relayer(&c.admin, &new_relayer);

    assert_eq!(
        c.client
            .try_release(&c.relayer, &id, &c.winner, &0u64)
            .unwrap_err()
            .unwrap(),
        Error::Unauthorized
    );

    c.client.release(&new_relayer, &id, &c.winner, &42u64);
    let expected = crate::events::Released {
        id,
        winner: c.winner.clone(),
        net: 97 * UNIT,
        fee: 3 * UNIT,
        caller: new_relayer,
        deferred: false,
        pr_number: 42,
    };
    assert_eq!(
        c.env.events().all().events().last().unwrap(),
        &expected.to_xdr(&c.env, &c.client.address)
    );
}

#[test]
fn treasury_rotation_applies_to_fees_from_bounties_released_earlier() {
    // #85: `release` never touches treasury directly — fee accrues per-token
    // and only reaches treasury via `withdraw_fees`, which reads `cfg.treasury`
    // live. Rotating treasury after release but before withdrawal redirects
    // fees already accrued under the old treasury.
    let c = Ctx::new();
    let id = c.fund(1);
    c.client.release(&c.maintainer, &id, &c.winner, &0u64); // fee = 3 * UNIT accrues

    let new_treasury = Address::generate(&c.env);
    c.client.set_treasury(&c.admin, &new_treasury);

    let withdrawn = c.client.withdraw_fees(&c.admin, &c.token);
    assert_eq!(withdrawn, 3 * UNIT);
    assert_eq!(c.bal(&c.token, &new_treasury), 3 * UNIT);
    assert_eq!(c.bal(&c.token, &c.treasury), 0);
}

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
    let settlement = c.client.release(&c.maintainer, &id, &c.winner, &0u64);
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
    c.client.release(&c.relayer, &id, &c.winner, &0u64);
    assert_eq!(c.bal(&c.token, &c.winner), 97 * UNIT);
}

#[test]
fn release_authorization_returns_each_authorized_role() {
    let c = Ctx::new();
    let id = c.fund_with(1, 100 * UNIT, false);
    let bounty = c.client.get_bounty(&id);
    let config = c.client.get_config();
    // the relayer set is read from contract storage, so run the checks inside the contract
    let authorize = |caller: &Address, b: &crate::Bounty| {
        c.env.as_contract(&c.client.address, || {
            crate::authorize_release(&c.env, caller, b, &config)
        })
    };

    assert_eq!(
        authorize(&c.maintainer, &bounty),
        Ok(crate::ReleaseRole::Maintainer)
    );
    assert_eq!(
        authorize(&c.relayer, &bounty),
        Err(Error::RelayerNotAllowed)
    );

    let relayer_bounty = {
        let id = c.fund_with(2, 100 * UNIT, true);
        c.client.get_bounty(&id)
    };
    assert_eq!(
        authorize(&c.relayer, &relayer_bounty),
        Ok(crate::ReleaseRole::Relayer)
    );
    assert_eq!(
        authorize(&Address::generate(&c.env), &bounty),
        Err(Error::Unauthorized)
    );
}

#[test]
fn relayer_rejected_when_not_allowed() {
    let c = Ctx::new();
    let id = c.fund_with(1, 100 * UNIT, false);
    let r = c.client.try_release(&c.relayer, &id, &c.winner, &0u64);
    assert_eq!(r.unwrap_err().unwrap(), Error::RelayerNotAllowed);
    c.client.release(&c.maintainer, &id, &c.winner, &0u64);
}

#[test]
fn random_address_rejected() {
    let c = Ctx::new();
    let id = c.fund(1);
    let r = c
        .client
        .try_release(&Address::generate(&c.env), &id, &c.winner, &0u64);
    assert_eq!(r.unwrap_err().unwrap(), Error::Unauthorized);
}

#[test]
fn self_payout_rejected() {
    let c = Ctx::new();
    let id = c.fund(1);
    let r = c
        .client
        .try_release(&c.maintainer, &id, &c.maintainer, &0u64);
    assert_eq!(r.unwrap_err().unwrap(), Error::SelfPayout);
}

#[test]
fn release_after_deadline_before_refund_works() {
    let c = Ctx::new();
    let id = c.fund(1);
    c.set_time(c.now() + 7 * DAY + GRACE + 10 * DAY);
    c.client.release(&c.maintainer, &id, &c.winner, &0u64);
    assert_eq!(c.client.get_bounty(&id).status, Status::Released);
}

#[test]
fn release_keeps_working_while_paused() {
    let c = Ctx::new();
    let id = c.fund(1);
    c.client.pause(&c.admin);
    c.client.release(&c.maintainer, &id, &c.winner, &0u64);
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
    c.client.release(&c.maintainer, &id, &c.winner, &0u64);
    let r = c.client.try_release(&c.maintainer, &id, &c.winner, &0u64);
    assert_eq!(r.unwrap_err().unwrap(), Error::InvalidStatus);
    assert_eq!(c.bal(&c.token, &c.winner), 97 * UNIT);
}

#[test]
fn release_on_disputed_rejected() {
    let c = Ctx::new();
    let id = c.fund(1);
    c.client.open_dispute(&c.maintainer, &id);
    let r = c.client.try_release(&c.maintainer, &id, &c.winner, &0u64);
    assert_eq!(r.unwrap_err().unwrap(), Error::InvalidStatus);
}

#[test]
fn fee_snapshot_survives_fee_change_and_dust_goes_to_winner() {
    let c = Ctx::new();
    let id = c.fund_with(1, 33 * UNIT / 10 + 1, true); // fee rounds down
    c.raise_fee(1_000);
    c.client.release(&c.maintainer, &id, &c.winner, &0u64);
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
    assert!(c
        .client
        .try_release(&c.maintainer, &id, &c.winner, &0u64)
        .is_err());
}

#[test]
fn zero_fee_pays_treasury_nothing() {
    let c = Ctx::new();
    c.raise_fee(0);
    let id = c.fund(1);
    c.client.release(&c.maintainer, &id, &c.winner, &0u64);
    assert_eq!(c.bal(&c.token, &c.treasury), 0);
    assert_eq!(c.bal(&c.token, &c.winner), 100 * UNIT);
}

#[test]
fn tiny_amount_rounds_fee_to_zero() {
    let c = CtxBuilder::new().fee_bps(300).limits(1, 500 * UNIT).build();
    let id = c.fund_with(99, 33, true);

    let settlement = c.client.release(&c.maintainer, &id, &c.winner, &0u64);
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
    let r = c
        .client
        .try_release(&c.maintainer, &id, &c.client.address, &0u64);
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
    c.client.release(&c.relayer, &first, &c.winner, &0u64);
    let second = c.fund(2);
    assert_eq!(
        c.client
            .try_release(&c.relayer, &second, &c.winner, &0u64)
            .unwrap_err()
            .unwrap(),
        Error::RelayerLimitExceeded
    );
    c.client.release(&c.maintainer, &second, &c.winner, &0u64);
    let third = c.fund(3);
    c.set_time(c.now() + DAY);
    c.client.release(&c.relayer, &third, &c.winner, &0u64);
}

// ── Cross-maintainer isolation ────────────────────────────────────────

#[test]
fn maintainer_b_cannot_release_or_dispute_maintainer_as_bounty() {
    let c = Ctx::new();
    let maintainer_b = c.second_maintainer();
    let id_a = c.fund(1);

    let r = c.client.try_release(&maintainer_b, &id_a, &c.winner, &0u64);
    assert_eq!(r.unwrap_err().unwrap(), Error::Unauthorized);
    let r = c.client.try_open_dispute(&maintainer_b, &id_a);
    assert_eq!(r.unwrap_err().unwrap(), Error::Unauthorized);

    // B's own funds and bounty are untouched by the rejected attempts.
    assert_eq!(c.bal(&c.token, &maintainer_b), 10_000 * UNIT);
    assert_eq!(c.client.get_bounty(&id_a).status, Status::Open);

    // The real maintainer can still release normally.
    c.client.release(&c.maintainer, &id_a, &c.winner, &0u64);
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
    let settlement = c.client.release(&c.maintainer, &id, &c.winner, &0u64);
    assert!(!settlement.deferred);
    assert_eq!(c.bal(&c.token, &c.winner), 97 * UNIT);

    // SelfPayout is still enforced in this configuration.
    let id2 = c.fund_with(2, 100 * UNIT, false);
    let r = c
        .client
        .try_release(&c.maintainer, &id2, &c.maintainer, &0u64);
    assert_eq!(r.unwrap_err().unwrap(), Error::SelfPayout);
}

#[test]
fn release_at_max_fee_pays_ninety_percent_and_accrues_ten_percent() {
    let c = Ctx::new();
    c.raise_fee(crate::fees::MAX_FEE_BPS);
    let id = c.fund(1);

    let settlement = c.client.release(&c.maintainer, &id, &c.winner, &0u64);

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
    let settlement = c.client.release(&c.maintainer, &id, &c.winner, &0u64);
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

    assert!(
        c.client
            .release(&c.maintainer, &first, &c.winner, &0u64)
            .deferred
    );
    assert_eq!(c.client.claimable_total(&c.token), 97 * UNIT);
    assert!(
        c.client
            .release(&c.maintainer, &second, &c.winner, &0u64)
            .deferred
    );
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
    c.client.release(&c.maintainer, &id, &c.winner, &0u64);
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
    c.client.release(&c.maintainer, &id, &c.winner, &0u64);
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
    c.client.release(&c.maintainer, &id, &c.winner, &0u64);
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
        Error::InvalidLimits
    );
    assert_eq!(
        c.client
            .try_set_relayer_limit(&c.admin, &c.token, &DAY, &0)
            .unwrap_err()
            .unwrap(),
        Error::InvalidLimits
    );
    // No limit was stored: the relayer can still release more than any cap.
    let id = c.fund_with(1, 500 * UNIT, true);
    c.client.release(&c.relayer, &id, &c.winner, &0u64);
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
    c.client.release(&c.relayer, &a1, &c.winner, &0u64);
    let a2 = c.fund(2);
    assert_eq!(
        c.client
            .try_release(&c.relayer, &a2, &c.winner, &0u64)
            .unwrap_err()
            .unwrap(),
        Error::RelayerLimitExceeded
    );

    // Token B's cap is untouched.
    let b1 = fund_token2(&c, 3);
    c.client.release(&c.relayer, &b1, &c.winner, &0u64);
    assert_eq!(c.bal(&c.token2, &c.winner), 97 * UNIT);
    let b2 = fund_token2(&c, 4);
    assert_eq!(
        c.client
            .try_release(&c.relayer, &b2, &c.winner, &0u64)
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
    c.client.release(&c.relayer, &id, &c.winner, &0u64);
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

    c.client.release(&c.relayer, &first, &c.winner, &0u64);
    // Same window: the second release goes over the cap.
    assert_eq!(
        c.client
            .try_release(&c.relayer, &second, &c.winner, &0u64)
            .unwrap_err()
            .unwrap(),
        Error::RelayerLimitExceeded
    );

    // One second before window_secs the window anchored at 0 is still open.
    c.set_time(DAY - 1);
    assert_eq!(
        c.client
            .try_release(&c.relayer, &second, &c.winner, &0u64)
            .unwrap_err()
            .unwrap(),
        Error::RelayerLimitExceeded
    );

    // Exactly at window_secs the window rolls over: anchoring is at 0, not at
    // the first release (1_000), so the reset happens at DAY, not DAY + 1_000.
    c.set_time(DAY);
    c.client.release(&c.relayer, &second, &c.winner, &0u64);
    // The new window is anchored at DAY and is already full.
    assert_eq!(
        c.client
            .try_release(&c.relayer, &third, &c.winner, &0u64)
            .unwrap_err()
            .unwrap(),
        Error::RelayerLimitExceeded
    );
    c.set_time(2 * DAY);
    c.client.release(&c.relayer, &third, &c.winner, &0u64);
}

#[test]
fn release_rejects_arbiter_and_treasury_as_winner() {
    let c = Ctx::new();
    let id = c.fund(1);
    assert_eq!(
        c.client
            .try_release(&c.maintainer, &id, &c.arbiter, &0u64)
            .unwrap_err()
            .unwrap(),
        Error::ConflictOfInterest
    );
    assert_eq!(
        c.client
            .try_release(&c.maintainer, &id, &c.treasury, &0u64)
            .unwrap_err()
            .unwrap(),
        Error::ConflictOfInterest
    );
    // The rejected attempts left the bounty open, so the maintainer can still release it.
    c.client.release(&c.maintainer, &id, &c.winner, &0u64);
}

#[test]
fn release_split_rejects_arbiter_and_treasury_as_winner() {
    let c = Ctx::new();
    let id = c.fund(1);
    for blocked in [c.arbiter.clone(), c.treasury.clone()] {
        let shares = split(&c, &[(blocked, 5_000), (c.winner.clone(), 5_000)]);
        assert_eq!(
            c.client
                .try_release_split(&c.maintainer, &id, &shares)
                .unwrap_err()
                .unwrap(),
            Error::ConflictOfInterest
        );
    }
    c.client.release(&c.maintainer, &id, &c.winner, &0u64);
}

#[test]
fn relayer_fixed_window_allows_full_cap_again_right_after_boundary() {
    let c = Ctx::new();
    c.set_time(2 * DAY);
    c.client
        .set_relayer_limit(&c.admin, &c.token, &DAY, &(100 * UNIT));
    let first = c.fund_with(1, UNIT, true);
    let second = c.fund_with(2, 99 * UNIT, true);
    let third = c.fund_with(3, UNIT, true);

    // The fixed window opens at 2 * DAY with a small release.
    c.client.release(&c.relayer, &first, &c.winner, &0u64);
    // Just before the window ends the relayer spends the rest of the cap.
    c.set_time(3 * DAY - 1);
    c.client.release(&c.relayer, &second, &c.winner, &0u64);
    // One second later the window resets, so the full cap is available again (#257).
    c.set_time(3 * DAY);
    c.client.release(&c.relayer, &third, &c.winner, &0u64);
    assert_eq!(
        c.client.relayer_remaining(&c.token),
        Some(crate::RelayerQuota {
            used: UNIT,
            remaining: 99 * UNIT,
            resets_at: 4 * DAY,
        })
    );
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

#[test]
fn arbiter_cannot_release() {
    let c = Ctx::new();
    let id = c.fund(1);
    let contract_before = c.contract_bal(&c.token);
    let winner_before = c.bal(&c.token, &c.winner);

    assert_eq!(
        c.client
            .try_release(&c.arbiter, &id, &c.winner, &0u64)
            .unwrap_err()
            .unwrap(),
        Error::Unauthorized
    );
    assert_eq!(c.client.get_bounty(&id).status, Status::Open);
    assert_eq!(c.contract_bal(&c.token), contract_before);
    assert_eq!(c.bal(&c.token, &c.winner), winner_before);
}

// ── disable_relayer: one-way maintainer revocation of relayer release (#73) ──

#[test]
fn disable_relayer_is_one_way_and_blocks_future_relayer_release() {
    let c = Ctx::new();
    let id = c.fund(1); // relayer_allowed = true
    assert!(c.client.get_bounty(&id).relayer_allowed);

    c.client.disable_relayer(&c.maintainer, &id);
    let expected = crate::events::RelayerDisabled { id };
    assert_eq!(
        c.env.events().all().events().last().unwrap(),
        &expected.to_xdr(&c.env, &c.client.address)
    );
    assert!(!c.client.get_bounty(&id).relayer_allowed);

    // The relayer can no longer release this bounty ...
    assert_eq!(
        c.client
            .try_release(&c.relayer, &id, &c.winner, &0u64)
            .unwrap_err()
            .unwrap(),
        Error::RelayerNotAllowed
    );
    // ... but the maintainer still can.
    c.client.release(&c.maintainer, &id, &c.winner, &0u64);
    assert_eq!(c.client.get_bounty(&id).status, Status::Released);

    // There is no way back on: calling it again rejects once already off.
    let other_id = c.fund(2);
    c.client.disable_relayer(&c.maintainer, &other_id);
    assert_eq!(
        c.client
            .try_disable_relayer(&c.maintainer, &other_id)
            .unwrap_err()
            .unwrap(),
        Error::RelayerAlreadyDisabled
    );
}

#[test]
fn release_many_pays_all_bounties_in_one_call() {
    let c = Ctx::new();
    let id1 = c.fund_with(1, 100 * UNIT, true);
    let id2 = c.fund_with(2, 200 * UNIT, true);
    let batch = soroban_sdk::vec![
        &c.env,
        ReleaseBatchItem {
            bounty_id: id1,
            winner: c.winner.clone(),
            pr_number: 11,
        },
        ReleaseBatchItem {
            bounty_id: id2,
            winner: c.winner.clone(),
            pr_number: 12,
        },
    ];

    let settlements = c.client.release_many(&c.relayer, &batch);

    assert_eq!(settlements.len(), 2);
    assert_eq!(settlements.get(0).unwrap().net, 97 * UNIT);
    assert_eq!(settlements.get(1).unwrap().net, 194 * UNIT);
    assert_eq!(c.client.get_bounty(&id1).status, Status::Released);
    assert_eq!(c.client.get_bounty(&id2).status, Status::Released);
    assert_eq!(c.client.get_bounty(&id1).winner, Some(c.winner.clone()));
    assert_eq!(c.bal(&c.token, &c.winner), 291 * UNIT);
    let totals = c.client.get_totals(&c.token);
    assert_eq!(totals.accrued_fees, 9 * UNIT);
    assert_eq!(totals.released_net, 291 * UNIT);
    c.assert_invariant(&c.token);
}

#[test]
fn release_many_reverts_all_legs_when_one_fails() {
    let c = Ctx::new();
    let id1 = c.fund(1);
    let id2 = c.fund(2);
    let maintainer_before = c.bal(&c.token, &c.maintainer);
    let batch = soroban_sdk::vec![
        &c.env,
        ReleaseBatchItem {
            bounty_id: id1,
            winner: c.winner.clone(),
            pr_number: 21,
        },
        ReleaseBatchItem {
            bounty_id: id2,
            winner: c.maintainer.clone(),
            pr_number: 22,
        },
    ];

    let err = c
        .client
        .try_release_many(&c.maintainer, &batch)
        .unwrap_err()
        .unwrap();

    assert_eq!(err, Error::SelfPayout);
    // The first leg was rolled back with the failed transaction.
    assert_eq!(c.client.get_bounty(&id1).status, Status::Open);
    assert_eq!(c.client.get_bounty(&id2).status, Status::Open);
    assert_eq!(c.client.active_bounty(&REPO, &1), Some(id1));
    assert_eq!(c.bal(&c.token, &c.maintainer), maintainer_before);
    assert_eq!(c.bal(&c.token, &c.winner), 0);
    assert_eq!(c.contract_bal(&c.token), 200 * UNIT);
    let totals = c.client.get_totals(&c.token);
    assert_eq!(totals.accrued_fees, 0);
    assert_eq!(totals.released_net, 0);
    c.assert_invariant(&c.token);
}

#[test]
fn release_many_rejects_empty_batch() {
    let c = Ctx::new();
    let empty = SVec::new(&c.env);
    assert_eq!(
        c.client
            .try_release_many(&c.maintainer, &empty)
            .unwrap_err()
            .unwrap(),
        Error::InvalidBatch
    );

    let id = c.fund(1);
    let mut oversized = SVec::new(&c.env);
    for pr in 0..=MAX_RELEASE_BATCH {
        oversized.push_back(ReleaseBatchItem {
            bounty_id: id,
            winner: c.winner.clone(),
            pr_number: pr as u64,
        });
    }
    assert_eq!(
        c.client
            .try_release_many(&c.maintainer, &oversized)
            .unwrap_err()
            .unwrap(),
        Error::InvalidBatch
    );
    assert_eq!(c.client.get_bounty(&id).status, Status::Open);
}

#[test]
fn one_winner_release_split_matches_release() {
    let single = Ctx::new();
    let id = single.fund(1);
    single.client.release(&single.maintainer, &id, &single.winner, &0u64);
    let single_paid = single.bal(&single.token, &single.winner);
    let single_fees = single.contract_bal(&single.token);

    let split_ctx = Ctx::new();
    let split_id = split_ctx.fund(1);
    split_ctx.client.release_split(
        &split_ctx.maintainer,
        &split_id,
        &split(&split_ctx, &[(split_ctx.winner.clone(), 10_000)]),
    );

    assert_eq!(split_ctx.bal(&split_ctx.token, &split_ctx.winner), single_paid);
    assert_eq!(split_ctx.contract_bal(&split_ctx.token), single_fees);
    split_ctx.assert_invariant(&split_ctx.token);
}

#[test]
fn disable_relayer_requires_the_bounty_maintainer() {
    let c = Ctx::new();
    let id = c.fund(1);
    let other_maintainer = c.second_maintainer();
    assert_eq!(
        c.client
            .try_disable_relayer(&other_maintainer, &id)
            .unwrap_err()
            .unwrap(),
        Error::Unauthorized
    );
    assert!(c.client.get_bounty(&id).relayer_allowed);
}
