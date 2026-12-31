//! The money of a player: the Money message, AddAccount and CheckStartMoney.

use gs_hooks::surface::{CvarRef, EngineApi, MsgDest};

use super::{Ids, Msg, Player};
use crate::maprules::c_int;

/// MAX_MONEY_THRESHOLD: the most that `mp_maxmoney` may be.
const MAX_MONEY_THRESHOLD: i32 = 999_999;

/// The Money message: the account as a long, then the track byte. The Money message of AddAccount.
pub(crate) fn send_money(eng: &mut dyn EngineApi, ids: &Ids, ent: u16, account: i32, track: bool) {
    let mut body = [0u8; 5];
    body[..4].copy_from_slice(&account.to_le_bytes());
    body[4] = u8::from(track);
    eng.message(MsgDest::One(ent), ids.get(Msg::Money), &body);
}

/// RewardType: why the account changes, in the order of its numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RewardType {
    None,
    RoundBonus,
    PlayerReset,
    PlayerJoin,
    PlayerSpecJoin,
    BoughtSomething,
    HostageTook,
    HostageRescued,
    HostageDamaged,
    HostageKilled,
    TeammatesKilled,
    EnemyKilled,
    IntoGame,
    VipKilled,
    VipRescuedMyself,
}

impl RewardType {
    /// The reward of a number a plugin gives; an unknown number is `None`.
    pub(crate) fn from_i32(number: i32) -> Self {
        use RewardType::*;
        const ALL: [RewardType; 15] = [
            None,
            RoundBonus,
            PlayerReset,
            PlayerJoin,
            PlayerSpecJoin,
            BoughtSomething,
            HostageTook,
            HostageRescued,
            HostageDamaged,
            HostageKilled,
            TeammatesKilled,
            EnemyKilled,
            IntoGame,
            VipKilled,
            VipRescuedMyself,
        ];
        usize::try_from(number)
            .ok()
            .and_then(|i| ALL.get(i).copied())
            .unwrap_or(None)
    }
}

/// add_account: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn add_account(
    player: &mut Player,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    amount: i32,
    reward: RewardType,
    track: bool,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks.add_account.dispatch(
        &mut (),
        eng,
        ent,
        amount,
        reward as i32,
        track,
        |_, eng, a_player, a_amount, a_reward, a_track| {
            add_account_port(
                player,
                eng,
                ids,
                a_player,
                a_amount,
                crate::player::money::RewardType::from_i32(a_reward),
                a_track,
            )
        },
    )
}

/// A join or a reset drops the old money first. A join is neither clamped nor sent. Otherwise the
/// account is kept between 0 and `mp_maxmoney` and sent with the track flag. The clamp tests the
/// limit first, so a limit under 0 is the account.
fn add_account_port(
    player: &mut Player,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    amount: i32,
    reward: RewardType,
    track: bool,
) {
    use RewardType::{IntoGame, PlayerJoin, PlayerReset, PlayerSpecJoin};
    if matches!(reward, IntoGame | PlayerJoin) {
        player.account = amount;
        return;
    }
    if matches!(reward, PlayerReset | PlayerSpecJoin) {
        player.account = 0;
    }
    let max = c_int(eng.cvar_get_float(CvarRef::Name("mp_maxmoney")));
    let account = player.account.wrapping_add(amount);
    player.account = if account > max { max } else { account.max(0) };
    send_money(eng, ids, ent, player.account, track);
}

/// `mp_startmoney` as the start money, the `int` that AddAccount takes. It is also the whole
/// account after AddAccount with RT_PLAYER_JOIN or RT_INTO_GAME, which sends no message and has no
/// limit.
pub(crate) fn start_money(eng: &dyn EngineApi) -> i32 {
    c_int(eng.cvar_get_float(CvarRef::Name("mp_startmoney")))
}

/// `mp_startmoney` is kept between 0 and `mp_maxmoney`, which may be 999999 at most. The
/// callers read the cvar again.
pub(crate) fn check_start_money(eng: &mut dyn EngineApi) {
    let money = start_money(eng);
    let mut max = c_int(eng.cvar_get_float(CvarRef::Name("mp_maxmoney")));
    if max > MAX_MONEY_THRESHOLD {
        max = MAX_MONEY_THRESHOLD;
        eng.cvar_set_float(CvarRef::Name("mp_maxmoney"), max as f32);
    }
    if money > max {
        eng.cvar_set_float(CvarRef::Name("mp_startmoney"), max as f32);
    } else if money < 0 {
        eng.cvar_set_float(CvarRef::Name("mp_startmoney"), 0.0);
    }
}
