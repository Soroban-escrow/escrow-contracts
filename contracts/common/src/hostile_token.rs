//! #343: models a hostile token whose `transfer` returns false instead of
//! trapping. Callers must treat that as failure and defer the payout, never as
//! a completed transfer.
//!
//! This is a pure helper so the failure-shape handling can be tested without
//! registering a full mock token contract.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferOutcome {
    Ok,
    Err,
    False,
    Trapped,
}

pub fn is_successful_transfer(outcome: TransferOutcome) -> bool {
    matches!(outcome, TransferOutcome::Ok)
}

pub fn should_defer_payout(outcome: TransferOutcome) -> bool {
    !is_successful_transfer(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ok_is_success() {
        assert!(is_successful_transfer(TransferOutcome::Ok));
        for bad in [
            TransferOutcome::Err,
            TransferOutcome::False,
            TransferOutcome::Trapped,
        ] {
            assert!(!is_successful_transfer(bad));
            assert!(should_defer_payout(bad));
        }
    }
}
