<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Values of a player

Read with `hl.get(player, name)`, write with `hl.set(player, name, value)`.

A vector is three numbers. An entity is the number of an object, or `nil` for none. Values marked "read only" cannot be written. Guide: [Data by name](../mods/actions.md#data-by-name).

| Name | Type | Meaning |
| --- | --- | --- |
| `money` | integer | Money in dollars. |
| `deaths` | integer | Number of deaths. |
| `team_kills` | integer | Teammates killed since joining the game. |
| `hostages_killed` | integer | Hostages this player has killed. |
| `player_team` | integer | Team: 0 none, 1 Terrorist, 2 CT, 3 spectator. |
| `is_vip` | integer, read only | Whether the player is the VIP. |
| `escaped` | integer | Whether the player has escaped. |
| `team_changed` | integer | Whether the player changed team this round. |
| `receives_no_money_next_round` | integer | Whether the player gets no money at the next round. |
| `just_killed_teammate` | integer | Whether the player killed a teammate and has not respawned since. |
| `punished_for_tk` | integer | Whether a team kill punishment is waiting. |
| `user_id` | integer, read only | The server's ID number for this connection. |
| `dominated` | integer, read only | Bit mask of the players this player dominates. |
| `model_name` | integer, read only | Model: 0 none, 1 urban, 2 terror, 3 leet, 4 arctic, 5 gsg9, 6 gign, 7 sas, 8 guerilla, 9 vip. |
| `armor_type` | integer | Armor: 0 none, 1 vest, 2 vest and helmet. |
| `has_defuser` | integer | Whether the player has a defuse kit. |
| `has_nightvision` | integer | Whether the player owns night vision goggles. |
| `night_vision_on` | integer, read only | Whether night vision is switched on. |
| `has_c4` | integer, read only | Whether the player carries the bomb. |
| `has_primary` | integer, read only | Whether the player has a primary weapon. |
| `owns_shield` | integer, read only | Whether the player has the tactical shield. |
| `shield_drawn` | integer, read only | Whether the shield is raised. |
| `long_jump` | integer | Whether the player has the long jump module. |
| `infinite_reserve` | integer | Whether the reserve ammo never runs out. |
| `active_item` | entity, read only | Entity number of the weapon in hand, or none. |
| `last_item` | entity, read only | Entity number of the weapon held before, or none. |
| `client_active_item` | entity, read only | Weapon in hand as last told to the client. |
| `item_slot1` | entity, read only | First weapon in inventory slot 1 (primary), or none. |
| `item_slot2` | entity, read only | First weapon in inventory slot 2 (pistol), or none. |
| `item_slot3` | entity, read only | First weapon in inventory slot 3 (knife), or none. |
| `item_slot4` | entity, read only | First weapon in inventory slot 4 (grenades), or none. |
| `item_slot5` | entity, read only | First weapon in inventory slot 5 (bomb), or none. |
| `ammo_338magnum` | integer | Reserve ammo of .338 Magnum. |
| `ammo_762nato` | integer | Reserve ammo of 7.62 NATO. |
| `ammo_556natobox` | integer | Reserve ammo of 5.56 NATO box (M249). |
| `ammo_556nato` | integer | Reserve ammo of 5.56 NATO. |
| `ammo_buckshot` | integer | Reserve shotgun shells. |
| `ammo_45acp` | integer | Reserve ammo of .45 ACP. |
| `ammo_57mm` | integer | Reserve ammo of 5.7 mm. |
| `ammo_50ae` | integer | Reserve ammo of .50 AE. |
| `ammo_357sig` | integer | Reserve ammo of .357 SIG. |
| `ammo_9mm` | integer | Reserve ammo of 9 mm. |
| `ammo_flashbang` | integer | Number of flashbangs carried. |
| `ammo_hegrenade` | integer | Number of HE grenades carried. |
| `ammo_smokegrenade` | integer | Number of smoke grenades carried. |
| `ammo_c4` | integer | Number of bombs carried. |
| `next_attack` | number | Time before the player can attack again, in seconds. |
| `can_shoot` | integer | Whether the player may shoot. False during freeze time. |
| `velocity_modifier` | number | Slowdown after a hit, 1 is normal speed. |
| `player_fall_velocity` | number | Speed of the current fall. |
| `last_hit_group` | integer | Body part of the last hit: 1 head, 2 chest, 3 stomach, 4 and 5 arms, 6 and 7 legs. |
| `blood_color` | integer | Blood color: -1 none, 247 red, 195 yellow. |
| `penetration_level` | integer | How many things the current bullet went through before this player. |
| `weapon_volume` | integer | Loudness of the last shot. |
| `weapon_flash` | integer | Brightness of the last shot's muzzle flash. |
| `eject_brass` | number | Server time when the weapon throws its shell, 0 for none. |
| `last_zoom` | integer | Zoom field of view to return to after a sniper shot, in degrees. |
| `resume_zoom` | integer | Whether the zoom returns after the shot. |
| `new_movement` | integer, read only | Whether the client uses the newer movement version. |
| `on_train` | integer, read only | Whether the player is driving a train. |
| `tank` | entity, read only | Mounted gun the player last used, or none. |
| `is_defusing` | integer, read only | Whether the player is defusing the bomb. |
| `bomb_target` | entity, read only | Entity number of the bomb site zone last touched, or none. |
| `zoom_fov` | integer | Current field of view in degrees. |
| `hide_hud` | integer | Bit flags of hidden screen parts: 1 weapons, 2 flashlight, 8 health, 16 timer, 32 money, 64 crosshair. |
| `flash_battery` | integer | Flashlight battery charge. |
| `flash_light_time` | number | Server time of the next flashlight battery change. |
| `progress_start` | number, read only | Server time when the progress bar started. |
| `progress_end` | number, read only | Server time when the progress bar ends. |
| `blind_until` | number | Server time when the flash blindness ends. |
| `blind_start` | number | Server time when the last flash blinded the player. |
| `blind_hold` | number | Seconds the screen stays fully blinded. |
| `blind_fade` | number | Seconds the blindness takes to fade out. |
| `blind_alpha` | integer | Strength of the last flash, 0 to 255. |
| `drown_damage` | integer | Drowning damage taken and not yet given back. |
| `drown_restored` | integer | Drowning damage already given back. |
| `time_damage_last` | number | Server time when damage over time was last checked. |
| `respawn_at` | number | Server time of a forced respawn, 0 for none. |
| `dead_time` | number | Server time when the player finished dying. |
| `death_think` | integer, read only | Whether the game is running the player's death steps. |
| `num_spawns` | integer | Number of spawns this round. |
| `not_killed` | integer | When false, the next spawn sends the screen settings again. |
| `spawn_protection_end` | number, read only | Server time when spawn protection ends. |
| `suicide_time` | number | Server time before which the kill command does nothing. |
| `joining_state` | integer, read only | Join step: 0 joined, 1 welcome text, 2 show team menu, 3 picking team, 4 entering game. |
| `just_connected` | integer, read only | Whether the player has connected but not yet entered the game. |
| `menu` | integer, read only | Open menu: 0 none, 1 team, 3 appearance, 4 to 10 buy, 11 to 13 radio, 15 plugin. |
| `vgui_menus` | integer | Whether the client uses graphical menus. |
| `show_hints` | integer | Whether the client wants hints. |
| `auto_weapon_switch` | integer | Switch to new weapons: 0 never, 1 if heavier, 2 same but not while attacking. |
| `mission_briefing` | integer, read only | Whether the welcome briefing is still shown. |
| `intro_camera` | entity, read only | Camera entity a joining player looks through, or none. |
| `intro_camera_time` | number | Server time when the join view moves to the next camera. |
| `display_history` | integer | Bit flags of hints the player has already seen. |
| `observer_target` | entity, read only | Entity number of the player being watched, or none. |
| `observer_last_mode` | integer, read only | Camera mode chosen with specmode. |
| `observer_weapon` | integer, read only | Weapon ID shown on the spectator's screen. |
| `observer_auto_director` | integer | Whether the spectator camera is run by the auto director. |
| `observer_c4_state` | integer, read only | Bomb icon state shown to the spectator. |
| `observer_has_defuser` | integer, read only | Whether the spectator sees the defuse kit icon. |
| `was_following` | integer | Whether the watched player died and the camera roams until another lives. |
| `next_follow_time` | number | Server time before which the spectator cannot switch target. |
| `next_observer_input` | number | Server time before which spectator keys are ignored. |
| `can_switch_observer_modes` | integer | Whether the spectator may change camera mode. |
| `observer_locked` | integer, read only | Whether the player is held in the death camera. |
| `button_last` | integer, read only | Keys held in the last checked command, as bit flags. |
| `button_pressed` | integer, read only | Keys that went down in this frame, as bit flags. |
| `button_released` | integer, read only | Keys that were let go in this frame, as bit flags. |
| `last_movement` | number | Server time of the last key change. |
| `idle_check_time` | number | Server time of the next idle check. |
| `old_view_angle_x` | number, read only | Pitch at the last idle check. |
| `old_view_angle_y` | number, read only | Yaw at the last idle check. |
| `old_view_angle_z` | number, read only | Roll at the last idle check. |
| `random_seed` | integer, read only | Random seed of the current command. |
| `next_radio_time` | number | Server time until which the player cannot use the radio. |
| `radio_messages` | integer | Radio messages left this round. |
| `ignore_radio` | integer | Whether the player ignores radio messages. |
| `ignore_chat` | integer, read only | Chat filter: 0 reads all, 1 reads only teammates, 2 reads nobody. |
| `auto_follow_time` | number | Server time until which bots do not follow this player on their own. |
| `current_kick_vote` | integer, read only | User ID the player votes to kick, or 0. |
| `next_vote_time` | number | Server time when the player may vote again. |
| `map_vote` | integer, read only | Map number in the cycle that the player votes for, or 0. |
| `time_check_allowed` | integer | Time in whole seconds after which timeleft answers again. |
| `custom_spray_frames` | integer, read only | Number of pictures in the player's spray logo, -1 for none. |
| `next_decal_time` | number | Server time when the next spray is allowed. |
| `next_status_bar_time` | number | Server time of the next status bar update. |
| `status_bar_hide_time` | number | Server time when the aimed target's information is cleared. |
| `next_signals_time` | number | Server time of the next zone signal check. |
| `game_hud_initialized` | integer, read only | Whether the game has set up this player's screen. |
| `init_hud` | integer, read only | Whether the next update resets the client's screen. |
| `weapon_data_sent` | integer, read only | Whether the client has received its weapon data since spawning. |
| `location` | text, read only | Name of the radar place the player is in. |
| `location_time` | number, read only | Server time of the last location update. |
| `new_name` | text, read only | Name a dead player asked for, set at the next spawn. |
| `status_bar_string` | text, read only | Status bar text last sent. |
| `status_bar_state_1` | integer, read only | First status bar value last sent, which is not used. |
| `status_bar_state_2` | integer, read only | Status bar target type last sent: 1 teammate, 2 enemy, 3 hostage. |
| `status_bar_state_3` | integer, read only | Status bar target name value last sent. |
| `status_bar_state_4` | integer, read only | Status bar target health last sent. |
| `anim_extension` | text, read only | Name that picks the player animations of the weapon. |
| `gait_sequence_number` | integer, read only | Number of the leg animation. |
| `gait_frame` | number, read only | Position in the leg animation. |
| `gait_yaw` | number, read only | Direction of the legs in degrees. |
| `gait_movement` | number, read only | Distance moved that drives the leg animation. |
| `anim_yaw` | number, read only | Yaw used by the player animation, in degrees. |
| `anim_pitch` | number, read only | Pitch used by the player animation, in degrees. |
| `yaw_modifier` | number, read only | Factor that bends the body toward the view direction. |
| `activity` | integer, read only | Number of the current animation activity. |
| `ideal_activity` | integer, read only | Number of the wanted animation activity. |
| `sequence_finished` | integer, read only | Whether the animation has finished. |
| `sequence_loops` | integer, read only | Whether the animation repeats. |
| `anim_frame_rate` | number, read only | Frame rate of the current animation. |
| `flinch_time` | number, read only | Server time of the last flinch. |
| `last_fired` | number, read only | Server time of the last shot. |
| `throw_direction` | integer, read only | How the body is thrown at death: 0 none, 1 forward, 2 backward, 3 with the hit, 4 bomb, 5 grenade, 6 other. |
| `player_model_index` | integer, read only | Model number of the player's current model. |
| `headshot_killed` | integer, read only | Whether the player died from a headshot. |
| `high_damage` | integer, read only | Whether the last hit did heavy damage. |
| `killed_by_bomb` | integer, read only | Whether the player was killed by the bomb. |
| `killed_by_grenade` | integer, read only | Whether the player was killed by a grenade. |
| `blast_vector_x` | number, read only | Blast direction of the death, x part. |
| `blast_vector_y` | number, read only | Blast direction of the death, y part. |
| `blast_vector_z` | number, read only | Blast direction of the death, z part. |
| `time_based_damage_1` | integer, read only | Paralysis countdown of damage over time. |
| `time_based_damage_2` | integer, read only | Nerve gas countdown of damage over time. |
| `time_based_damage_3` | integer, read only | Poison countdown of damage over time. |
| `time_based_damage_4` | integer, read only | Radiation countdown of damage over time. |
| `time_based_damage_5` | integer, read only | Drowning recovery countdown. |
| `time_based_damage_6` | integer, read only | Acid countdown of damage over time. |
| `time_based_damage_7` | integer, read only | Slow burn countdown of damage over time. |
| `time_based_damage_8` | integer, read only | Slow freeze countdown of damage over time. |
| `time_based_damage_last_tick` | number, read only | Server time when damage over time was last checked. |
| `last_attacked_teammate_time` | number, read only | Server time of the last hit on a teammate. |
| `spawn_protection_effects` | integer, read only | Whether the spawn protection visual effect is on. |
| `client_health` | integer, read only | Health last sent to the client. |
| `client_battery` | integer, read only | Armor last sent to the client. |
| `client_hide_hud` | integer, read only | Hidden screen parts last sent to the client. |
| `client_fov` | integer, read only | Field of view last sent to the client, in degrees. |
| `hud_damage` | integer, read only | Damage amount of the last damage notice to the client. |
| `damage_type` | integer, read only | Damage type bits for the client's damage icons. |
| `train` | integer, read only | Train control display value. |
| `geiger_range_prev` | integer, read only | Geiger counter range last sent. |
| `last_account` | integer, read only | Money last sent to the client. |
| `last_client_health` | integer, read only | Health last sent for the health display. |
| `geiger_range` | number, read only | Distance to the nearest radiation source. |
| `geiger_delay` | number, read only | Server time of the next Geiger counter update. |
| `next_radar_update` | number, read only | Server time of the next radar update. |
| `next_account_health_update` | number, read only | Server time of the next money and health update. |
| `last_radar_origin_x` | number, read only | Position last sent to the radar, x part. |
| `last_radar_origin_y` | number, read only | Position last sent to the radar, y part. |
| `last_radar_origin_z` | number, read only | Position last sent to the radar, z part. |
| `weapon_hud_sent` | integer, read only | Whether the client has received its weapon data. |
| `full_update_time` | number, read only | Server time kept to limit how often fullupdate is used. |
| `night_vision_time` | number, read only | Server time kept to limit how often night vision is switched. |
| `list_maps_time` | number, read only | Server time kept to limit how often listmaps is used. |
| `vote_map_time` | number, read only | Server time kept to limit how often votemap is used. |
| `list_players_time` | number, read only | Server time kept to limit how often listplayers is used. |
| `vote_time` | number, read only | Server time kept to limit how often vote is used. |
| `last_talk_time` | number, read only | Server time of the last chat line, for flood checks. |
| `last_say_time` | number, read only | Server time of the last say, for flood checks. |
| `last_say_team_time` | number, read only | Server time of the last team say, for flood checks. |
| `signals` | integer, read only | Zone bits noted since the last check: 1 buy, 2 bomb, 4 rescue, 8 escape, 16 VIP safety. |
| `signal_state` | integer, read only | Zones the player is in: 1 buy, 2 bomb, 4 rescue, 8 escape, 16 VIP safety. |
| `hints_queued` | integer, read only | Number of hints waiting to be shown. |
| `hint_end_time` | number, read only | Server time when the current hint ends. |
| `autobuy_string` | text, read only | The player's autobuy list. |
| `rebuy_string` | text, read only | The player's saved rebuy list. |
| `in_rebuy` | integer, read only | Whether a rebuy is running. |
| `movement_version` | integer, read only | Movement version number the client uses. |
| `carried_item_id_1` | integer, read only | Count of carried items of built-in type 0. |
| `carried_item_id_2` | integer, read only | Count of carried items of built-in type 1. |
| `carried_item_id_3` | integer, read only | Count of carried antidotes. |
| `carried_item_id_4` | integer, read only | Count of carried security cards. |
