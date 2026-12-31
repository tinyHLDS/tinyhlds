//! Combat: the shared random numbers of the weapons and the texture types of
//! sound/materials.txt. Pure functions; their callers come with the weapon
//! ports.

pub(crate) mod blood;
pub(crate) mod buckshot;
pub(crate) mod bullets;
pub(crate) mod damage;
#[cfg(test)]
mod damage_tests;
pub(crate) mod flash;
#[cfg(test)]
mod hook_tests;
pub(crate) mod killed;
pub(crate) mod multidamage;
#[doc(hidden)]
pub mod random;
pub(crate) mod shield;
#[cfg(test)]
mod tables;
#[cfg(test)]
mod tables_3;
#[cfg(test)]
mod tables_4;
#[cfg(test)]
mod tables_smg;
pub(crate) mod texture;
pub(crate) mod trace_attack;
