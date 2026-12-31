//! Spawn points from `info_player_start` and `info_player_deathmatch`.

/// One spawn point: where a player appears when it joins.
#[derive(Clone, Debug, PartialEq)]
pub struct SpawnPoint {
    /// The edict of the entity.
    pub ent: u16,
    pub deathmatch: bool,
    /// The `master` key CBaseDMStart reads. `info_player_start` never receives this key.
    pub master: Option<String>,
    pub origin: [f32; 3],
    pub angles: [f32; 3],
    /// The entity is gone. The spot stays in the list, because the team sizes count the spots once
    /// per level (CheckLevelInitialized).
    pub removed: bool,
}
