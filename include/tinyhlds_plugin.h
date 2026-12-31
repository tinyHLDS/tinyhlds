/*
 * tinyhlds_plugin.h: the C ABI of dynamic tinyhlds plugins.
 *
 * Generated from hooks.toml by crates/tinyhlds-plugin-api/build.rs, with the
 * hand-written parts in its header.h.in. Do not edit this copy. Run
 * `TH_UPDATE_HEADER=1 cargo test -p tinyhlds-plugin-api` to rewrite it; the
 * header test fails while this file differs from the generated text.
 *
 * ABI version: TH_ABI_VERSION. The server refuses a plugin whose
 * th_plugin_entry returns TH_ERR_ABI or whose ThPlugin.abi differs. Rebuild the
 * plugin against this server's header.
 *
 * Strings: a ThStr is never NUL-terminated. A ThStr the server passes is valid
 * only during the call that passed it. A ThEng is valid only inside the callback
 * that received it; never store it. A ThRegistrar is valid only inside
 * ThPlugin.load. A ThStr of ThHost.classname is also gone after ThHost.action.
 *
 * A plugin runs inside the server process. A crash in it takes the server down.
 */
#ifndef TINYHLDS_PLUGIN_H
#define TINYHLDS_PLUGIN_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define TH_ABI_VERSION 2u

#define TH_OK 0
#define TH_ERR (-1)
#define TH_ERR_ABI (-2)
#define TH_ERR_ARG (-3)

/* ThStatus.kind: what a handler returns (gs_hooks::Status). */
#define TH_IGNORED 0u
#define TH_HANDLED 1u
#define TH_OVERRIDE 2u
#define TH_SUPERCEDE 3u

typedef struct ThEng ThEng;
typedef struct ThRegistrar ThRegistrar;

typedef struct ThStr {
    const uint8_t *ptr;
    size_t len;
} ThStr;

/* A bool or u32 return value. Only the field of the hook's return type is set. */
typedef struct ThValue {
    uint8_t b; /* 0 is false */
    uint32_t u;
} ThValue;

typedef struct ThStatus {
    uint32_t kind;
    ThValue value;
} ThStatus;

/* ThArg.kind: which field of the argument is read. */
#define TH_ARG_INT 0u
#define TH_ARG_NUM 1u
#define TH_ARG_VEC3 2u
#define TH_ARG_TEXT 3u

/* ThReply.kind: which field of the reply is set. */
#define TH_REPLY_NONE 0u
#define TH_REPLY_INT 1u
#define TH_REPLY_TEXT 2u

/* The most arguments ThHost.action reads. */
#define TH_MAX_ARGS 16u

/* One argument of an action. A player, an entity and a bool are TH_ARG_INT. */
typedef struct ThArg {
    uint32_t kind;
    int32_t i;
    float num;
    float vec[3];
    ThStr text;
} ThArg;

/* A buffer of the plugin's for text of the server. ptr may be null with cap 0. The
 * server writes at most cap bytes, no NUL, and sets len to the length of the whole text. */
typedef struct ThBuf {
    uint8_t *ptr;
    size_t cap;
    size_t len;
} ThBuf;

/* What an action answers. Set text.ptr and text.cap before the call. */
typedef struct ThReply {
    uint32_t kind;
    int32_t i;
    ThBuf text;
} ThReply;

/* Hook ids for ThHost.hook. */
#define TH_HOOK_THINK 1u
#define TH_HOOK_START_FRAME 2u
#define TH_HOOK_TOUCH 3u
#define TH_HOOK_BLOCKED 4u
#define TH_HOOK_KEY_VALUE 5u
#define TH_HOOK_SPAWN 6u
#define TH_HOOK_SERVER_ACTIVATE 7u
#define TH_HOOK_CLIENT_COMMAND 8u
#define TH_HOOK_CLIENT_PUT_IN_SERVER 9u
#define TH_HOOK_CLIENT_DISCONNECT 10u
#define TH_HOOK_SERVER_DEACTIVATE 11u
#define TH_HOOK_PLAYER_PRE_THINK 12u
#define TH_HOOK_PLAYER_POST_THINK 13u
#define TH_HOOK_CMD_START 14u
#define TH_HOOK_CMD_END 15u
#define TH_HOOK_CLIENT_KILL 16u

/* The fields of entities, players (from 1000) and weapons (from 2000), for
 * ThHost.data_get and data_set, and the values of the rules, TH_RULE_*, for
 * ThHost.rules_get and rules_set (docs/src/mods/native.md). */
#define TH_DATA_CLASSNAME 0u
#define TH_DATA_GLOBALNAME 1u
#define TH_DATA_TARGETNAME 2u
#define TH_DATA_TARGET 3u
#define TH_DATA_NETNAME 4u
#define TH_DATA_MESSAGE 5u
#define TH_DATA_NOISE 6u
#define TH_DATA_NOISE1 7u
#define TH_DATA_NOISE2 8u
#define TH_DATA_NOISE3 9u
#define TH_DATA_MODEL 10u
#define TH_DATA_VIEWMODEL 11u
#define TH_DATA_MODELINDEX 12u
#define TH_DATA_WEAPONMODEL 13u
#define TH_DATA_ORIGIN 14u
#define TH_DATA_OLDORIGIN 15u
#define TH_DATA_VELOCITY 16u
#define TH_DATA_BASEVELOCITY 17u
#define TH_DATA_CLBASEVELOCITY 18u
#define TH_DATA_MOVEDIR 19u
#define TH_DATA_ANGLES 20u
#define TH_DATA_AVELOCITY 21u
#define TH_DATA_V_ANGLE 22u
#define TH_DATA_PUNCHANGLE 23u
#define TH_DATA_VIEW_OFS 24u
#define TH_DATA_ENDPOS 25u
#define TH_DATA_STARTPOS 26u
#define TH_DATA_IMPACTTIME 27u
#define TH_DATA_STARTTIME 28u
#define TH_DATA_FIXANGLE 29u
#define TH_DATA_IDEALPITCH 30u
#define TH_DATA_PITCH_SPEED 31u
#define TH_DATA_IDEAL_YAW 32u
#define TH_DATA_YAW_SPEED 33u
#define TH_DATA_ABSMIN 34u
#define TH_DATA_ABSMAX 35u
#define TH_DATA_MINS 36u
#define TH_DATA_MAXS 37u
#define TH_DATA_SIZE 38u
#define TH_DATA_LTIME 39u
#define TH_DATA_NEXTTHINK 40u
#define TH_DATA_MOVETYPE 41u
#define TH_DATA_SOLID 42u
#define TH_DATA_SKIN 43u
#define TH_DATA_BODY 44u
#define TH_DATA_EFFECTS 45u
#define TH_DATA_GRAVITY 46u
#define TH_DATA_FRICTION 47u
#define TH_DATA_LIGHT_LEVEL 48u
#define TH_DATA_SEQUENCE 49u
#define TH_DATA_GAITSEQUENCE 50u
#define TH_DATA_FRAME 51u
#define TH_DATA_ANIMTIME 52u
#define TH_DATA_FRAMERATE 53u
#define TH_DATA_CONTROLLER0 54u
#define TH_DATA_CONTROLLER1 55u
#define TH_DATA_CONTROLLER2 56u
#define TH_DATA_CONTROLLER3 57u
#define TH_DATA_BLENDING0 58u
#define TH_DATA_BLENDING1 59u
#define TH_DATA_SCALE 60u
#define TH_DATA_RENDERMODE 61u
#define TH_DATA_RENDERAMT 62u
#define TH_DATA_RENDERCOLOR 63u
#define TH_DATA_RENDERFX 64u
#define TH_DATA_HEALTH 65u
#define TH_DATA_MAX_HEALTH 66u
#define TH_DATA_FRAGS 67u
#define TH_DATA_WEAPONS 68u
#define TH_DATA_TAKEDAMAGE 69u
#define TH_DATA_DEADFLAG 70u
#define TH_DATA_BUTTON 71u
#define TH_DATA_OLDBUTTONS 72u
#define TH_DATA_IMPULSE 73u
#define TH_DATA_DMG_INFLICTOR 74u
#define TH_DATA_AIMENT 75u
#define TH_DATA_OWNER 76u
#define TH_DATA_GROUNDENTITY 77u
#define TH_DATA_SPAWNFLAGS 78u
#define TH_DATA_FLAGS 79u
#define TH_DATA_COLORMAP 80u
#define TH_DATA_TEAM 81u
#define TH_DATA_PLAYERCLASS 82u
#define TH_DATA_GROUPINFO 83u
#define TH_DATA_TELEPORT_TIME 84u
#define TH_DATA_ARMORVALUE 85u
#define TH_DATA_ARMORTYPE 86u
#define TH_DATA_WATERLEVEL 87u
#define TH_DATA_WATERTYPE 88u
#define TH_DATA_DMG_TAKE 89u
#define TH_DATA_DMG_SAVE 90u
#define TH_DATA_DMG 91u
#define TH_DATA_DMGTIME 92u
#define TH_DATA_SPEED 93u
#define TH_DATA_AIR_FINISHED 94u
#define TH_DATA_PAIN_FINISHED 95u
#define TH_DATA_RADSUIT_FINISHED 96u
#define TH_DATA_MAXSPEED 97u
#define TH_DATA_FOV 98u
#define TH_DATA_WEAPONANIM 99u
#define TH_DATA_PUSHMSEC 100u
#define TH_DATA_IN_DUCK 101u
#define TH_DATA_TIME_STEP_SOUND 102u
#define TH_DATA_SWIM_TIME 103u
#define TH_DATA_DUCK_TIME 104u
#define TH_DATA_STEP_LEFT 105u
#define TH_DATA_FALL_VELOCITY 106u
#define TH_DATA_GAMESTATE 107u
#define TH_DATA_IUSER1 108u
#define TH_DATA_IUSER2 109u
#define TH_DATA_IUSER3 110u
#define TH_DATA_IUSER4 111u
#define TH_DATA_FUSER1 112u
#define TH_DATA_FUSER2 113u
#define TH_DATA_FUSER3 114u
#define TH_DATA_FUSER4 115u
#define TH_DATA_VUSER1 116u
#define TH_DATA_VUSER2 117u
#define TH_DATA_VUSER3 118u
#define TH_DATA_VUSER4 119u
#define TH_DATA_MONEY 1000u
#define TH_DATA_DEATHS 1001u
#define TH_DATA_TEAM_KILLS 1002u
#define TH_DATA_HOSTAGES_KILLED 1003u
#define TH_DATA_PLAYER_TEAM 1004u
#define TH_DATA_IS_VIP 1005u
#define TH_DATA_ESCAPED 1006u
#define TH_DATA_TEAM_CHANGED 1007u
#define TH_DATA_RECEIVES_NO_MONEY_NEXT_ROUND 1008u
#define TH_DATA_JUST_KILLED_TEAMMATE 1009u
#define TH_DATA_PUNISHED_FOR_TK 1010u
#define TH_DATA_USER_ID 1011u
#define TH_DATA_DOMINATED 1012u
#define TH_DATA_MODEL_NAME 1013u
#define TH_DATA_ARMOR_TYPE 1014u
#define TH_DATA_HAS_DEFUSER 1015u
#define TH_DATA_HAS_NIGHTVISION 1016u
#define TH_DATA_NIGHT_VISION_ON 1017u
#define TH_DATA_HAS_C4 1018u
#define TH_DATA_HAS_PRIMARY 1019u
#define TH_DATA_OWNS_SHIELD 1020u
#define TH_DATA_SHIELD_DRAWN 1021u
#define TH_DATA_LONG_JUMP 1022u
#define TH_DATA_INFINITE_RESERVE 1023u
#define TH_DATA_ACTIVE_ITEM 1024u
#define TH_DATA_LAST_ITEM 1025u
#define TH_DATA_CLIENT_ACTIVE_ITEM 1026u
#define TH_DATA_ITEM_SLOT1 1027u
#define TH_DATA_ITEM_SLOT2 1028u
#define TH_DATA_ITEM_SLOT3 1029u
#define TH_DATA_ITEM_SLOT4 1030u
#define TH_DATA_ITEM_SLOT5 1031u
#define TH_DATA_AMMO_338MAGNUM 1032u
#define TH_DATA_AMMO_762NATO 1033u
#define TH_DATA_AMMO_556NATOBOX 1034u
#define TH_DATA_AMMO_556NATO 1035u
#define TH_DATA_AMMO_BUCKSHOT 1036u
#define TH_DATA_AMMO_45ACP 1037u
#define TH_DATA_AMMO_57MM 1038u
#define TH_DATA_AMMO_50AE 1039u
#define TH_DATA_AMMO_357SIG 1040u
#define TH_DATA_AMMO_9MM 1041u
#define TH_DATA_AMMO_FLASHBANG 1042u
#define TH_DATA_AMMO_HEGRENADE 1043u
#define TH_DATA_AMMO_SMOKEGRENADE 1044u
#define TH_DATA_AMMO_C4 1045u
#define TH_DATA_NEXT_ATTACK 1046u
#define TH_DATA_CAN_SHOOT 1047u
#define TH_DATA_VELOCITY_MODIFIER 1048u
#define TH_DATA_PLAYER_FALL_VELOCITY 1049u
#define TH_DATA_LAST_HIT_GROUP 1050u
#define TH_DATA_BLOOD_COLOR 1051u
#define TH_DATA_PENETRATION_LEVEL 1052u
#define TH_DATA_WEAPON_VOLUME 1053u
#define TH_DATA_WEAPON_FLASH 1054u
#define TH_DATA_EJECT_BRASS 1055u
#define TH_DATA_LAST_ZOOM 1056u
#define TH_DATA_RESUME_ZOOM 1057u
#define TH_DATA_NEW_MOVEMENT 1058u
#define TH_DATA_ON_TRAIN 1059u
#define TH_DATA_TANK 1060u
#define TH_DATA_IS_DEFUSING 1061u
#define TH_DATA_BOMB_TARGET 1062u
#define TH_DATA_ZOOM_FOV 1063u
#define TH_DATA_HIDE_HUD 1064u
#define TH_DATA_FLASH_BATTERY 1065u
#define TH_DATA_FLASH_LIGHT_TIME 1066u
#define TH_DATA_PROGRESS_START 1067u
#define TH_DATA_PROGRESS_END 1068u
#define TH_DATA_BLIND_UNTIL 1069u
#define TH_DATA_BLIND_START 1070u
#define TH_DATA_BLIND_HOLD 1071u
#define TH_DATA_BLIND_FADE 1072u
#define TH_DATA_BLIND_ALPHA 1073u
#define TH_DATA_DROWN_DAMAGE 1074u
#define TH_DATA_DROWN_RESTORED 1075u
#define TH_DATA_TIME_DAMAGE_LAST 1076u
#define TH_DATA_RESPAWN_AT 1077u
#define TH_DATA_DEAD_TIME 1078u
#define TH_DATA_DEATH_THINK 1079u
#define TH_DATA_NUM_SPAWNS 1080u
#define TH_DATA_NOT_KILLED 1081u
#define TH_DATA_SPAWN_PROTECTION_END 1082u
#define TH_DATA_SUICIDE_TIME 1083u
#define TH_DATA_JOINING_STATE 1084u
#define TH_DATA_JUST_CONNECTED 1085u
#define TH_DATA_MENU 1086u
#define TH_DATA_VGUI_MENUS 1087u
#define TH_DATA_SHOW_HINTS 1088u
#define TH_DATA_AUTO_WEAPON_SWITCH 1089u
#define TH_DATA_MISSION_BRIEFING 1090u
#define TH_DATA_INTRO_CAMERA 1091u
#define TH_DATA_INTRO_CAMERA_TIME 1092u
#define TH_DATA_DISPLAY_HISTORY 1093u
#define TH_DATA_OBSERVER_TARGET 1094u
#define TH_DATA_OBSERVER_LAST_MODE 1095u
#define TH_DATA_OBSERVER_WEAPON 1096u
#define TH_DATA_OBSERVER_AUTO_DIRECTOR 1097u
#define TH_DATA_OBSERVER_C4_STATE 1098u
#define TH_DATA_OBSERVER_HAS_DEFUSER 1099u
#define TH_DATA_WAS_FOLLOWING 1100u
#define TH_DATA_NEXT_FOLLOW_TIME 1101u
#define TH_DATA_NEXT_OBSERVER_INPUT 1102u
#define TH_DATA_CAN_SWITCH_OBSERVER_MODES 1103u
#define TH_DATA_OBSERVER_LOCKED 1104u
#define TH_DATA_BUTTON_LAST 1105u
#define TH_DATA_BUTTON_PRESSED 1106u
#define TH_DATA_BUTTON_RELEASED 1107u
#define TH_DATA_LAST_MOVEMENT 1108u
#define TH_DATA_IDLE_CHECK_TIME 1109u
#define TH_DATA_OLD_VIEW_ANGLE_X 1110u
#define TH_DATA_OLD_VIEW_ANGLE_Y 1111u
#define TH_DATA_OLD_VIEW_ANGLE_Z 1112u
#define TH_DATA_RANDOM_SEED 1113u
#define TH_DATA_NEXT_RADIO_TIME 1114u
#define TH_DATA_RADIO_MESSAGES 1115u
#define TH_DATA_IGNORE_RADIO 1116u
#define TH_DATA_IGNORE_CHAT 1117u
#define TH_DATA_AUTO_FOLLOW_TIME 1118u
#define TH_DATA_CURRENT_KICK_VOTE 1119u
#define TH_DATA_NEXT_VOTE_TIME 1120u
#define TH_DATA_MAP_VOTE 1121u
#define TH_DATA_TIME_CHECK_ALLOWED 1122u
#define TH_DATA_CUSTOM_SPRAY_FRAMES 1123u
#define TH_DATA_NEXT_DECAL_TIME 1124u
#define TH_DATA_NEXT_STATUS_BAR_TIME 1125u
#define TH_DATA_STATUS_BAR_HIDE_TIME 1126u
#define TH_DATA_NEXT_SIGNALS_TIME 1127u
#define TH_DATA_GAME_HUD_INITIALIZED 1128u
#define TH_DATA_INIT_HUD 1129u
#define TH_DATA_WEAPON_DATA_SENT 1130u
#define TH_DATA_LOCATION 1131u
#define TH_DATA_LOCATION_TIME 1132u
#define TH_DATA_NEW_NAME 1133u
#define TH_DATA_STATUS_BAR_STRING 1134u
#define TH_DATA_STATUS_BAR_STATE_1 1135u
#define TH_DATA_STATUS_BAR_STATE_2 1136u
#define TH_DATA_STATUS_BAR_STATE_3 1137u
#define TH_DATA_STATUS_BAR_STATE_4 1138u
#define TH_DATA_ANIM_EXTENSION 1139u
#define TH_DATA_GAIT_SEQUENCE_NUMBER 1140u
#define TH_DATA_GAIT_FRAME 1141u
#define TH_DATA_GAIT_YAW 1142u
#define TH_DATA_GAIT_MOVEMENT 1143u
#define TH_DATA_ANIM_YAW 1144u
#define TH_DATA_ANIM_PITCH 1145u
#define TH_DATA_YAW_MODIFIER 1146u
#define TH_DATA_ACTIVITY 1147u
#define TH_DATA_IDEAL_ACTIVITY 1148u
#define TH_DATA_SEQUENCE_FINISHED 1149u
#define TH_DATA_SEQUENCE_LOOPS 1150u
#define TH_DATA_ANIM_FRAME_RATE 1151u
#define TH_DATA_FLINCH_TIME 1152u
#define TH_DATA_LAST_FIRED 1153u
#define TH_DATA_THROW_DIRECTION 1154u
#define TH_DATA_PLAYER_MODEL_INDEX 1155u
#define TH_DATA_HEADSHOT_KILLED 1156u
#define TH_DATA_HIGH_DAMAGE 1157u
#define TH_DATA_KILLED_BY_BOMB 1158u
#define TH_DATA_KILLED_BY_GRENADE 1159u
#define TH_DATA_BLAST_VECTOR_X 1160u
#define TH_DATA_BLAST_VECTOR_Y 1161u
#define TH_DATA_BLAST_VECTOR_Z 1162u
#define TH_DATA_TIME_BASED_DAMAGE_1 1163u
#define TH_DATA_TIME_BASED_DAMAGE_2 1164u
#define TH_DATA_TIME_BASED_DAMAGE_3 1165u
#define TH_DATA_TIME_BASED_DAMAGE_4 1166u
#define TH_DATA_TIME_BASED_DAMAGE_5 1167u
#define TH_DATA_TIME_BASED_DAMAGE_6 1168u
#define TH_DATA_TIME_BASED_DAMAGE_7 1169u
#define TH_DATA_TIME_BASED_DAMAGE_8 1170u
#define TH_DATA_TIME_BASED_DAMAGE_LAST_TICK 1171u
#define TH_DATA_LAST_ATTACKED_TEAMMATE_TIME 1172u
#define TH_DATA_SPAWN_PROTECTION_EFFECTS 1173u
#define TH_DATA_CLIENT_HEALTH 1174u
#define TH_DATA_CLIENT_BATTERY 1175u
#define TH_DATA_CLIENT_HIDE_HUD 1176u
#define TH_DATA_CLIENT_FOV 1177u
#define TH_DATA_HUD_DAMAGE 1178u
#define TH_DATA_DAMAGE_TYPE 1179u
#define TH_DATA_TRAIN 1180u
#define TH_DATA_GEIGER_RANGE_PREV 1181u
#define TH_DATA_LAST_ACCOUNT 1182u
#define TH_DATA_LAST_CLIENT_HEALTH 1183u
#define TH_DATA_GEIGER_RANGE 1184u
#define TH_DATA_GEIGER_DELAY 1185u
#define TH_DATA_NEXT_RADAR_UPDATE 1186u
#define TH_DATA_NEXT_ACCOUNT_HEALTH_UPDATE 1187u
#define TH_DATA_LAST_RADAR_ORIGIN_X 1188u
#define TH_DATA_LAST_RADAR_ORIGIN_Y 1189u
#define TH_DATA_LAST_RADAR_ORIGIN_Z 1190u
#define TH_DATA_WEAPON_HUD_SENT 1191u
#define TH_DATA_FULL_UPDATE_TIME 1192u
#define TH_DATA_NIGHT_VISION_TIME 1193u
#define TH_DATA_LIST_MAPS_TIME 1194u
#define TH_DATA_VOTE_MAP_TIME 1195u
#define TH_DATA_LIST_PLAYERS_TIME 1196u
#define TH_DATA_VOTE_TIME 1197u
#define TH_DATA_LAST_TALK_TIME 1198u
#define TH_DATA_LAST_SAY_TIME 1199u
#define TH_DATA_LAST_SAY_TEAM_TIME 1200u
#define TH_DATA_SIGNALS 1201u
#define TH_DATA_SIGNAL_STATE 1202u
#define TH_DATA_HINTS_QUEUED 1203u
#define TH_DATA_HINT_END_TIME 1204u
#define TH_DATA_AUTOBUY_STRING 1205u
#define TH_DATA_REBUY_STRING 1206u
#define TH_DATA_IN_REBUY 1207u
#define TH_DATA_MOVEMENT_VERSION 1208u
#define TH_DATA_CARRIED_ITEM_ID_1 1209u
#define TH_DATA_CARRIED_ITEM_ID_2 1210u
#define TH_DATA_CARRIED_ITEM_ID_3 1211u
#define TH_DATA_CARRIED_ITEM_ID_4 1212u
#define TH_DATA_WEAPON_OWNER 2000u
#define TH_DATA_NEXT_ITEM 2001u
#define TH_DATA_WEAPON_ID 2002u
#define TH_DATA_CLIP 2003u
#define TH_DATA_DEFAULT_AMMO 2004u
#define TH_DATA_PRIMARY_AMMO_TYPE 2005u
#define TH_DATA_SECONDARY_AMMO_TYPE 2006u
#define TH_DATA_CLIENT_CLIP 2007u
#define TH_DATA_CLIENT_WEAPON_STATE 2008u
#define TH_DATA_WEAPON_STATE 2009u
#define TH_DATA_ITEM_MAX_SPEED 2010u
#define TH_DATA_NEXT_PRIMARY_ATTACK 2011u
#define TH_DATA_NEXT_SECONDARY_ATTACK 2012u
#define TH_DATA_TIME_WEAPON_IDLE 2013u
#define TH_DATA_NEXT_RELOAD 2014u
#define TH_DATA_LAST_FIRE 2015u
#define TH_DATA_LAST_FIRE_TIME 2016u
#define TH_DATA_DECREASE_SHOTS_FIRED 2017u
#define TH_DATA_SHOTS_FIRED 2018u
#define TH_DATA_DELAY_FIRE 2019u
#define TH_DATA_IN_RELOAD 2020u
#define TH_DATA_IN_SPECIAL_RELOAD 2021u
#define TH_DATA_FIRE_ON_EMPTY 2022u
#define TH_DATA_PLAY_EMPTY_SOUND 2023u
#define TH_DATA_ACCURACY 2024u
#define TH_DATA_GLOCK18_SHOOT 2025u
#define TH_DATA_GLOCK18_SHOTS_FIRED 2026u
#define TH_DATA_FAMAS_SHOOT 2027u
#define TH_DATA_FAMAS_SHOTS_FIRED 2028u
#define TH_DATA_BURST_SPREAD 2029u
#define TH_DATA_SWING 2030u
#define TH_DATA_DIRECTION 2031u
#define TH_DATA_START_THROW 2032u
#define TH_DATA_RELEASE_THROW 2033u
#define TH_DATA_STARTED_ARMING 2034u
#define TH_DATA_ARMED_TIME 2035u
#define TH_DATA_BOMB_PLACED_ANIMATION 2036u
#define TH_DATA_ITEM_SLOT 2037u
#define TH_DATA_ITEM_POSITION 2038u
#define TH_DATA_ITEM_FLAGS 2039u
#define TH_DATA_ITEM_WEIGHT 2040u
#define TH_DATA_MAX_CLIP 2041u
#define TH_DATA_MAX_AMMO1 2042u
#define TH_DATA_MAX_AMMO2 2043u
#define TH_RULE_FREEZE_PERIOD 0u
#define TH_RULE_BOMB_DROPPED 1u
#define TH_RULE_BOMB_PLANTED 2u
#define TH_RULE_TARGET_BOMBED 3u
#define TH_RULE_BOMB_DEFUSED 4u
#define TH_RULE_C4_TIMER 5u
#define TH_RULE_C4_PLAYER_INDEX 6u
#define TH_RULE_ROUND_TIME 7u
#define TH_RULE_FREEZE_TIME 8u
#define TH_RULE_ROUND_TIME_SECONDS 9u
#define TH_RULE_ROUND_START_TIME 10u
#define TH_RULE_ROUND_START_TIME_REAL 11u
#define TH_RULE_RESTART_ROUND_TIME 12u
#define TH_RULE_HOSTAGES_RESCUED 13u
#define TH_RULE_WIN_STATUS 14u
#define TH_RULE_CT_WINS 15u
#define TH_RULE_T_WINS 16u
#define TH_RULE_ACCOUNT_CT 17u
#define TH_RULE_ACCOUNT_T 18u
#define TH_RULE_LOSER_BONUS 19u
#define TH_RULE_CONSECUTIVE_CT_LOSES 20u
#define TH_RULE_CONSECUTIVE_T_LOSES 21u
#define TH_RULE_NUM_CT 22u
#define TH_RULE_NUM_T 23u
#define TH_RULE_NUM_SPAWNABLE_CT 24u
#define TH_RULE_NUM_SPAWNABLE_T 25u
#define TH_RULE_LIMIT_TEAMS 26u
#define TH_RULE_UNBALANCED_ROUNDS 27u
#define TH_RULE_NUM_ESCAPERS 28u
#define TH_RULE_HAVE_ESCAPED 29u
#define TH_RULE_NUM_ESCAPE_ROUNDS 30u
#define TH_RULE_COMPLETE_RESET 31u
#define TH_RULE_MAX_IDLE_PERIOD 32u
#define TH_RULE_GAME_OVER 33u
#define TH_RULE_GAME_STARTED 34u
#define TH_RULE_NEEDED_PLAYERS 35u
#define TH_RULE_INTERMISSION_START 36u
#define TH_RULE_INTERMISSION_END 37u
#define TH_RULE_END_INTERMISSION_BUTTON 38u
#define TH_RULE_GAME_START_TIME 39u
#define TH_RULE_TOTAL_ROUNDS_PLAYED 40u
#define TH_RULE_MAX_ROUNDS 41u
#define TH_RULE_MAX_ROUNDS_WON 42u
#define TH_RULE_ROUND_WIN_DIFFERENCE 43u
#define TH_RULE_TIME_LIMIT 44u
#define TH_RULE_NEXT_PERIODIC_THINK 45u
#define TH_RULE_ALLOW_SPECTATORS_SENT 46u
#define TH_RULE_FORCE_CAMERA 47u
#define TH_RULE_FORCE_CHASE_CAM 48u
#define TH_RULE_FADE_TO_BLACK 49u
#define TH_RULE_MAP_CAMERAS 50u
#define TH_RULE_MAP_HAS_BOMB_TARGET 51u
#define TH_RULE_MAP_HAS_BOMB_ZONE 52u
#define TH_RULE_MAP_HAS_BUY_ZONE 53u
#define TH_RULE_MAP_HAS_RESCUE_ZONE 54u
#define TH_RULE_MAP_HAS_ESCAPE_ZONE 55u
#define TH_RULE_MAP_HAS_VIP_SAFETY_ZONE 56u
#define TH_RULE_TOTAL_GUN_COUNT 57u
#define TH_RULE_TOTAL_GRENADE_COUNT 58u
#define TH_RULE_TOTAL_ARMOUR_COUNT 59u
#define TH_RULE_VIP 60u
#define TH_RULE_CONSECUTIVE_VIP 61u
#define TH_RULE_LAST_VIP_PICK 62u
#define TH_RULE_VIP_QUEUE1 63u
#define TH_RULE_VIP_QUEUE2 64u
#define TH_RULE_VIP_QUEUE3 65u
#define TH_RULE_VIP_QUEUE4 66u
#define TH_RULE_VIP_QUEUE5 67u
#define TH_RULE_SPAWN_POINTS 68u
#define TH_RULE_LAST_CT_SPAWN 69u
#define TH_RULE_LAST_T_SPAWN 70u
#define TH_RULE_CT_CANT_BUY 71u
#define TH_RULE_T_CANT_BUY 72u
#define TH_RULE_BOMB_RADIUS 73u
#define TH_RULE_PLANT_C4_ANYWHERE 74u
#define TH_RULE_JUMP_HEIGHT 75u
#define TH_RULE_STORED_SPECTATOR_VALUE 76u
#define TH_RULE_TRAINING 77u
#define TH_RULE_TRAINING_FILL_ACCOUNT_TIME 78u
#define TH_RULE_TRAINING_IN_BUY_AREA 79u
#define TH_RULE_TRAINING_VISITED_BUY_AREA 80u
#define TH_RULE_TRAINING_VGUI_MENUS 81u
#define TH_RULE_MAP_VOTES_1 82u
#define TH_RULE_MAP_VOTES_2 83u
#define TH_RULE_MAP_VOTES_3 84u
#define TH_RULE_MAP_VOTES_4 85u
#define TH_RULE_MAP_VOTES_5 86u
#define TH_RULE_MAP_VOTES_6 87u
#define TH_RULE_MAP_VOTES_7 88u
#define TH_RULE_MAP_VOTES_8 89u
#define TH_RULE_MAP_VOTES_9 90u
#define TH_RULE_MAP_VOTES_10 91u
#define TH_RULE_MAP_VOTES_11 92u
#define TH_RULE_MAP_VOTES_12 93u
#define TH_RULE_MAP_VOTES_13 94u
#define TH_RULE_MAP_VOTES_14 95u
#define TH_RULE_MAP_VOTES_15 96u
#define TH_RULE_MAP_VOTES_16 97u
#define TH_RULE_MAP_VOTES_17 98u
#define TH_RULE_MAP_VOTES_18 99u
#define TH_RULE_MAP_VOTES_19 100u
#define TH_RULE_MAP_VOTES_20 101u
#define TH_RULE_MAP_VOTES_21 102u
#define TH_RULE_MAP_VOTES_22 103u
#define TH_RULE_MAP_VOTES_23 104u
#define TH_RULE_MAP_VOTES_24 105u
#define TH_RULE_MAP_VOTES_25 106u
#define TH_RULE_MAP_VOTES_26 107u
#define TH_RULE_MAP_VOTES_27 108u
#define TH_RULE_MAP_VOTES_28 109u
#define TH_RULE_MAP_VOTES_29 110u
#define TH_RULE_MAP_VOTES_30 111u
#define TH_RULE_MAP_VOTES_31 112u
#define TH_RULE_MAP_VOTES_32 113u
#define TH_RULE_MAP_VOTES_33 114u
#define TH_RULE_MAP_VOTES_34 115u
#define TH_RULE_MAP_VOTES_35 116u
#define TH_RULE_MAP_VOTES_36 117u
#define TH_RULE_MAP_VOTES_37 118u
#define TH_RULE_MAP_VOTES_38 119u
#define TH_RULE_MAP_VOTES_39 120u
#define TH_RULE_MAP_VOTES_40 121u
#define TH_RULE_MAP_VOTES_41 122u
#define TH_RULE_MAP_VOTES_42 123u
#define TH_RULE_MAP_VOTES_43 124u
#define TH_RULE_MAP_VOTES_44 125u
#define TH_RULE_MAP_VOTES_45 126u
#define TH_RULE_MAP_VOTES_46 127u
#define TH_RULE_MAP_VOTES_47 128u
#define TH_RULE_MAP_VOTES_48 129u
#define TH_RULE_MAP_VOTES_49 130u
#define TH_RULE_MAP_VOTES_50 131u
#define TH_RULE_MAP_VOTES_51 132u
#define TH_RULE_MAP_VOTES_52 133u
#define TH_RULE_MAP_VOTES_53 134u
#define TH_RULE_MAP_VOTES_54 135u
#define TH_RULE_MAP_VOTES_55 136u
#define TH_RULE_MAP_VOTES_56 137u
#define TH_RULE_MAP_VOTES_57 138u
#define TH_RULE_MAP_VOTES_58 139u
#define TH_RULE_MAP_VOTES_59 140u
#define TH_RULE_MAP_VOTES_60 141u
#define TH_RULE_MAP_VOTES_61 142u
#define TH_RULE_MAP_VOTES_62 143u
#define TH_RULE_MAP_VOTES_63 144u
#define TH_RULE_MAP_VOTES_64 145u
#define TH_RULE_MAP_VOTES_65 146u
#define TH_RULE_MAP_VOTES_66 147u
#define TH_RULE_MAP_VOTES_67 148u
#define TH_RULE_MAP_VOTES_68 149u
#define TH_RULE_MAP_VOTES_69 150u
#define TH_RULE_MAP_VOTES_70 151u
#define TH_RULE_MAP_VOTES_71 152u
#define TH_RULE_MAP_VOTES_72 153u
#define TH_RULE_MAP_VOTES_73 154u
#define TH_RULE_MAP_VOTES_74 155u
#define TH_RULE_MAP_VOTES_75 156u
#define TH_RULE_MAP_VOTES_76 157u
#define TH_RULE_MAP_VOTES_77 158u
#define TH_RULE_MAP_VOTES_78 159u
#define TH_RULE_MAP_VOTES_79 160u
#define TH_RULE_MAP_VOTES_80 161u
#define TH_RULE_MAP_VOTES_81 162u
#define TH_RULE_MAP_VOTES_82 163u
#define TH_RULE_MAP_VOTES_83 164u
#define TH_RULE_MAP_VOTES_84 165u
#define TH_RULE_MAP_VOTES_85 166u
#define TH_RULE_MAP_VOTES_86 167u
#define TH_RULE_MAP_VOTES_87 168u
#define TH_RULE_MAP_VOTES_88 169u
#define TH_RULE_MAP_VOTES_89 170u
#define TH_RULE_MAP_VOTES_90 171u
#define TH_RULE_MAP_VOTES_91 172u
#define TH_RULE_MAP_VOTES_92 173u
#define TH_RULE_MAP_VOTES_93 174u
#define TH_RULE_MAP_VOTES_94 175u
#define TH_RULE_MAP_VOTES_95 176u
#define TH_RULE_MAP_VOTES_96 177u
#define TH_RULE_MAP_VOTES_97 178u
#define TH_RULE_MAP_VOTES_98 179u
#define TH_RULE_MAP_VOTES_99 180u
#define TH_RULE_MAP_VOTES_100 181u

/* Hook handlers. A pre handler gets a zero prev. A post handler gets the value so far:
 * prev.b for a bool hook, prev.u for a u32 hook, and zero for a hook with no return. */
/* Hooks not in ABI v1, and why:
 *   Net.precache_model (not exposed by gs-mod's Registrar)
 *   GameDll.client_connect (not exposed by gs-mod's Registrar)
 *   GameDll.pmove_settings (args or return have no C form)
 *   GameDll.inconsistent_file (args or return have no C form)
 *   GameDll.player_customization (not exposed by gs-mod's Registrar)
 *   Net.precache_sound (not exposed by gs-mod's Registrar)
 *   Net.precache_generic (not exposed by gs-mod's Registrar)
 *   Net.precache_event (not exposed by gs-mod's Registrar)
 *   GameDll.game_init (not exposed by gs-mod's Registrar)
 *   GameDll.next_player_move (args or return have no C form)
 *   GameDll.create_baseline (args or return have no C form)
 *   GameDll.console_command (args or return have no C form)
 *   GameDll.client_data (args or return have no C form)
 *   GameDll.get_weapon_data (args or return have no C form)
 *   GameDll.release_entity_private_data (not exposed by gs-mod's Registrar)
 *   GameDll.client_user_info_changed (args or return have no C form)
 *   GameDll.setup_visibility (args or return have no C form)
 *   Combat.use_entity (Rust and Lua plugins only)
 *   Combat.trace_attack (Rust and Lua plugins only)
 *   Combat.take_damage (Rust and Lua plugins only)
 *   Combat.killed (Rust and Lua plugins only)
 *   Combat.take_health (Rust and Lua plugins only)
 *   Combat.add_points (Rust and Lua plugins only)
 *   Combat.add_points_to_team (Rust and Lua plugins only)
 *   Combat.add_account (Rust and Lua plugins only)
 *   Combat.player_spawn (Rust and Lua plugins only)
 *   Combat.round_respawn (Rust and Lua plugins only)
 *   Combat.give_default_items (Rust and Lua plugins only)
 *   Combat.select_spawn_point (Rust and Lua plugins only)
 *   Combat.set_spawn_protection (Rust and Lua plugins only)
 *   Combat.remove_spawn_protection (Rust and Lua plugins only)
 *   Combat.set_animation (Rust and Lua plugins only)
 *   Combat.pain (Rust and Lua plugins only)
 *   Combat.death_sound (Rust and Lua plugins only)
 *   Combat.disappear (Rust and Lua plugins only)
 *   Combat.player_death_think (Rust and Lua plugins only)
 *   Combat.take_damage_impulse (Rust and Lua plugins only)
 *   Combat.check_time_based_damage (Rust and Lua plugins only)
 *   Combat.blind (Rust and Lua plugins only)
 *   Combat.player_blind (Rust and Lua plugins only)
 *   Combat.set_user_info_model (Rust and Lua plugins only)
 *   Combat.set_user_info_name (Rust and Lua plugins only)
 *   Combat.make_vip (Rust and Lua plugins only)
 *   Combat.make_bomber (Rust and Lua plugins only)
 *   Combat.get_into_game (Rust and Lua plugins only)
 *   Combat.switch_team (Rust and Lua plugins only)
 *   Combat.can_switch_team (Rust and Lua plugins only)
 *   Combat.joining_think (Rust and Lua plugins only)
 *   Combat.drop_idle_player (Rust and Lua plugins only)
 *   Combat.choose_appearance (Rust and Lua plugins only)
 *   Combat.choose_team (Rust and Lua plugins only)
 *   Combat.spawn_equip (Rust and Lua plugins only)
 *   Combat.reset_max_speed (Rust and Lua plugins only)
 *   Combat.precache (Rust and Lua plugins only)
 *   Combat.update_client_data (Rust and Lua plugins only)
 *   Combat.impulse_commands (Rust and Lua plugins only)
 *   Combat.start_observer (Rust and Lua plugins only)
 *   Combat.start_death_cam (Rust and Lua plugins only)
 *   Combat.observer_is_valid_target (Rust and Lua plugins only)
 *   Combat.observer_set_mode (Rust and Lua plugins only)
 *   Combat.observer_find_next_player (Rust and Lua plugins only)
 *   Combat.observer_think (Rust and Lua plugins only)
 *   Combat.update_status_bar (Rust and Lua plugins only)
 *   Combat.get_force_camera (Rust and Lua plugins only)
 *   Combat.radius_flash_trace_line (Rust and Lua plugins only)
 *   Combat.add_player_item (Rust and Lua plugins only)
 *   Combat.remove_player_item (Rust and Lua plugins only)
 *   Combat.give_ammo (Rust and Lua plugins only)
 *   Combat.give_named_item (Rust and Lua plugins only)
 *   Combat.give_shield (Rust and Lua plugins only)
 *   Combat.has_restrict_item (Rust and Lua plugins only)
 *   Combat.drop_player_item (Rust and Lua plugins only)
 *   Combat.drop_shield (Rust and Lua plugins only)
 *   Combat.remove_all_items (Rust and Lua plugins only)
 *   Combat.can_have_player_item (Rust and Lua plugins only)
 *   Combat.dead_player_weapons (Rust and Lua plugins only)
 *   Combat.player_got_weapon (Rust and Lua plugins only)
 *   Combat.should_switch_weapon (Rust and Lua plugins only)
 *   Combat.get_next_best_weapon (Rust and Lua plugins only)
 *   Combat.remove_guns (Rust and Lua plugins only)
 *   Combat.give_c4 (Rust and Lua plugins only)
 *   Combat.buy_gun_ammo (Rust and Lua plugins only)
 *   Combat.buy_weapon_by_weapon_id (Rust and Lua plugins only)
 *   Combat.buy_item (Rust and Lua plugins only)
 *   Combat.create_weapon_box (Rust and Lua plugins only)
 *   Combat.weaponbox_set_model (Rust and Lua plugins only)
 *   Combat.round_end (Rust and Lua plugins only)
 *   Combat.check_win_conditions (Rust and Lua plugins only)
 *   Combat.restart_round (Rust and Lua plugins only)
 *   Combat.clean_up_map (Rust and Lua plugins only)
 *   Combat.check_map_conditions (Rust and Lua plugins only)
 *   Combat.on_round_freeze_end (Rust and Lua plugins only)
 *   Combat.rules_think (Rust and Lua plugins only)
 *   Combat.balance_teams (Rust and Lua plugins only)
 *   Combat.go_to_intermission (Rust and Lua plugins only)
 *   Combat.change_level (Rust and Lua plugins only)
 *   Combat.rules_server_deactivate (Rust and Lua plugins only)
 *   Combat.fplayer_fall_damage (Rust and Lua plugins only)
 *   Combat.fplayer_can_take_damage (Rust and Lua plugins only)
 *   Combat.rules_player_spawn (Rust and Lua plugins only)
 *   Combat.fplayer_can_respawn (Rust and Lua plugins only)
 *   Combat.get_player_spawn_spot (Rust and Lua plugins only)
 *   Combat.rules_client_user_info_changed (Rust and Lua plugins only)
 *   Combat.player_killed (Rust and Lua plugins only)
 *   Combat.death_notice (Rust and Lua plugins only)
 *   Combat.send_death_message (Rust and Lua plugins only)
 *   Combat.team_full (Rust and Lua plugins only)
 *   Combat.team_stacked (Rust and Lua plugins only)
 *   Combat.can_player_hear_player (Rust and Lua plugins only)
 *   Combat.internal_command (Rust and Lua plugins only)
 *   Combat.install_game_rules (Rust and Lua plugins only)
 *   Combat.can_deploy (Rust and Lua plugins only)
 *   Combat.default_deploy (Rust and Lua plugins only)
 *   Combat.default_reload (Rust and Lua plugins only)
 *   Combat.default_shotgun_reload (Rust and Lua plugins only)
 *   Combat.item_post_frame (Rust and Lua plugins only)
 *   Combat.kick_back (Rust and Lua plugins only)
 *   Combat.send_weapon_anim (Rust and Lua plugins only)
 *   Combat.throw_grenade (Rust and Lua plugins only)
 *   Combat.use_empty (Rust and Lua plugins only)
 *   Combat.defuse_bomb_start (Rust and Lua plugins only)
 *   Combat.defuse_bomb_end (Rust and Lua plugins only)
 *   Combat.explode_he_grenade (Rust and Lua plugins only)
 *   Combat.explode_flashbang (Rust and Lua plugins only)
 *   Combat.explode_smoke_grenade (Rust and Lua plugins only)
 *   Combat.explode_bomb (Rust and Lua plugins only)
 *   Combat.throw_he_grenade (Rust and Lua plugins only)
 *   Combat.throw_flashbang (Rust and Lua plugins only)
 *   Combat.throw_smoke_grenade (Rust and Lua plugins only)
 *   Combat.plant_bomb (Rust and Lua plugins only)
 *   Combat.is_penetrable_entity (Rust and Lua plugins only)
 *   Combat.fire_bullets (Rust and Lua plugins only)
 *   Combat.fire_buckshots (Rust and Lua plugins only)
 *   Combat.fire_bullets3 (Rust and Lua plugins only)
 *   Combat.clear_multi_damage (Rust and Lua plugins only)
 *   Combat.add_multi_damage (Rust and Lua plugins only)
 *   Combat.apply_multi_damage (Rust and Lua plugins only)
 *   Movement.pm_move (not exposed by gs-mod's Registrar)
 *   Movement.pm_air_move (not exposed by gs-mod's Registrar)
 *   Movement.pm_update_step_sound (not exposed by gs-mod's Registrar)
 *   Movement.pm_ladder_move (not exposed by gs-mod's Registrar)
 *   Movement.pm_water_jump (not exposed by gs-mod's Registrar)
 *   Movement.pm_check_water_jump (not exposed by gs-mod's Registrar)
 *   Movement.pm_jump (not exposed by gs-mod's Registrar)
 *   Movement.pm_duck (not exposed by gs-mod's Registrar)
 *   Movement.pm_un_duck (not exposed by gs-mod's Registrar)
 *   Movement.pm_play_step_sound (not exposed by gs-mod's Registrar)
 *   Movement.pm_air_accelerate (args or return have no C form)
 *   Combat.player_jump (Rust and Lua plugins only)
 *   Combat.player_duck (Rust and Lua plugins only)
 *   Combat.player_radio (Rust and Lua plugins only)
 *   Combat.show_menu (Rust and Lua plugins only)
 *   Combat.show_vgui_menu (Rust and Lua plugins only)
 *   Combat.hint_message_ex (Rust and Lua plugins only)
 *   Combat.reset_sequence_info (Rust and Lua plugins only)
 *   Combat.spawn_head_gib (Rust and Lua plugins only)
 *   Combat.spawn_random_gibs (Rust and Lua plugins only)
 *   Combat.gib_spawn (Rust and Lua plugins only)
 *   Combat.gib_bounce_touch (Rust and Lua plugins only)
 *   Combat.gib_wait_till_land (Rust and Lua plugins only)
 *   Combat.send_say_message (Rust and Lua plugins only)
 *   Combat.bot_manager_on_event (Rust and Lua plugins only)
 *   Net.connect_client (not exposed by gs-mod's Registrar)
 *   Net.check_protocol (not exposed by gs-mod's Registrar)
 *   Net.check_key_info (not exposed by gs-mod's Registrar)
 *   Net.check_ip_restrictions (not exposed by gs-mod's Registrar)
 *   Net.check_user_info (args or return have no C form)
 *   Net.finish_certificate_check (not exposed by gs-mod's Registrar)
 *   Net.client_connected (not exposed by gs-mod's Registrar)
 *   Net.drop_client (not exposed by gs-mod's Registrar)
 *   Net.spawn_command (not exposed by gs-mod's Registrar)
 *   Net.handle_net_command (not exposed by gs-mod's Registrar)
 *   Net.send_serverinfo (not exposed by gs-mod's Registrar)
 *   Net.send_resources (not exposed by gs-mod's Registrar)
 *   Net.server_frame (not exposed by gs-mod's Registrar)
 *   Net.should_send_consistency_list (not exposed by gs-mod's Registrar)
 *   Net.check_consistency_response (not exposed by gs-mod's Registrar)
 *   Net.file_response (not exposed by gs-mod's Registrar)
 *   Net.file_check_command (not exposed by gs-mod's Registrar)
 *   Net.file_checks_done (not exposed by gs-mod's Registrar)
 *   Net.write_voice_codec (not exposed by gs-mod's Registrar)
 *   Engine.precache_model (engine-owned)
 *   Engine.precache_sound (engine-owned)
 *   Engine.precache_generic (engine-owned)
 *   Engine.precache_event (engine-owned)
 *   Ids.get_id_string (args or return have no C form)
 *   Ids.compare_user_id (not exposed by gs-mod's Registrar)
 *   Net.notify_bot_connect (not exposed by gs-mod's Registrar)
 *   Net.create_fake_client (args or return have no C form)
 *   Net.cvar_direct_set (not exposed by gs-mod's Registrar)
 *   Net.con_printf (not exposed by gs-mod's Registrar)
 *   Net.client_printf (args or return have no C form)
 *   Net.preprocess_packet (args or return have no C form)
 *   Net.validate_command (args or return have no C form)
 *   Net.execute_server_string_cmd (args or return have no C form)
 *   Net.sv_start_sound (not exposed by gs-mod's Registrar)
 *   Net.pf_remove (not exposed by gs-mod's Registrar)
 *   Net.ed_alloc (args or return have no C form)
 *   Net.ed_free (not exposed by gs-mod's Registrar)
 *   Net.activate_server (not exposed by gs-mod's Registrar)
 *   Net.add_resource (not exposed by gs-mod's Registrar)
 *   Net.transfer_consistency_info (args or return have no C form)
 *   Net.load_brush_model (args or return have no C form)
 *   Net.load_studio_model (args or return have no C form)
 *   Net.get_entity_init (args or return have no C form)
 *   Net.play_reliable_event (args or return have no C form)
 *   Net.event_playback (args or return have no C form)
 *   Net.write_full_client_update (args or return have no C form)
 *   Net.establish_time_base (args or return have no C form)
 *   Studio.setup_bones (args or return have no C form)
 *   Net.allow_physent (not exposed by gs-mod's Registrar)
 *   GameDll.run_action (args or return have no C form)
 *   Net.set_model (not exposed by gs-mod's Registrar)
 *   Net.set_size (args or return have no C form)
 *   Net.set_origin (args or return have no C form)
 *   Net.set_view (not exposed by gs-mod's Registrar)
 *   Net.light_style (not exposed by gs-mod's Registrar)
 *   Net.static_decal (args or return have no C form)
 *   Net.emit_ambient_sound (args or return have no C form)
 *   Net.set_client_listening (not exposed by gs-mod's Registrar)
 *   Net.is_map_valid (not exposed by gs-mod's Registrar)
 *   Net.alert_message (args or return have no C form)
 *   Net.can_skip_player (not exposed by gs-mod's Registrar)
 *   Net.decal_index (args or return have no C form)
 *   Net.model_index (args or return have no C form)
 *   Net.model_frames (args or return have no C form)
 *   Net.find_entity_by_string (args or return have no C form)
 *   Net.drop_to_floor (args or return have no C form)
 *   Net.find_entity_in_sphere (args or return have no C form)
 *   Net.point_contents (args or return have no C form)
 *   Net.reg_user_msg (args or return have no C form)
 *   Net.info_key_value (args or return have no C form)
 *   Net.player_auth_id (args or return have no C form)
 *   Net.set_serverinfo (not exposed by gs-mod's Registrar)
 *   Net.set_client_key_value (not exposed by gs-mod's Registrar)
 *   Net.set_physics_key_value (not exposed by gs-mod's Registrar)
 *   Net.physics_info_string (args or return have no C form)
 *   Net.set_group_mask (not exposed by gs-mod's Registrar)
 *   Net.find_client_in_pvs (args or return have no C form)
 *   Net.trace_line (args or return have no C form)
 *   Net.trace_hull (args or return have no C form)
 *   Net.trace_model (args or return have no C form)
 *   Net.trace_monster_hull (args or return have no C form)
 *   Net.trace_texture (args or return have no C form)
 *   Net.voice_listening (not exposed by gs-mod's Registrar)
 *   Net.allow_lag_compensation (not exposed by gs-mod's Registrar)
 *   Net.game_description (args or return have no C form)
 *   Net.sys_error (not exposed by gs-mod's Registrar)
 *   Net.add_to_full_pack (args or return have no C form)
 *   Net.check_visibility (not exposed by gs-mod's Registrar)
 *   Net.pm_find_texture_type (args or return have no C form)
 *   Net.set_client_maxspeed (not exposed by gs-mod's Registrar)
 *   Combat.weapon_primary_attack (Rust and Lua plugins only)
 *   Combat.weapon_secondary_attack (Rust and Lua plugins only)
 *   Combat.weapon_reload (Rust and Lua plugins only)
 *   Combat.weapon_idle (Rust and Lua plugins only)
 *   Combat.item_deploy (Rust and Lua plugins only)
 *   Combat.item_holster (Rust and Lua plugins only)
 *   Combat.item_add_to_player (Rust and Lua plugins only)
 *   Combat.item_add_duplicate (Rust and Lua plugins only)
 *   Combat.item_attach_to_player (Rust and Lua plugins only)
 *   Combat.item_drop (Rust and Lua plugins only)
 *   Combat.weapon_play_empty_sound (Rust and Lua plugins only)
 *   Combat.weapon_reset_empty_sound (Rust and Lua plugins only)
 *   Combat.weapon_retire (Rust and Lua plugins only)
 *   Combat.weapon_extract_ammo (Rust and Lua plugins only)
 *   Combat.weapon_extract_clip_ammo (Rust and Lua plugins only)
 *   Combat.item_can_holster (Rust and Lua plugins only)
 *   Combat.item_max_speed (Rust and Lua plugins only)
 *   Combat.item_can_drop (Rust and Lua plugins only)
 *   Combat.item_pre_frame (Rust and Lua plugins only)
 *   Combat.item_respawn (Rust and Lua plugins only)
 *   Combat.entity_restart (Rust and Lua plugins only)
 *   Combat.blood_color (Rust and Lua plugins only)
 *   Combat.trace_bleed (Rust and Lua plugins only)
 *   Combat.object_caps (Rust and Lua plugins only)
 *   Combat.next_target (Rust and Lua plugins only)
 *   Combat.toggle_delay (Rust and Lua plugins only)
 *   Combat.on_controls (Rust and Lua plugins only)
 *   Combat.body_target (Rust and Lua plugins only)
 *   Combat.item_update_client_data (Rust and Lua plugins only)
 *   Combat.is_in_world (Rust and Lua plugins only)
 *   Combat.primary_ammo_index (Rust and Lua plugins only)
 *   Combat.secondary_ammo_index (Rust and Lua plugins only)
 *   Combat.item_slot (Rust and Lua plugins only)
 *   Combat.add_weapon (Rust and Lua plugins only)
 *   Combat.is_useable (Rust and Lua plugins only)
 *   Combat.should_weapon_idle (Rust and Lua plugins only)
 *   Combat.on_touching_weapon (Rust and Lua plugins only)
 *   Combat.is_weapon (Rust and Lua plugins only)
 *   Combat.activate (Rust and Lua plugins only)
 *   Combat.set_object_collision_box (Rust and Lua plugins only)
 *   Combat.is_triggered (Rust and Lua plugins only)
 *   Combat.is_moving (Rust and Lua plugins only)
 *   Combat.bsp_model_question (Rust and Lua plugins only)
 *   Combat.has_target (Rust and Lua plugins only)
 *   Combat.is_net_client (Rust and Lua plugins only)
 *   Combat.team_id (Rust and Lua plugins only)
 *   Combat.ear_position (Rust and Lua plugins only)
 *   Combat.should_fade_on_death (Rust and Lua plugins only)
 *   Combat.fvec_visible (Rust and Lua plugins only)
 *   Combat.classify (Rust and Lua plugins only)
 *   Combat.gun_position (Rust and Lua plugins only)
 *   Combat.is_alive (Rust and Lua plugins only)
 *   Combat.is_player (Rust and Lua plugins only)
 *   Combat.is_bot (Rust and Lua plugins only)
 *   Combat.center (Rust and Lua plugins only)
 *   Combat.eye_position (Rust and Lua plugins only)
 */
typedef ThStatus (*ThHandler_Think)(void *user, ThEng *eng, uint16_t ent, ThValue prev);
typedef ThStatus (*ThHandler_StartFrame)(void *user, ThEng *eng, ThValue prev);
typedef ThStatus (*ThHandler_Touch)(void *user, ThEng *eng, uint16_t touched, uint16_t other, ThValue prev);
typedef ThStatus (*ThHandler_Blocked)(void *user, ThEng *eng, uint16_t pusher, uint16_t other, ThValue prev);
typedef ThStatus (*ThHandler_KeyValue)(void *user, ThEng *eng, uint16_t ent, ThStr key, ThStr value, ThValue prev);
typedef ThStatus (*ThHandler_Spawn)(void *user, ThEng *eng, uint16_t ent, ThValue prev);
typedef ThStatus (*ThHandler_ServerActivate)(void *user, ThEng *eng, uint8_t max_clients, ThValue prev);
typedef ThStatus (*ThHandler_ClientCommand)(void *user, ThEng *eng, uint16_t ent, ThStr cmd, ThValue prev);
typedef ThStatus (*ThHandler_ClientPutInServer)(void *user, ThEng *eng, uint16_t ent, ThValue prev);
typedef ThStatus (*ThHandler_ClientDisconnect)(void *user, ThEng *eng, uint16_t ent, ThValue prev);
typedef ThStatus (*ThHandler_ServerDeactivate)(void *user, ThEng *eng, ThValue prev);
typedef ThStatus (*ThHandler_PlayerPreThink)(void *user, ThEng *eng, uint16_t ent, ThValue prev);
typedef ThStatus (*ThHandler_PlayerPostThink)(void *user, ThEng *eng, uint16_t ent, ThValue prev);
typedef ThStatus (*ThHandler_CmdStart)(void *user, ThEng *eng, uint16_t ent, uint32_t seed, ThValue prev);
typedef ThStatus (*ThHandler_CmdEnd)(void *user, ThEng *eng, uint16_t ent, ThValue prev);
typedef ThStatus (*ThHandler_ClientKill)(void *user, ThEng *eng, uint16_t ent, ThValue prev);

/* A client command. args is the text after the command name. */
typedef ThStatus (*ThHandler_command)(void *user, ThEng *eng, uint16_t ent, ThStr args);

/* A slot, 1 to 10, that a player picked on a menu of this plugin (ThHost.on_menu). */
typedef void (*ThHandler_menu)(void *user, ThEng *eng, uint16_t ent, uint8_t key);

/* A timer of ThHost.timer_start. */
typedef void (*ThHandler_timer)(void *user, ThEng *eng);

/* A change of a cvar this plugin listens to (ThHost.cvar_listener_add). */
typedef void (*ThHandler_cvar)(void *user, ThEng *eng, ThStr name, ThStr old_value,
                               ThStr new_value);

/* The server's functions, passed to th_plugin_entry. Each one takes the ThEng of
 * the callback it runs in. The ones that return int32_t return TH_OK or an error. */
typedef struct ThHost {
    uint32_t size;
    uint32_t abi;
    void (*log)(ThEng *eng, ThStr text);
    float (*time)(ThEng *eng);
    uint32_t (*max_clients)(ThEng *eng);
    ThStr (*classname)(ThEng *eng, uint16_t ent);
    int32_t (*origin)(ThEng *eng, uint16_t ent, float out[3]);
    void (*say)(ThEng *eng, uint16_t ent, ThStr text);
    /* Valid only inside ThPlugin.load. fn is a ThHandler_<hook> for hook_id. */
    int32_t (*hook)(ThRegistrar *reg, uint32_t hook_id, uint8_t post, void *fn, void *user);
    /* Valid only inside ThPlugin.load. fn is a ThHandler_command. */
    int32_t (*command)(ThRegistrar *reg, ThStr name, void *fn, void *user);
    /* Runs the action name (docs/src/lua lists them) with argc arguments. reply and
     * error may be null. TH_ERR_ARG: the call itself is wrong. TH_ERR: the action was
     * refused, and error says why. TH_OK: it ran, or it waits for the queue point of
     * this tick; an error it has there goes to the server log. */
    int32_t (*action)(ThEng *eng, ThStr name, const ThArg *args, size_t argc,
                      ThReply *reply, ThBuf *error);
    /* Calls fn (a ThHandler_timer) after delay game seconds, and again every delay
     * seconds when repeat is not 0. id gets the number for timer_cancel. The timer
     * goes when the plugin unloads. */
    int32_t (*timer_start)(float delay, uint8_t repeat, void *fn, void *user, uint32_t *id,
                           ThBuf *error);
    /* TH_ERR when this plugin has no timer id. */
    int32_t (*timer_cancel)(uint32_t id);
    /* Valid only inside ThPlugin.load. fn (a ThHandler_menu) gets the menuselect of a
     * player for a menu this plugin showed with the action show_menu. */
    int32_t (*on_menu)(ThRegistrar *reg, void *fn, void *user);
    /* Calls fn (a ThHandler_cvar) at the queue point after each change of the value of
     * the cvar name, spelled as it is registered. id gets the number for
     * cvar_listener_remove. The listener is gone when the plugin unloads. */
    int32_t (*cvar_listener_add)(ThStr name, void *fn, void *user, uint32_t *id, ThBuf *error);
    /* TH_ERR when this plugin has no listener id. */
    int32_t (*cvar_listener_remove)(uint32_t id);
    /* The TH_DATA_* number of a field name, or TH_ERR_ARG when there is none. */
    int32_t (*data_find)(ThStr name);
    /* Reads field (a TH_DATA_* number) of entity ent. out->kind says which member holds
     * the value: TH_ARG_INT (an entity is -1 for none), TH_ARG_NUM, TH_ARG_VEC3, or
     * TH_ARG_TEXT, whose bytes go to text and out->text points to them. text and error
     * may be null. TH_ERR_ARG: the call itself is wrong. TH_ERR: refused, see error. */
    int32_t (*data_get)(ThEng *eng, uint16_t ent, uint32_t field, ThArg *out, ThBuf *text,
                        ThBuf *error);
    /* Writes a field. A TH_ARG_INT also fits a number field. TH_ERR when the field is
     * read only, the value is out of range or there is no such entity. An entity field
     * is written at once. A player or weapon field reads as the new value at once and
     * reaches the game after the frame's hooks. A read of player, weapon or rules data
     * can be one tick old. */
    int32_t (*data_set)(ThEng *eng, uint16_t ent, uint32_t field, const ThArg *value,
                        ThBuf *error);
    /* The TH_RULE_* number of a name of the rules, or TH_ERR_ARG when there is none. */
    int32_t (*rules_find)(ThStr name);
    /* Reads a value of the rules: TH_ARG_INT (an entity is 0 for none) or TH_ARG_NUM. */
    int32_t (*rules_get)(ThEng *eng, uint32_t value, ThArg *out, ThBuf *error);
    /* Writes a value of the rules, as data_set writes a player field. */
    int32_t (*rules_set)(ThEng *eng, uint32_t value, const ThArg *set, ThBuf *error);
} ThHost;

/* What a plugin exports through th_plugin_entry. name, version and author are
 * static in the plugin. A null function pointer means "not provided". */
typedef struct ThPlugin {
    uint32_t size;
    uint32_t abi;
    ThStr name;
    ThStr version;
    ThStr author;
    void *user;
    int32_t (*load)(void *user, ThRegistrar *reg);
    void (*map_start)(void *user, ThEng *eng);
    void (*map_end)(void *user, ThEng *eng);
    void (*unload)(void *user);
} ThPlugin;

/* The one symbol a plugin exports. abi is TH_ABI_VERSION. out is zeroed by the
 * server, with its size set. */
int32_t th_plugin_entry(uint32_t abi, const ThHost *host, ThPlugin *out);

#endif
