use crate::{
    errors::Error,
    fees,
    test::setup::{Ctx, UNIT},
    WinnerShare,
};
use soroban_sdk::{testutils::Address as _, Address};

#[test]
fn quote_release_matches_real_release_payout() {
    let c = Ctx::new();
    // Small amounts below: the default token floor is 1 UNIT, so lower it for dust cases.
    c.client
        .set_token(&c.admin, &c.token, &1, &(500 * UNIT), &None);

    // Test across several amounts including dust edge cases
    let amounts = [1, 2, 7, 33, 34, 100, 999, 10_000, 100 * UNIT];

    for (i, &amount) in amounts.iter().enumerate() {
        let issue = 1000 + (i as u64);
        let id = c.fund_with(issue, amount, false);

        let (quoted_net, quoted_fee) = c.client.quote_release(&id);
        let settlement = c.client.release(&c.maintainer, &id, &c.winner, &0u64);

        assert_eq!(quoted_net, settlement.net);
        assert_eq!(quoted_fee, settlement.fee);
        assert_eq!(quoted_net + quoted_fee, amount);
    }
}

#[test]
fn quote_release_split_matches_real_split_payout() {
    let c = Ctx::new();
    c.client
        .set_token(&c.admin, &c.token, &1, &(500 * UNIT), &None);
    let id = c.fund_with(1010, 37, false);
    let second = Address::generate(&c.env);
    let third = Address::generate(&c.env);
    let winners = soroban_sdk::vec![
        &c.env,
        WinnerShare {
            winner: c.winner.clone(),
            share_bps: 3_333,
        },
        WinnerShare {
            winner: second.clone(),
            share_bps: 3_333,
        },
        WinnerShare {
            winner: third.clone(),
            share_bps: 3_334,
        },
    ];

    let (quoted_fee, quoted_payouts) = c.client.quote_release_split(&id, &winners);
    assert_eq!(quoted_fee, 1);
    assert_eq!(quoted_payouts.get(0).unwrap().amount, 13);
    assert_eq!(quoted_payouts.get(1).unwrap().amount, 11);
    assert_eq!(quoted_payouts.get(2).unwrap().amount, 12);

    c.client.release_split(&c.maintainer, &id, &winners);
    for (index, winner) in [&c.winner, &second, &third].iter().enumerate() {
        assert_eq!(
            c.bal(&c.token, winner),
            quoted_payouts.get(index as u32).unwrap().amount
        );
    }
    assert_eq!(c.client.get_totals(&c.token).accrued_fees, quoted_fee);
    assert_eq!(
        c.client
            .try_quote_release_split(&id, &winners)
            .unwrap_err()
            .unwrap(),
        Error::InvalidStatus
    );
}

#[test]
fn token_balance_reports_donated_tokens() {
    let c = Ctx::new();
    let id = c.fund(1011);
    soroban_sdk::token::StellarAssetClient::new(&c.env, &c.token).set_authorized(&c.winner, &false);
    assert!(
        c.client
            .release(&c.maintainer, &id, &c.winner, &0u64)
            .deferred
    );

    let (before_balance, before_expected) = c.client.token_balance(&c.token);
    assert_eq!(before_balance, 100 * UNIT);
    assert_eq!(before_expected, 100 * UNIT);
    assert_eq!(c.client.claimable_total(&c.token), 97 * UNIT);
    assert_eq!(c.client.get_totals(&c.token).accrued_fees, 3 * UNIT);

    soroban_sdk::token::StellarAssetClient::new(&c.env, &c.token).mint(&c.client.address, &7);

    assert_eq!(
        c.client.token_balance(&c.token),
        (before_balance + 7, before_expected)
    );
    assert_eq!(c.client.get_bounty(&id).amount, 100 * UNIT);
}

#[test]
fn quote_resolve_matches_real_resolve_payout() {
    let c = Ctx::new();
    // Small amounts below: the default token floor is 1 UNIT, so lower it for dust cases.
    c.client
        .set_token(&c.admin, &c.token, &1, &(500 * UNIT), &None);

    // Amounts, splits (winner_bps), dust cases
    let cases = [
        (100 * UNIT, 5_000u32),  // 50%
        (100 * UNIT, 10_000u32), // 100%
        (100 * UNIT, 0u32),      // 0%
        (33, 3_333u32),          // Dust case 1
        (34, 3_333u32),          // Dust case 2
        (7, 5_000u32),           // Dust case 3
        (10_000, 2_500u32),      // 25%
        (10_000, 7_500u32),      // 75%
    ];

    for (i, &(amount, winner_bps)) in cases.iter().enumerate() {
        let issue = 2000 + (i as u64);
        let id = c.fund_with(issue, amount, false);
        c.client.open_dispute(&c.maintainer, &id);

        let (q_winner_net, q_fee, q_maintainer) = c.client.quote_resolve(&id, &winner_bps);

        let winner_opt = if winner_bps > 0 {
            Some(c.winner.clone())
        } else {
            None
        };
        let settlement = c.client.resolve(&c.arbiter, &id, &winner_opt, &winner_bps);

        assert_eq!(q_winner_net, settlement.winner_net);
        assert_eq!(q_fee, settlement.fee);
        assert_eq!(q_maintainer, settlement.maintainer_amount);
        assert_eq!(q_winner_net + q_fee + q_maintainer, amount);
    }
}

#[test]
fn quote_fee_pre_funding_preview() {
    let c = Ctx::new();

    for &(amount, fee_bps) in &[
        (100 * UNIT, 300u32),
        (1_000, 100u32),
        (33, 300u32),
        (34, 300u32),
        (0, 300u32),
    ] {
        let (net, fee) = c.client.quote_fee(&amount, &fee_bps);
        let expected_fee = fees::fee(amount, fee_bps).unwrap();
        let expected_net = fees::net(amount, fee_bps).unwrap();
        assert_eq!(net, expected_net);
        assert_eq!(fee, expected_fee);
        assert_eq!(net + fee, amount);
    }

    // Invalid fee exceeds MAX_FEE_BPS
    assert_eq!(
        c.client
            .try_quote_fee(&(100 * UNIT), &1_001)
            .unwrap_err()
            .unwrap(),
        Error::InvalidFee
    );

    // Negative amount rejected
    assert_eq!(
        c.client.try_quote_fee(&-1, &300).unwrap_err().unwrap(),
        Error::AmountTooSmall
    );
}

#[test]
fn quote_error_handling() {
    let c = Ctx::new();

    // Non-existent bounty returns BountyNotFound
    assert_eq!(
        c.client.try_quote_release(&999_999).unwrap_err().unwrap(),
        Error::BountyNotFound
    );
    assert_eq!(
        c.client
            .try_quote_resolve(&999_999, &5_000)
            .unwrap_err()
            .unwrap(),
        Error::BountyNotFound
    );
    assert_eq!(
        c.client
            .try_quote_release_split(&999_999, &soroban_sdk::Vec::new(&c.env))
            .unwrap_err()
            .unwrap(),
        Error::BountyNotFound
    );

    // Invalid split > 10_000 returns InvalidSplit
    let id = c.fund(3001);
    assert_eq!(
        c.client
            .try_quote_resolve(&id, &10_001)
            .unwrap_err()
            .unwrap(),
        Error::InvalidSplit
    );

    let winner = WinnerShare {
        winner: c.winner.clone(),
        share_bps: 10_000,
    };
    assert_eq!(
        c.client
            .try_quote_release_split(&id, &soroban_sdk::Vec::new(&c.env))
            .unwrap_err()
            .unwrap(),
        Error::InvalidWinners
    );
    let bad_sum = soroban_sdk::vec![
        &c.env,
        WinnerShare {
            winner: c.winner.clone(),
            share_bps: 9_999,
        }
    ];
    assert_eq!(
        c.client
            .try_quote_release_split(&id, &bad_sum)
            .unwrap_err()
            .unwrap(),
        Error::InvalidSplit
    );
    let self_payout = soroban_sdk::vec![
        &c.env,
        WinnerShare {
            winner: c.maintainer.clone(),
            share_bps: 10_000,
        }
    ];
    assert_eq!(
        c.client
            .try_quote_release_split(&id, &self_payout)
            .unwrap_err()
            .unwrap(),
        Error::SelfPayout
    );
    let duplicate = soroban_sdk::vec![&c.env, winner.clone(), winner];
    assert_eq!(
        c.client
            .try_quote_release_split(&id, &duplicate)
            .unwrap_err()
            .unwrap(),
        Error::InvalidWinners
    );
}
