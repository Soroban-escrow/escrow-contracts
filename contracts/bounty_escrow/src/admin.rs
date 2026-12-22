//! Admin setters, roles, pause, fee treasury and upgrades.
//!
//! Bodies of the entry points in lib.rs; the contract surface stays in lib.rs.

use super::*;

pub(crate) fn init(env: Env, params: InitParams) -> Result<(), Error> {
    let InitParams {
        admin,
        relayer,
        arbiter,
        treasury,
        fee_bps,
        grace_secs,
        min_duration_secs,
        max_duration_secs,
    } = params;
    admin.require_auth();
    if storage::has_config(&env) {
        return Err(Error::AlreadyInitialized);
    }
    if fee_bps > fees::MAX_FEE_BPS {
        return Err(Error::InvalidFee);
    }
    if min_duration_secs == 0 || min_duration_secs > max_duration_secs {
        return Err(Error::InvalidDeadline);
    }
    let event = events::Initialized {
        admin: admin.clone(),
        relayer: relayer.clone(),
        arbiter: arbiter.clone(),
        treasury: treasury.clone(),
        fee_bps,
        grace_secs,
        min_duration_secs,
        max_duration_secs,
        paused: false,
    };
    storage::set_config(
        &env,
        &Config {
            admin,
            relayer,
            arbiter,
            treasury,
            fee_bps,
            grace_secs,
            min_duration_secs,
            max_duration_secs,
            paused: false,
            guardian: None,
        },
    );
    event.publish(&env);
    Ok(())
}

pub(crate) fn set_token(
    env: Env,
    admin: Address,
    token: Address,
    min: i128,
    max: i128,
    fee_bps: Option<u32>,
) -> Result<(), Error> {
    require_admin(&env, &admin)?;
    if let Some(f) = fee_bps {
        if f > fees::MAX_FEE_BPS {
            return Err(Error::InvalidFee);
        }
    }
    if min <= 0 {
        return Err(Error::InvalidLimits);
    }
    if max < min {
        return Err(Error::InvalidLimits);
    }
    storage::set_token(
        &env,
        &token,
        &TokenLimits {
            min_amount: min,
            max_amount: max,
            fee_bps,
        },
    );
    events::TokenSet {
        token,
        min,
        max,
        fee_bps,
    }
    .publish(&env);
    Ok(())
}

pub(crate) fn remove_token(env: Env, admin: Address, token: Address) -> Result<(), Error> {
    require_admin(&env, &admin)?;
    if storage::get_token(&env, &token).is_none() {
        return Err(Error::TokenNotAllowed);
    }
    storage::remove_token(&env, &token);
    events::TokenRemoved { token }.publish(&env);
    Ok(())
}

pub(crate) fn set_fee(env: Env, admin: Address, fee_bps: u32) -> Result<(), Error> {
    let mut c = require_admin(&env, &admin)?;
    if fee_bps > fees::MAX_FEE_BPS {
        return Err(Error::InvalidFee);
    }
    let old_fee_bps = c.fee_bps;
    if fee_bps.abs_diff(old_fee_bps) > fees::MAX_FEE_STEP_BPS {
        return Err(Error::InvalidFee);
    }
    c.fee_bps = fee_bps;
    storage::set_config(&env, &c);
    config_changed(
        &env,
        symbol_short!("fee"),
        events::ConfigValue::FeeBps(old_fee_bps),
        events::ConfigValue::FeeBps(fee_bps),
    );
    Ok(())
}

#[derive(Clone, Copy)]
enum Role {
    Relayer,
    Arbiter,
    Treasury,
}

/// Single authorization, storage write and event path for role changes.
fn set_role(env: Env, admin: Address, next: Address, role: Role) -> Result<(), Error> {
    let mut config = require_admin(&env, &admin)?;
    let (field, old_role) = match role {
        Role::Relayer => {
            let old = config.relayer.clone();
            config.relayer = next.clone();
            (symbol_short!("relayer"), old)
        }
        Role::Arbiter => {
            let old = config.arbiter.clone();
            config.arbiter = next.clone();
            (symbol_short!("arbiter"), old)
        }
        Role::Treasury => {
            let old = config.treasury.clone();
            config.treasury = next.clone();
            (symbol_short!("treasury"), old)
        }
    };
    storage::set_config(&env, &config);
    config_changed(
        &env,
        field,
        events::ConfigValue::Role(old_role),
        events::ConfigValue::Role(next),
    );
    Ok(())
}

pub(crate) fn set_relayer(env: Env, admin: Address, relayer: Address) -> Result<(), Error> {
    set_role(env.clone(), admin, relayer.clone(), Role::Relayer)?;
    // #69: an address promoted to primary is no longer listed twice.
    let mut extra = storage::get_extra_relayers(&env);
    if let Some(i) = extra.first_index_of(&relayer) {
        extra.remove(i);
        storage::set_extra_relayers(&env, &extra);
    }
    Ok(())
}

pub(crate) fn add_relayer(env: Env, admin: Address, relayer: Address) -> Result<(), Error> {
    let config = require_admin(&env, &admin)?;
    let mut extra = storage::get_extra_relayers(&env);
    if relayer == config.relayer || extra.contains(&relayer) {
        return Err(Error::RelayerAlreadyListed);
    }
    if extra.len().saturating_add(1) >= MAX_RELAYERS {
        return Err(Error::TooManyRelayers);
    }
    extra.push_back(relayer.clone());
    storage::set_extra_relayers(&env, &extra);
    events::ConfigChanged {
        field: symbol_short!("relay_add"),
        old_value: None,
        new_value: Some(events::ConfigValue::Role(relayer)),
    }
    .publish(&env);
    Ok(())
}

pub(crate) fn remove_relayer(env: Env, admin: Address, relayer: Address) -> Result<(), Error> {
    let mut config = require_admin(&env, &admin)?;
    let mut extra = storage::get_extra_relayers(&env);
    if let Some(i) = extra.first_index_of(&relayer) {
        extra.remove(i);
    } else if relayer == config.relayer {
        // the oldest added relayer takes the primary slot; with none, the contract would have no relayer
        let next = extra.pop_front().ok_or(Error::LastRelayer)?;
        config.relayer = next;
        storage::set_config(&env, &config);
    } else {
        return Err(Error::RelayerNotListed);
    }
    storage::set_extra_relayers(&env, &extra);
    events::ConfigChanged {
        field: symbol_short!("relay_rm"),
        old_value: Some(events::ConfigValue::Role(relayer)),
        new_value: None,
    }
    .publish(&env);
    Ok(())
}

pub(crate) fn set_arbiter(env: Env, admin: Address, arbiter: Address) -> Result<(), Error> {
    set_role(env, admin, arbiter, Role::Arbiter)
}

pub(crate) fn set_treasury(env: Env, admin: Address, treasury: Address) -> Result<(), Error> {
    set_role(env, admin, treasury, Role::Treasury)
}

pub(crate) fn set_grace(env: Env, admin: Address, grace_secs: u64) -> Result<(), Error> {
    let mut c = require_admin(&env, &admin)?;
    let old_grace_secs = c.grace_secs;
    c.grace_secs = grace_secs;
    storage::set_config(&env, &c);
    config_changed(
        &env,
        symbol_short!("grace"),
        events::ConfigValue::GraceSecs(old_grace_secs),
        events::ConfigValue::GraceSecs(grace_secs),
    );
    Ok(())
}

pub(crate) fn set_durations(env: Env, admin: Address, min: u64, max: u64) -> Result<(), Error> {
    let mut c = require_admin(&env, &admin)?;
    if min == 0 || min > max {
        return Err(Error::InvalidDeadline);
    }
    let old_min = c.min_duration_secs;
    let old_max = c.max_duration_secs;
    c.min_duration_secs = min;
    c.max_duration_secs = max;
    storage::set_config(&env, &c);
    config_changed(
        &env,
        symbol_short!("duration"),
        events::ConfigValue::Durations(old_min, old_max),
        events::ConfigValue::Durations(min, max),
    );
    Ok(())
}

pub(crate) fn set_admin(env: Env, admin: Address, new_admin: Address) -> Result<(), Error> {
    let mut c = require_admin(&env, &admin)?;
    new_admin.require_auth();
    let old_admin = c.admin.clone();
    c.admin = new_admin;
    storage::set_config(&env, &c);
    config_changed(
        &env,
        symbol_short!("admin"),
        events::ConfigValue::Role(old_admin),
        events::ConfigValue::Role(c.admin),
    );
    Ok(())
}

/// #266: admin-only. Sets or clears the optional fast-pause guardian.
pub(crate) fn set_guardian(
    env: Env,
    admin: Address,
    guardian: Option<Address>,
) -> Result<(), Error> {
    let mut c = require_admin(&env, &admin)?;
    c.guardian = guardian.clone();
    storage::set_config(&env, &c);
    events::GuardianSet { guardian }.publish(&env);
    Ok(())
}

/// #266: the admin or the guardian may pause. Only the admin may unpause (see `unpause`).
pub(crate) fn pause(env: Env, admin: Address) -> Result<(), Error> {
    let mut c = storage::get_config(&env)?;
    if admin == c.admin || c.guardian.as_ref() == Some(&admin) {
        admin.require_auth();
    } else {
        return Err(Error::Unauthorized);
    }
    c.paused = true;
    storage::set_config(&env, &c);
    events::Paused {}.publish(&env);
    Ok(())
}

pub(crate) fn unpause(env: Env, admin: Address) -> Result<(), Error> {
    let mut c = require_admin(&env, &admin)?;
    c.paused = false;
    storage::set_config(&env, &c);
    events::Unpaused {}.publish(&env);
    Ok(())
}

pub(crate) fn set_dispute_timeout(env: Env, admin: Address, secs: u64) -> Result<(), Error> {
    require_admin(&env, &admin)?;
    if secs == 0 {
        return Err(Error::InvalidTimeout);
    }
    storage::set_dispute_timeout(&env, secs);
    changed(&env, symbol_short!("dispute"));
    Ok(())
}

pub(crate) fn set_relayer_limit(
    env: Env,
    admin: Address,
    token: Address,
    window_secs: u64,
    cap: i128,
) -> Result<(), Error> {
    require_admin(&env, &admin)?;
    if window_secs == 0 || cap <= 0 {
        return Err(Error::InvalidLimits);
    }
    storage::set_relayer_limit(&env, &token, &RelayerLimit { window_secs, cap });
    changed(&env, symbol_short!("rlimit"));
    Ok(())
}

pub(crate) fn remove_relayer_limit(env: Env, admin: Address, token: Address) -> Result<(), Error> {
    require_admin(&env, &admin)?;
    if storage::get_relayer_limit(&env, &token).is_none() {
        return Err(Error::RelayerLimitNotSet);
    }
    storage::remove_relayer_limit(&env, &token);
    changed(&env, symbol_short!("rlimit"));
    Ok(())
}

pub(crate) fn set_upgrade_delay(env: Env, admin: Address, delay_secs: u64) -> Result<(), Error> {
    let cfg = require_admin(&env, &admin)?;
    let window = cfg
        .max_duration_secs
        .checked_add(cfg.grace_secs)
        .ok_or(Error::Overflow)?;
    let current = storage::upgrade_delay(&env, window);
    if delay_secs < current {
        return Err(Error::UpgradeDelayCannotDecrease);
    }
    storage::set_upgrade_delay(&env, delay_secs);
    changed(&env, symbol_short!("upgrade"));
    Ok(())
}

pub(crate) fn propose_upgrade(
    env: Env,
    admin: Address,
    wasm_hash: BytesN<32>,
) -> Result<(), Error> {
    let cfg = require_admin(&env, &admin)?;
    // #263: a second proposal would silently replace the first and restart its timelock.
    if storage::pending_upgrade(&env).is_some() {
        return Err(Error::UpgradeAlreadyPending);
    }
    let delay = storage::upgrade_delay(
        &env,
        cfg.max_duration_secs
            .checked_add(cfg.grace_secs)
            .ok_or(Error::Overflow)?,
    );
    let eta = env
        .ledger()
        .timestamp()
        .checked_add(delay)
        .ok_or(Error::Overflow)?;
    let expires_at = eta.checked_add(delay).ok_or(Error::Overflow)?;
    storage::set_pending_upgrade(
        &env,
        &PendingUpgrade {
            wasm_hash: wasm_hash.clone(),
            eta,
            expires_at,
        },
    );
    events::UpgradeProposed { wasm_hash, eta }.publish(&env);
    Ok(())
}

pub(crate) fn execute_upgrade(env: Env, admin: Address) -> Result<(), Error> {
    require_admin(&env, &admin)?;
    let pending = storage::pending_upgrade(&env).ok_or(Error::NoPendingUpgrade)?;
    let now = env.ledger().timestamp();
    if now < pending.eta {
        return Err(Error::UpgradeNotReady);
    }
    if now >= pending.expires_at {
        return Err(Error::UpgradeExpired);
    }
    storage::clear_pending_upgrade(&env);
    env.deployer()
        .update_current_contract(ContractExecutable::Wasm(pending.wasm_hash.clone()));
    events::Upgraded {
        wasm_hash: pending.wasm_hash,
    }
    .publish(&env);
    Ok(())
}

pub(crate) fn cancel_upgrade(env: Env, admin: Address) -> Result<(), Error> {
    require_admin(&env, &admin)?;
    let pending = storage::pending_upgrade(&env).ok_or(Error::NoPendingUpgrade)?;
    storage::clear_pending_upgrade(&env);
    events::UpgradeCancelled {
        wasm_hash: pending.wasm_hash,
    }
    .publish(&env);
    Ok(())
}

pub(crate) fn withdraw_fees(env: Env, caller: Address, token: Address) -> Result<i128, Error> {
    caller.require_auth();
    let cfg = storage::get_config(&env)?;
    if caller != cfg.treasury && caller != cfg.admin {
        return Err(Error::Unauthorized);
    }
    let mut t = storage::get_totals(&env, &token);
    let amount = t.record_fee_withdrawal();
    if amount <= 0 {
        return Err(Error::NoFeesToWithdraw);
    }
    storage::set_totals(&env, &token, &t);

    token::Client::new(&env, &token).transfer(
        &env.current_contract_address(),
        &cfg.treasury,
        &amount,
    );
    events::FeesWithdrawn {
        token,
        treasury: cfg.treasury,
        amount,
    }
    .publish(&env);
    Ok(amount)
}

pub(crate) fn pending_upgrade(env: Env) -> Option<PendingUpgrade> {
    storage::pending_upgrade(&env)
}

/// Same fallback as `propose_upgrade`: the stored delay, or the window derived from the config.
pub(crate) fn upgrade_delay(env: Env) -> Result<u64, Error> {
    let cfg = storage::get_config(&env)?;
    let window = cfg
        .max_duration_secs
        .checked_add(cfg.grace_secs)
        .ok_or(Error::Overflow)?;
    Ok(storage::upgrade_delay(&env, window))
}

#[cfg(feature = "direct-upgrade")]
pub(crate) fn upgrade(env: Env, admin: Address, wasm_hash: BytesN<32>) -> Result<(), Error> {
    require_admin(&env, &admin)?;
    env.deployer()
        .update_current_contract(ContractExecutable::Wasm(wasm_hash.clone()));
    events::Upgraded { wasm_hash }.publish(&env);
    Ok(())
}
