use std::{vec, vec::Vec};

use proptest::prelude::*;
use soroban_sdk::{testutils::Address as _, token::StellarAssetClient, Address};

use super::setup::*;
use crate::Status;

#[derive(Debug, Clone)]
enum Op {
    Fund {
        issue: u64,
        units: i128,
        tok: bool,
        relayer: bool,
    },
    Release {
        pick: usize,
        by_relayer: bool,
    },
    Refund {
        pick: usize,
    },
    Dispute {
        pick: usize,
    },
    Resolve {
        pick: usize,
        bps: u32,
    },
    ResolveDeferred {
        pick: usize,
        bps: u32,
    },
    Wait {
        days: u64,
    },
    WithdrawFees {
        tok: bool,
        by_admin: bool,
    },
}

#[test]
fn terminal_status_classification() {
    assert!(!Status::Open.is_terminal());
    assert!(!Status::Disputed.is_terminal());
    assert!(Status::Released.is_terminal());
    assert!(Status::Refunded.is_terminal());
    assert!(Status::Resolved.is_terminal());
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (1u64..6, 1i128..400, any::<bool>(), any::<bool>()).prop_map(
            |(issue, units, tok, relayer)| Op::Fund {
                issue,
                units,
                tok,
                relayer
            }
        ),
        (0usize..8, any::<bool>()).prop_map(|(pick, by_relayer)| Op::Release { pick, by_relayer }),
        (0usize..8).prop_map(|pick| Op::Refund { pick }),
        (0usize..8).prop_map(|pick| Op::Dispute { pick }),
        (0usize..8, 0u32..=10_000).prop_map(|(pick, bps)| Op::Resolve { pick, bps }),
        (0usize..8, 1u32..=10_000).prop_map(|(pick, bps)| Op::ResolveDeferred { pick, bps }),
        (0u64..40).prop_map(|days| Op::Wait { days }),
        (any::<bool>(), any::<bool>())
            .prop_map(|(tok, by_admin)| Op::WithdrawFees { tok, by_admin }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]
    #[test]
    fn funds_invariant_holds(ops in prop::collection::vec(op(), 1..40)) {
        let c = Ctx::new();
        let mut ids: Vec<u64> = vec![];
        let winner2 = Address::generate(&c.env);
        let mut total_supply = 0;
        let tokens = [c.token.clone(), c.token2.clone()];
        let everyone = [&c.maintainer, &c.winner, &winner2, &c.treasury, &c.client.address];
        let supply = |c: &Ctx| -> i128 {
            tokens.iter().map(|t| everyone.iter().map(|a| c.bal(t, a)).sum::<i128>()).sum()
        };
        total_supply += supply(&c);
        for o in ops {
            match o {
                Op::Fund { issue, units, tok, relayer } => {
                    let t = if tok { &c.token } else { &c.token2 };
                    if let Ok(Ok(id)) = c.client.try_fund_bounty(&crate::FundBountyParams {
                        maintainer: c.maintainer.clone(),
                        repo_id: REPO,
                        issue,
                        token: (*t).clone(),
                        amount: units * UNIT,
                        deadline: c.now() + 7 * DAY,
                        relayer_allowed: relayer,
                    }) {
                        ids.push(id);
                    }
                }
                Op::Release { pick, by_relayer } if !ids.is_empty() => {
                    let id = ids[pick % ids.len()];
                    let who = if by_relayer { &c.relayer } else { &c.maintainer };
                    let _ = c.client.try_release(who, &id, &winner2, &0u64);
                }
                Op::Refund { pick } if !ids.is_empty() => {
                    let _ = c.client.try_refund(&c.maintainer, &ids[pick % ids.len()]);
                }
                Op::Dispute { pick } if !ids.is_empty() => {
                    let _ = c.client.try_open_dispute(&c.arbiter, &ids[pick % ids.len()]);
                }
                Op::Resolve { pick, bps } if !ids.is_empty() => {
                    let w = if bps > 0 { Some(c.winner.clone()) } else { None };
                    let _ = c.client.try_resolve(&c.arbiter, &ids[pick % ids.len()], &w, &bps);
                }
                Op::ResolveDeferred { pick, bps } if !ids.is_empty() => {
                    let id = ids[pick % ids.len()];
                    let bounty = c.client.get_bounty(&id);
                    let token_client = StellarAssetClient::new(&c.env, &bounty.token);
                    // Force the winner transfer to fail so `resolve` defers the share to `claim`.
                    token_client.set_authorized(&c.winner, &false);
                    let resolved = c.client.try_resolve(
                        &c.arbiter,
                        &id,
                        &Some(c.winner.clone()),
                        &bps,
                    );
                    token_client.set_authorized(&c.winner, &true);
                    if let Ok(Ok(settlement)) = resolved {
                        prop_assert!(settlement.winner_deferred);
                        let t = c.client.get_totals(&bounty.token);
                        // While deferred, the winner's share sits in claimable_total, not held.
                        prop_assert_eq!(
                            t.held + c.client.claimable_total(&bounty.token) + t.accrued_fees,
                            c.contract_bal(&bounty.token)
                        );
                        c.client.claim(&c.winner, &id);
                        let t = c.client.get_totals(&bounty.token);
                        prop_assert_eq!(
                            t.funded,
                            t.released_net + t.fees + t.refunded + t.held
                        );
                        prop_assert_eq!(
                            t.held + c.client.claimable_total(&bounty.token) + t.accrued_fees,
                            c.contract_bal(&bounty.token)
                        );
                    }
                }
                Op::Wait { days } => c.set_time(c.now() + days * DAY),
                Op::WithdrawFees { tok, by_admin } => {
                    let t = if tok { &c.token } else { &c.token2 };
                    let who = if by_admin { &c.admin } else { &c.treasury };
                    let _ = c.client.try_withdraw_fees(who, t);
                }
                _ => {}
            }
            c.assert_invariant(&c.token);
            c.assert_invariant(&c.token2);
            prop_assert_eq!(supply(&c), total_supply);
            // issue lock is held exactly while a bounty is Open/Disputed
            for id in &ids {
                let b = c.client.get_bounty(id);
                let live = !b.status.is_terminal();
                if live {
                    prop_assert_eq!(c.client.active_bounty(&b.repo_id, &b.issue), Some(*id));
                }
            }
        }
    }
}
