use proptest::prelude::*;
use soroban_sdk::{
    testutils::{Address as _, Events as _, MockAuth, MockAuthInvoke},
    token::StellarAssetClient,
    Address, BytesN, Event, IntoVal,
};

use super::setup::*;
use crate::{events::EvidenceRecorded, Error, Status};

#[test]
fn admin_cannot_open_dispute_or_resolve() {
    // #82: admin power is config/upgrade only; mock a real, specifically-
    // addressed admin signature (not `mock_all_auths`' blanket pass) to prove
    // rejection is the maintainer/arbiter check, not a missing signature.
    let c = Ctx::new();
    let id = c.fund(1);
    c.env.mock_auths(&[MockAuth {
        address: &c.admin,
        invoke: &MockAuthInvoke {
            contract: &c.client.address,
            fn_name: "open_dispute",
            args: (c.admin.clone(), id).into_val(&c.env),
            sub_invokes: &[],
        },
    }]);
    assert_eq!(
        c.client
            .try_open_dispute(&c.admin, &id)
            .unwrap_err()
            .unwrap(),
        Error::Unauthorized
    );

    c.env.mock_all_auths();
    let disputed_id = c.fund(2);
    c.client.open_dispute(&c.arbiter, &disputed_id);
    c.env.mock_auths(&[MockAuth {
        address: &c.admin,
        invoke: &MockAuthInvoke {
            contract: &c.client.address,
            fn_name: "resolve",
            args: (
                c.admin.clone(),
                disputed_id,
                Some(c.winner.clone()),
                10_000u32,
            )
                .into_val(&c.env),
            sub_invokes: &[],
        },
    }]);
    assert_eq!(
        c.client
            .try_resolve(&c.admin, &disputed_id, &Some(c.winner.clone()), &10_000)
            .unwrap_err()
            .unwrap(),
        Error::Unauthorized
    );
}

#[test]
fn set_arbiter_rotation_moves_dispute_power_mid_dispute() {
    // #84: a dispute opened under one arbiter must be resolvable only by the
    // arbiter configured at resolve time, not whoever was arbiter when the
    // dispute was opened.
    let c = Ctx::new();
    let id = disputed(&c); // opened by the original arbiter
    let new_arbiter = Address::generate(&c.env);
    c.client.set_arbiter(&c.admin, &new_arbiter);

    assert_eq!(
        c.client
            .try_resolve(&c.arbiter, &id, &Some(c.winner.clone()), &10_000)
            .unwrap_err()
            .unwrap(),
        Error::Unauthorized
    );

    c.client
        .resolve(&new_arbiter, &id, &Some(c.winner.clone()), &10_000);
    assert_eq!(c.client.get_bounty(&id).status, Status::Resolved);
}

#[test]
fn maintainer_and_arbiter_can_open() {
    let c = Ctx::new();
    let a = c.fund(1);
    let b = c.fund(2);
    c.client.open_dispute(&c.maintainer, &a);
    c.client.open_dispute(&c.arbiter, &b);
    assert_eq!(c.client.get_bounty(&a).status, Status::Disputed);
    assert_eq!(c.client.get_bounty(&b).status, Status::Disputed);
}

#[test]
fn get_dispute_returns_record_and_expiry_for_open_and_expired_disputes() {
    let c = Ctx::new();
    let id = c.fund(1);
    assert_eq!(c.client.get_dispute(&id), None);

    let opened_at = c.now();
    let timeout = c.client.get_dispute_timeout();
    c.client.open_dispute(&c.arbiter, &id);
    let dispute = c.client.get_dispute(&id).unwrap();
    assert_eq!(dispute.0.opened_at, opened_at);
    assert_eq!(dispute.1, opened_at + timeout);

    c.set_time(dispute.1);
    c.client.expire_dispute(&c.maintainer, &id);
    assert_eq!(c.client.get_dispute(&id), Some(dispute));
}

#[test]
fn get_dispute_reports_expiry_overflow() {
    let c = Ctx::new();
    let id = disputed(&c);
    c.client.set_dispute_timeout(&c.admin, &u64::MAX);

    assert_eq!(
        c.client.try_get_dispute(&id).unwrap_err().unwrap(),
        Error::Overflow
    );
}

#[test]
fn random_cannot_open() {
    let c = Ctx::new();
    let id = c.fund(1);
    let r = c.client.try_open_dispute(&Address::generate(&c.env), &id);
    assert_eq!(r.unwrap_err().unwrap(), Error::Unauthorized);
}

#[test]
fn cannot_open_twice_or_after_close() {
    let c = Ctx::new();
    let id = c.fund(1);
    c.client.open_dispute(&c.maintainer, &id);
    assert_eq!(
        c.client
            .try_open_dispute(&c.maintainer, &id)
            .unwrap_err()
            .unwrap(),
        Error::InvalidStatus
    );
    let id2 = c.fund(2);
    c.client.release(&c.maintainer, &id2, &c.winner, &0u64);
    assert_eq!(
        c.client
            .try_open_dispute(&c.maintainer, &id2)
            .unwrap_err()
            .unwrap(),
        Error::InvalidStatus
    );
}

fn disputed(c: &Ctx) -> u64 {
    let id = c.fund(1);
    c.client.open_dispute(&c.arbiter, &id);
    id
}

#[test]
fn resolve_full_to_winner() {
    let c = Ctx::new();
    let id = disputed(&c);
    let m0 = c.bal(&c.token, &c.maintainer);
    c.client
        .resolve(&c.arbiter, &id, &Some(c.winner.clone()), &10_000);
    assert_eq!(c.bal(&c.token, &c.winner), 97 * UNIT);
    assert_eq!(c.bal(&c.token, &c.treasury), 0);
    assert_eq!(c.client.get_totals(&c.token).accrued_fees, 3 * UNIT);
    c.client.withdraw_fees(&c.treasury, &c.token);
    assert_eq!(c.bal(&c.token, &c.treasury), 3 * UNIT);
    assert_eq!(c.bal(&c.token, &c.maintainer), m0);
    assert_eq!(c.client.get_bounty(&id).status, Status::Resolved);
    assert_eq!(c.client.active_bounty(&REPO, &1), None);
    c.assert_invariant(&c.token);
}

#[test]
fn resolve_defers_failed_winner_transfer_until_claim() {
    let c = Ctx::new();
    let id = disputed(&c);
    StellarAssetClient::new(&c.env, &c.token).set_authorized(&c.winner, &false);

    let settlement = c
        .client
        .resolve(&c.arbiter, &id, &Some(c.winner.clone()), &10_000);

    assert!(settlement.winner_deferred);
    assert_eq!(settlement.winner_net, 97 * UNIT);
    assert_eq!(
        c.client.get_claim(&id),
        Some(crate::ClaimRecord {
            winner: c.winner.clone(),
            net: 97 * UNIT,
            claimed: false,
        })
    );
    assert_eq!(c.client.claimable_total(&c.token), 97 * UNIT);
    let totals = c.client.get_totals(&c.token);
    assert_eq!(totals.funded, 100 * UNIT);
    assert_eq!(totals.released_net, 0);
    assert_eq!(totals.fees, 3 * UNIT);
    assert_eq!(totals.accrued_fees, 3 * UNIT);
    assert_eq!(totals.refunded, 0);
    assert_eq!(totals.held, 0);
    assert_eq!(c.contract_bal(&c.token), 100 * UNIT);
    assert_eq!(
        c.contract_bal(&c.token),
        c.client.claimable_total(&c.token) + totals.accrued_fees
    );

    StellarAssetClient::new(&c.env, &c.token).set_authorized(&c.winner, &true);
    c.client.claim(&c.winner, &id);

    assert_eq!(c.bal(&c.token, &c.winner), 97 * UNIT);
    assert_eq!(
        c.client.get_claim(&id),
        Some(crate::ClaimRecord {
            winner: c.winner.clone(),
            net: 97 * UNIT,
            claimed: true,
        })
    );
    assert_eq!(c.client.claimable_total(&c.token), 0);
    let totals = c.client.get_totals(&c.token);
    assert_eq!(totals.funded, 100 * UNIT);
    assert_eq!(totals.released_net, 97 * UNIT);
    assert_eq!(totals.fees, 3 * UNIT);
    assert_eq!(totals.accrued_fees, 3 * UNIT);
    assert_eq!(totals.refunded, 0);
    assert_eq!(totals.held, 0);
    assert_eq!(c.contract_bal(&c.token), 3 * UNIT);
    c.assert_invariant(&c.token);
}

#[test]
fn resolve_split_70_30() {
    let c = Ctx::new();
    let id = disputed(&c);
    let m0 = c.bal(&c.token, &c.maintainer);
    c.client
        .resolve(&c.arbiter, &id, &Some(c.winner.clone()), &7_000);
    // portion 70, fee 3% of 70 = 2.1, winner 67.9, maintainer 30
    assert_eq!(c.bal(&c.token, &c.winner), 679 * UNIT / 10);
    assert_eq!(c.bal(&c.token, &c.treasury), 0);
    assert_eq!(c.client.get_totals(&c.token).accrued_fees, 21 * UNIT / 10);
    c.client.withdraw_fees(&c.treasury, &c.token);
    assert_eq!(c.bal(&c.token, &c.treasury), 21 * UNIT / 10);
    assert_eq!(c.bal(&c.token, &c.maintainer), m0 + 30 * UNIT);
    c.assert_invariant(&c.token);
}

#[test]
fn resolve_zero_returns_all_to_maintainer() {
    let c = Ctx::new();
    let id = disputed(&c);
    let m0 = c.bal(&c.token, &c.maintainer);
    c.client.resolve(&c.arbiter, &id, &None, &0);
    assert_eq!(c.bal(&c.token, &c.maintainer), m0 + 100 * UNIT);
    assert_eq!(c.bal(&c.token, &c.treasury), 0);
    assert_eq!(c.client.get_bounty(&id).winner, None);
    c.assert_invariant(&c.token);
}

#[test]
fn resolve_half_with_zero_fee_and_dust() {
    let c = Ctx::new();
    let id = c.fund_with(1, 3 * UNIT + 1, true);
    c.client.open_dispute(&c.arbiter, &id);
    c.client
        .resolve(&c.arbiter, &id, &Some(c.winner.clone()), &5_000);
    c.assert_invariant(&c.token);
}

#[test]
fn resolve_winner_is_maintainer_rejected() {
    let c = Ctx::new();
    let id = disputed(&c);
    let r = c
        .client
        .try_resolve(&c.arbiter, &id, &Some(c.maintainer.clone()), &5_000);
    assert_eq!(r.unwrap_err().unwrap(), Error::SelfPayout);
}

#[test]
fn resolve_requires_winner_when_bps_positive_and_valid_bps() {
    let c = Ctx::new();
    let id = disputed(&c);
    assert_eq!(
        c.client
            .try_resolve(&c.arbiter, &id, &None, &1)
            .unwrap_err()
            .unwrap(),
        Error::InvalidSplit
    );
    let w = Some(c.winner.clone());
    assert_eq!(
        c.client
            .try_resolve(&c.arbiter, &id, &w, &10_001)
            .unwrap_err()
            .unwrap(),
        Error::InvalidSplit
    );
}

#[test]
fn resolve_by_non_arbiter_rejected() {
    let c = Ctx::new();
    let id = disputed(&c);
    for who in [c.maintainer.clone(), c.admin.clone(), c.relayer.clone()] {
        let r = c
            .client
            .try_resolve(&who, &id, &Some(c.winner.clone()), &5_000);
        assert_eq!(r.unwrap_err().unwrap(), Error::Unauthorized);
    }
}

#[test]
fn resolve_requires_disputed_status() {
    let c = Ctx::new();
    let id = c.fund(1);
    let r = c
        .client
        .try_resolve(&c.arbiter, &id, &Some(c.winner.clone()), &5_000);
    assert_eq!(r.unwrap_err().unwrap(), Error::InvalidStatus);
}

#[test]
fn resolve_works_while_paused() {
    let c = Ctx::new();
    let id = disputed(&c);
    c.client.pause(&c.admin);
    c.client
        .resolve(&c.arbiter, &id, &Some(c.winner.clone()), &5_000);
}

#[test]
fn open_dispute_works_while_paused() {
    let c = Ctx::new();
    let id = c.fund(1);
    c.client.pause(&c.admin);
    c.client.open_dispute(&c.maintainer, &id);
    assert_eq!(c.client.get_bounty(&id).status, Status::Disputed);
}

#[test]
fn resolve_twice_rejected() {
    let c = Ctx::new();
    let id = disputed(&c);
    c.client.resolve(&c.arbiter, &id, &None, &0);
    let r = c.client.try_resolve(&c.arbiter, &id, &None, &0);
    assert_eq!(r.unwrap_err().unwrap(), Error::InvalidStatus);
}

#[test]
fn resolve_winner_is_contract_rejected() {
    let c = Ctx::new();
    let id = disputed(&c);
    let r = c
        .client
        .try_resolve(&c.arbiter, &id, &Some(c.client.address.clone()), &5_000);
    assert_eq!(r.unwrap_err().unwrap(), Error::SelfPayout);
}

#[test]
fn resolve_rejects_the_arbiter_as_winner() {
    let c = Ctx::new();
    let id = disputed(&c);
    let r = c
        .client
        .try_resolve(&c.arbiter, &id, &Some(c.arbiter.clone()), &5_000);
    assert_eq!(r.unwrap_err().unwrap(), Error::ConflictOfInterest);
    assert_eq!(c.client.get_bounty(&id).status, Status::Disputed);
}

#[test]
fn resolve_rejects_the_treasury_as_winner() {
    let c = Ctx::new();
    let id = disputed(&c);
    let r = c
        .client
        .try_resolve(&c.arbiter, &id, &Some(c.treasury.clone()), &5_000);
    assert_eq!(r.unwrap_err().unwrap(), Error::ConflictOfInterest);
    assert_eq!(c.client.get_bounty(&id).status, Status::Disputed);
}

#[test]
fn resolve_with_evidence_pays_out_and_records_the_hash() {
    let c = Ctx::new();
    let id = disputed(&c);
    let hash = BytesN::from_array(&c.env, &[7u8; 32]);
    c.client
        .resolve_with_evidence(&c.arbiter, &id, &Some(c.winner.clone()), &10_000, &hash);
    // Events of the last invocation: the evidence record comes last.
    let all = c.env.events().all();
    let events = all.events();
    assert_eq!(c.client.get_bounty(&id).status, Status::Resolved);
    let expected = EvidenceRecorded {
        id,
        arbiter: c.arbiter.clone(),
        evidence_hash: hash.clone(),
    };
    assert_eq!(
        events.last().unwrap(),
        &expected.to_xdr(&c.env, &c.client.address)
    );
}

#[test]
fn resolve_with_evidence_still_rejects_the_arbiter_as_winner() {
    let c = Ctx::new();
    let id = disputed(&c);
    let hash = BytesN::from_array(&c.env, &[7u8; 32]);
    let r = c.client.try_resolve_with_evidence(
        &c.arbiter,
        &id,
        &Some(c.arbiter.clone()),
        &5_000,
        &hash,
    );
    assert_eq!(r.unwrap_err().unwrap(), Error::ConflictOfInterest);
}

// ── Fee extremes and remove_token during a dispute (#107, #108) ──────────────

#[test]
fn resolve_at_max_fee_with_even_split_is_exact() {
    let c = Ctx::new();
    c.raise_fee(crate::fees::MAX_FEE_BPS);
    let id = disputed(&c);
    let maintainer_before = c.bal(&c.token, &c.maintainer);

    let settlement = c
        .client
        .resolve(&c.arbiter, &id, &Some(c.winner.clone()), &5_000);

    // Fee comes off the winner's half only: 50 UNIT portion, 10% fee.
    assert_eq!(settlement.winner_net, 45 * UNIT);
    assert_eq!(settlement.fee, 5 * UNIT);
    assert_eq!(settlement.maintainer_amount, 50 * UNIT);
    assert_eq!(c.bal(&c.token, &c.winner), 45 * UNIT);
    assert_eq!(
        c.bal(&c.token, &c.maintainer),
        maintainer_before + 50 * UNIT
    );
    assert_eq!(c.client.get_totals(&c.token).accrued_fees, 5 * UNIT);
    c.assert_invariant(&c.token);
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 32,
        ..ProptestConfig::default()
    })]

    #[test]
    fn resolve_conserves_bounty_amount(
        amount in 1i128..=(500 * UNIT),
        winner_bps in 0u32..=10_000,
        fee_bps in 0u32..=crate::fees::MAX_FEE_BPS,
    ) {
        let c = CtxBuilder::new()
            .fee_bps(fee_bps)
            .limits(1, 500 * UNIT)
            .build();
        let bounty_id = c.fund_with(1, amount, true);
        c.client.open_dispute(&c.arbiter, &bounty_id);

        let settlement = c.client.resolve(
            &c.arbiter,
            &bounty_id,
            &Some(c.winner.clone()),
            &winner_bps,
        );

        let winner_portion = crate::fees::portion(amount, winner_bps).unwrap();
        let expected_fee = crate::fees::fee(winner_portion, fee_bps).unwrap();
        prop_assert!(settlement.winner_net >= 0);
        prop_assert!(settlement.fee >= 0);
        prop_assert!(settlement.maintainer_amount >= 0);
        prop_assert_eq!(settlement.winner_net, winner_portion - expected_fee);
        prop_assert_eq!(settlement.fee, expected_fee);
        prop_assert_eq!(settlement.maintainer_amount, amount - winner_portion);
        prop_assert_eq!(
            settlement.winner_net + settlement.fee + settlement.maintainer_amount,
            amount,
        );
    }
}

// ── remove_token during a dispute (#108) ─────────────────────────────────────

#[test]
fn remove_token_during_dispute_does_not_block_resolve() {
    let c = Ctx::new();
    let id = disputed(&c);

    c.client.remove_token(&c.admin, &c.token);
    assert!(c.client.get_token(&c.token).is_none());

    let settlement = c
        .client
        .resolve(&c.arbiter, &id, &Some(c.winner.clone()), &10_000);

    assert_eq!(settlement.winner_net, 97 * UNIT);
    assert_eq!(settlement.fee, 3 * UNIT);
    assert_eq!(settlement.maintainer_amount, 0);
    assert_eq!(c.bal(&c.token, &c.winner), 97 * UNIT);
    assert_eq!(c.client.get_totals(&c.token).accrued_fees, 3 * UNIT);
    c.assert_invariant(&c.token);
}

#[test]
fn remove_token_during_dispute_refund_path_returns_funds() {
    let c = Ctx::new();
    let maintainer_start = c.bal(&c.token, &c.maintainer);
    let id = disputed(&c);

    c.client.remove_token(&c.admin, &c.token);

    // The dispute expires back to Open, then the bounty is refunded after deadline + grace.
    c.set_time(c.now() + c.client.get_dispute_timeout());
    c.client.expire_dispute(&c.maintainer, &id);
    c.set_time(c.client.get_bounty(&id).deadline + GRACE);

    let settlement = c.client.refund(&c.maintainer, &id);

    assert_eq!(settlement.amount, 100 * UNIT);
    assert_eq!(c.bal(&c.token, &c.maintainer), maintainer_start);
    assert_eq!(c.contract_bal(&c.token), 0);
    c.assert_invariant(&c.token);
}

#[test]
fn expire_dispute_before_timeout_and_reopen_rejected() {
    let c = Ctx::new();
    let id = disputed(&c);
    let timeout = c.client.get_dispute_timeout();
    c.set_time(c.now() + timeout - 1);
    let r = c.client.try_expire_dispute(&c.maintainer, &id);
    assert_eq!(r.unwrap_err().unwrap(), Error::DisputeNotExpired);

    c.set_time(c.now() + 1);
    c.client.expire_dispute(&c.maintainer, &id);
    assert_eq!(c.client.get_bounty(&id).status, Status::Open);

    let r2 = c.client.try_open_dispute(&c.maintainer, &id);
    assert_eq!(r2.unwrap_err().unwrap(), Error::DisputeAlreadyUsed);
}

#[test]
fn expire_dispute_extends_deadline_by_time_disputed() {
    let c = Ctx::new();
    let id = disputed(&c);
    let deadline = c.client.get_bounty(&id).deadline;
    let timeout = c.client.get_dispute_timeout();
    c.set_time(c.now() + timeout);
    c.client.expire_dispute(&c.maintainer, &id);
    // Disputed for exactly `timeout` seconds, so the deadline moves out by that much.
    assert_eq!(c.client.get_bounty(&id).deadline, deadline + timeout);
}

#[test]
fn expire_dispute_opened_after_deadline_gets_time_back() {
    let c = Ctx::new();
    let id = c.fund(1);
    let deadline = c.client.get_bounty(&id).deadline;
    let timeout = c.client.get_dispute_timeout();
    c.set_time(deadline + 1);
    c.client.open_dispute(&c.arbiter, &id);
    c.set_time(c.now() + timeout);
    c.client.expire_dispute(&c.maintainer, &id);
    assert_eq!(c.client.get_bounty(&id).status, Status::Open);
    assert_eq!(c.client.get_bounty(&id).deadline, deadline + timeout);
}

#[test]
fn dispute_opened_after_refund_window_blocks_refund_and_resolves() {
    let c = Ctx::new();
    let id = c.fund(1);

    // Advance past deadline + grace so the refund window is already open.
    c.set_time(c.client.refundable_at(&id) + 1);
    c.client.open_dispute(&c.arbiter, &id);
    assert_eq!(c.client.get_bounty(&id).status, Status::Disputed);

    let r = c.client.try_refund(&c.maintainer, &id);
    assert_eq!(r.unwrap_err().unwrap(), Error::InvalidStatus);

    let settlement = c
        .client
        .resolve(&c.arbiter, &id, &Some(c.winner.clone()), &10_000);
    assert_eq!(settlement.winner_net, 97 * UNIT);
    assert_eq!(settlement.fee, 3 * UNIT);
    assert_eq!(c.bal(&c.token, &c.winner), 97 * UNIT);
    assert_eq!(c.client.get_totals(&c.token).accrued_fees, 3 * UNIT);
    assert_eq!(c.client.get_bounty(&id).status, Status::Resolved);
    assert_eq!(c.client.active_bounty(&REPO, &1), None);
    c.assert_invariant(&c.token);
}

#[test]
fn set_dispute_timeout_rejects_zero() {
    let c = Ctx::new();
    assert_eq!(
        c.client
            .try_set_dispute_timeout(&c.admin, &0)
            .unwrap_err()
            .unwrap(),
        Error::InvalidTimeout
    );
}

// ── set_dispute_timeout applies to disputes already open (#291) ─────────────

/// `expire_dispute` reads the live timeout, not a snapshot. Changing the
/// timeout therefore moves the expiry of disputes that are already open, in
/// both directions. This is intended: see "Dispute timeout" in docs/CONTRACT.md.
#[test]
fn set_dispute_timeout_moves_expiry_of_open_disputes() {
    let c = Ctx::new();
    let opened_at = c.now();
    let shortened = disputed(&c);
    let lengthened = c.fund(2);
    c.client.open_dispute(&c.arbiter, &lengthened);
    let old = c.client.get_dispute_timeout();

    // Shorten: the open dispute expires early, at opened_at + new timeout.
    c.client.set_dispute_timeout(&c.admin, &DAY);
    c.set_time(opened_at + DAY - 1);
    assert_eq!(
        c.client
            .try_expire_dispute(&c.maintainer, &shortened)
            .unwrap_err()
            .unwrap(),
        Error::DisputeNotExpired
    );
    c.set_time(opened_at + DAY);
    c.client.expire_dispute(&c.maintainer, &shortened);
    assert_eq!(c.client.get_bounty(&shortened).status, Status::Open);

    // Lengthen: the old expiry time no longer suffices.
    c.client.set_dispute_timeout(&c.admin, &(old * 2));
    c.set_time(opened_at + old);
    assert_eq!(
        c.client
            .try_expire_dispute(&c.maintainer, &lengthened)
            .unwrap_err()
            .unwrap(),
        Error::DisputeNotExpired
    );
    c.set_time(opened_at + old * 2);
    c.client.expire_dispute(&c.maintainer, &lengthened);
    assert_eq!(c.client.get_bounty(&lengthened).status, Status::Open);
}

// ── expire_dispute boundary (#290) ───────────────────────────────────────────

/// Opens a dispute and checks that `expire_dispute` fails one second before
/// `opened_at + timeout` and succeeds at exactly that second.
fn assert_expiry_boundary(c: &Ctx, timeout: u64) {
    let opened_at = c.now();
    let id = disputed(c);

    c.set_time(opened_at + timeout - 1);
    let early = c.client.try_expire_dispute(&c.maintainer, &id);
    assert_eq!(early.unwrap_err().unwrap(), Error::DisputeNotExpired);
    assert_eq!(c.client.get_bounty(&id).status, Status::Disputed);

    c.set_time(opened_at + timeout);
    c.client.expire_dispute(&c.maintainer, &id);
    assert_eq!(c.client.get_bounty(&id).status, Status::Open);
}

#[test]
fn expire_dispute_boundary_with_default_timeout() {
    let c = Ctx::new();
    assert_expiry_boundary(&c, c.client.get_dispute_timeout());
}

#[test]
fn expire_dispute_boundary_with_custom_timeout() {
    let c = Ctx::new();
    let custom = 5 * DAY + 7;
    assert_ne!(custom, c.client.get_dispute_timeout());
    c.client.set_dispute_timeout(&c.admin, &custom);
    assert_expiry_boundary(&c, custom);
}
