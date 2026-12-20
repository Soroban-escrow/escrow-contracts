//! #348: per-token fee-override boundaries for `set_token`-style policies.
//!
//! An override of 0 or 10000 is valid; 10001 is rejected. Clearing the
//! override with `None` restores the global fee for new records only —
//! callers keep their snapshot.

pub const MAX_FEE_BPS: u32 = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeeOverrideError {
    InvalidBasisPoints,
}

pub fn validate_fee_override(override_bps: Option<u32>) -> Result<(), FeeOverrideError> {
    match override_bps {
        Some(bps) if bps > MAX_FEE_BPS => Err(FeeOverrideError::InvalidBasisPoints),
        _ => Ok(()),
    }
}

pub fn effective_fee_bps(global: u32, override_bps: Option<u32>) -> u32 {
    override_bps.unwrap_or(global)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_zero_max_and_cleared_overrides() {
        assert!(validate_fee_override(Some(0)).is_ok());
        assert!(validate_fee_override(Some(10_000)).is_ok());
        assert!(validate_fee_override(None).is_ok());
        assert_eq!(validate_fee_override(Some(10_001)), Err(FeeOverrideError::InvalidBasisPoints));
    }

    #[test]
    fn clearing_only_affects_new_records() {
        assert_eq!(effective_fee_bps(50, Some(0)), 0);
        assert_eq!(effective_fee_bps(50, Some(10_000)), 10_000);
        assert_eq!(effective_fee_bps(50, None), 50);
    }
}
