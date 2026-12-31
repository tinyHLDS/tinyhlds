<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Values of the match

Read with `hl.rules_get(name)`, write with `hl.rules_set(name, value)`.

A vector is three numbers. An entity is the number of an object, or `nil` for none. Values marked "read only" cannot be written. Guide: [Data by name](../mods/actions.md#data-by-name).

| Name | Type | Meaning |
| --- | --- | --- |
| `freeze_period` | integer, read only | Whether freeze time is running. |
| `bomb_dropped` | integer, read only | Whether the bomb lies on the ground. |
| `bomb_planted` | integer, read only | Whether a planted bomb is in the world. |
| `target_bombed` | integer, read only | Whether the bomb exploded at a bomb site. |
| `bomb_defused` | integer, read only | Whether the bomb was defused. |
| `c4_timer` | integer | Fuse of a planted bomb in seconds. |
| `c4_player_index` | integer | Place in the Terrorist rotation that gets the bomb. |
| `round_time` | integer | Round length in seconds. |
| `freeze_time` | integer | Freeze time in seconds. |
| `round_time_seconds` | integer | Length of the current phase in seconds. |
| `round_start_time` | number, read only | Server time when the current phase started. |
| `round_start_time_real` | number, read only | Server time when the round started, kept in overtime. |
| `restart_round_time` | number | Server time of the next round restart, 0 for none. |
| `hostages_rescued` | integer | Hostages rescued this round. |
| `win_status` | integer, read only | Round winner: 0 none, 1 CT, 2 Terrorists, 3 draw. |
| `ct_wins` | integer | Rounds won by the CTs. |
| `t_wins` | integer | Rounds won by the Terrorists. |
| `account_ct` | integer | Team money the CTs get at the next round. |
| `account_t` | integer | Team money the Terrorists get at the next round. |
| `loser_bonus` | integer | Money bonus for the losing team next round. |
| `consecutive_ct_loses` | integer | CT losses in a row. |
| `consecutive_t_loses` | integer | Terrorist losses in a row. |
| `num_ct` | integer, read only | Number of CT players at the last count. |
| `num_t` | integer, read only | Number of Terrorist players at the last count. |
| `num_spawnable_ct` | integer, read only | CT players who are out of the appearance menu. |
| `num_spawnable_t` | integer, read only | Terrorist players who are out of the appearance menu. |
| `limit_teams` | integer, read only | Largest allowed team size difference. |
| `unbalanced_rounds` | integer | Rounds in a row with teams two or more players apart. |
| `num_escapers` | integer, read only | Number of players who have to escape. |
| `have_escaped` | integer, read only | Number of players who have escaped. |
| `num_escape_rounds` | integer | Number of escape rounds played. |
| `complete_reset` | integer | Whether the next restart resets the whole match. |
| `max_idle_period` | number | Seconds without key presses before a player is kicked. |
| `game_over` | integer, read only | Whether the end of match pause has begun. |
| `game_started` | integer, read only | Whether the first round has begun. |
| `needed_players` | integer, read only | Whether the round is not scored because a team had no players. |
| `intermission_start` | number, read only | Server time when the end of match pause began. |
| `intermission_end` | number | Server time when the end of match pause ends. |
| `end_intermission_button` | integer | Whether a player pressed a key to end the pause. |
| `game_start_time` | number | Server time when the match started. |
| `total_rounds_played` | integer | Number of rounds played. |
| `max_rounds` | integer | Round limit, 0 for none. |
| `max_rounds_won` | integer | Win limit, 0 for none. |
| `round_win_difference` | integer | Lead in rounds needed to win the match. |
| `time_limit` | number, read only | Server time when the map ends, as of the last time limit check. |
| `next_periodic_think` | number | Server time of the next periodic rules check. |
| `allow_spectators_sent` | integer, read only | Spectator setting last sent to clients. |
| `force_camera` | number, read only | Value of mp_forcecamera. |
| `force_chase_cam` | number, read only | Value of mp_forcechasecam. |
| `fade_to_black` | number, read only | Value of mp_fadetoblack. |
| `map_cameras` | integer, read only | Number of cameras in the map, -1 before the first check. |
| `map_has_bomb_target` | integer, read only | Whether the map has a bomb target. |
| `map_has_bomb_zone` | integer, read only | Whether the map has a bomb zone. |
| `map_has_buy_zone` | integer, read only | Whether the map has a buy zone. |
| `map_has_rescue_zone` | integer, read only | Whether the map has a hostage rescue zone. |
| `map_has_escape_zone` | integer, read only | Whether the map has an escape zone. |
| `map_has_vip_safety_zone` | integer, read only | Whether the map has a VIP safety zone. |
| `total_gun_count` | integer, read only | Guns placed by the map's armory items. |
| `total_grenade_count` | integer, read only | Grenades placed by the map's armory items. |
| `total_armour_count` | integer, read only | Armor items placed by the map's armory items. |
| `vip` | entity, read only | Entity number of the VIP, or none. |
| `consecutive_vip` | integer | Rounds in a row with the same VIP. |
| `last_vip_pick` | integer | Position among the CTs of the last VIP pick. |
| `vip_queue1` | entity, read only | First player waiting to be VIP, or none. |
| `vip_queue2` | entity, read only | Second player waiting to be VIP, or none. |
| `vip_queue3` | entity, read only | Third player waiting to be VIP, or none. |
| `vip_queue4` | entity, read only | Fourth player waiting to be VIP, or none. |
| `vip_queue5` | entity, read only | Fifth player waiting to be VIP, or none. |
| `spawn_points` | integer, read only | Number of spawn points. |
| `last_ct_spawn` | entity, read only | Last spawn point used for a CT, or none. |
| `last_t_spawn` | entity, read only | Last spawn point used for a Terrorist, or none. |
| `ct_cant_buy` | integer, read only | Whether the map forbids CTs to buy. |
| `t_cant_buy` | integer, read only | Whether the map forbids Terrorists to buy. |
| `bomb_radius` | number, read only | Blast radius of the bomb in map units. |
| `plant_c4_anywhere` | integer, read only | Whether the bomb can be planted anywhere. |
| `jump_height` | number, read only | Value of mp_jump_height. |
| `stored_spectator_value` | integer, read only | Last seen value of the spectator setting. |
| `training` | integer, read only | Whether this is a training map. |
| `training_fill_account_time` | number, read only | Server time when the training map refills money. |
| `training_in_buy_area` | integer, read only | Whether the trainee is in the buy area. |
| `training_visited_buy_area` | integer, read only | Whether the trainee has visited the buy area. |
| `training_vgui_menus` | integer, read only | Whether the training map uses graphical menus. |
| `map_votes_1` to `map_votes_100` | integer, read only | Votes for map number 1 of the map cycle, and likewise up to map_votes_100. |
