<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Statistics

Shots, hits, kills and ranks. Guide: [Statistics and ranks](../mods/data.md#statistics-and-ranks).

## stats

```lua
hl.stats(options: {key: string?, bots: boolean?, max_entries: integer?, keep_days: integer?, formula: (fun(stats: table): number)?}?) -> hl.Stats
```

Turns the statistics on and gives them. Call it while the script loads. key is steamid (default), name or ip; bots are left out unless bots is true.

## Stats.get

```lua
Stats.get(player: integer, scope: string?, weapon: integer?) -> table?
```

The numbers of a player: scope life, round (default), map or rank; weapon 0 or nil is all. Fields: kills, deaths, headshots, team_kills, shots, hits, damage, plants, explosions, defuse_attempts, defuses, body.

## Stats.victim

```lua
Stats.victim(player: integer, victim: integer?) -> table?
```

What the player did to one victim this life (0: all); weapon is that of a kill, else 0.

## Stats.attacker

```lua
Stats.attacker(player: integer, attacker: integer?) -> table?
```

What one attacker did to the player this life (0: all); weapon is that of a kill, else 0.

## Stats.reset

```lua
Stats.reset(player: integer)
```

Forgets the numbers of the player's life, round and map; saved records stay.

## Stats.rank

```lua
Stats.rank(player: integer) -> {place: integer, name: string, id: string, score: number, stats: table}?
```

The player's place among the saved records.

## Stats.top

```lua
Stats.top(count: integer?, from: integer?) -> table[]
```

The best records from a place on; 15 from place 1 by default.

## Stats.ranked

```lua
Stats.ranked() -> integer
```

How many records are saved.

## Stats.clear_ranks

```lua
Stats.clear_ranks()
```

Removes every saved record.

## Stats.on

```lua
Stats.on(event: string, handler: function)
```

damage(attacker, victim, damage, weapon, hitplace, team_attack), death(killer, victim, weapon, hitplace, team_kill), grenade(player, entity, weapon), planting(player), planted(player), exploded(planter, defuser), defusing(player), defused(player).

## Stats.custom_weapon

```lua
Stats.custom_weapon(name: string, options: {melee: boolean?, log_name: string?}?) -> integer?
```

A weapon of the script's own, from number 33 on; the same name gives the same number; nil when there is no room.

## Stats.weapon_shot

```lua
Stats.weapon_shot(weapon: integer, player: integer)
```

Counts a shot of a script's weapon.

## Stats.weapon_damage

```lua
Stats.weapon_damage(weapon: integer, attacker: integer, victim: integer, damage: integer, hitplace: integer?)
```

Counts damage the script dealt itself, and the kill when the victim is dead. Not for damage the server sees.

## Stats.weapon

```lua
Stats.weapon(id: integer) -> {id: integer, name: string, log_name: string, melee: boolean}?
```

The name of a weapon by number, and whether it is melee.

## Stats.map_objectives

```lua
Stats.map_objectives() -> {bomb: boolean?, hostage: boolean?, vip: boolean?, escape: boolean?}
```

What the map is about.
