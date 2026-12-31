//! The map cycle: the `mapcyclefile` parser and the next-map choice that
//! `ChangeLevel` makes. ChangeLevel itself is multiplay/gameover.rs.

use gs_hooks::shared_util::shared_parse;
use gs_hooks::strtools::atoi;
use gs_proto::text::Text as _;

/// MAX_MAPNAME_LENGHT. A map name keeps at most 31 bytes.
const MAX_MAPNAME: usize = 32;
/// MAX_RULE_BUFFER. A rule string keeps at most 1023 bytes.
const MAX_RULE_BUFFER: usize = 1024;
/// The absolute default level.
pub const FALLBACK_MAP: &str = "de_dust";

/// One entry of the cycle: `mapcycle_item_s`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleItem {
    pub map: String,
    /// 0 means no lower bound.
    pub min_players: i32,
    /// 0 means no upper bound.
    pub max_players: i32,
    /// The rules after the min and max keys were removed.
    pub rules: String,
}

/// The cycle ChangeLevel keeps from one map to the next: the file it was read from and the cursor.
/// The original keeps them in statics (szPreviousMapCycleFile and mapcycle), so they outlive the
/// rules of one map.
#[derive(Clone, Debug, Default)]
pub struct Loaded {
    /// `szPreviousMapCycleFile`: the mapcyclefile cvar the cycle was read from.
    pub file: String,
    /// `mapcycle`: the items, and the cursor `next_item`.
    pub cycle: MapCycle,
}

/// The parsed cycle. `items` is in file order. `next` is the index that the next `ChangeLevel`
/// starts looking at, `mapcycle_t::next_item` in the original circular list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MapCycle {
    pub items: Vec<CycleItem>,
    pub next: usize,
    /// Names the validity check rejected, in file order. The original logs each one.
    pub skipped: Vec<String>,
}

/// The answer of `ChangeLevel`: the map to load and the cursor after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextMap {
    pub map: String,
    pub next: usize,
    /// `minplayers` and `maxplayers` as the walk left them: the bound of the last item
    /// whose bound held, kept even when another bound of that item failed. 0 for none.
    pub min_players: i32,
    pub max_players: i32,
    /// The chosen item's rules, "" without a cycle.
    pub rules: String,
}

/// Turns the remaining map-cycle `\\key\\value` rules into the command text queued after
/// CHANGE_LEVEL. The C loop deliberately accepts a final value without its closing slash.
/// A key or value keeps its first 512 bytes (pkey[512], value[512]) and skips the rest up
/// to the next slash. The 1023-byte rules never fill the 1500-byte szCommands.
pub fn extract_command_string(rules: &str) -> String {
    const FIELD: usize = 512;
    let bytes = rules.raw();
    let mut at = 0;
    let mut out = Vec::new();
    // Copies up to the next slash or the end, at most FIELD bytes of it.
    let field = |at: &mut usize| {
        let start = *at;
        while *at < bytes.len() && bytes[*at] != b'\\' {
            *at += 1;
        }
        &bytes[start..(*at).min(start + FIELD)]
    };
    while at < bytes.len() {
        if bytes[at] == b'\\' {
            at += 1;
        }
        let key = field(&mut at);
        if at < bytes.len() {
            at += 1;
        }
        let value = field(&mut at);
        out.extend_from_slice(key);
        if !value.is_empty() {
            out.push(b' ');
            out.extend_from_slice(value);
        }
        out.push(b'\n');
    }
    gs_proto::text::decode(&out).into_owned()
}

/// True when the rest of the current line holds more than whitespace.
fn token_waiting(rest: &[u8]) -> bool {
    rest.iter()
        .take_while(|&&b| b != 0 && b != b'\n')
        .any(|&b| !b.is_ascii_whitespace() && b != 0x0b)
}

/// The `key\value` pairs of an info string. Like the engine's Info_ValueForKey, stray
/// leading slashes are skipped, and a key with no value has an empty value.
fn info_pairs(s: &str) -> Vec<(&str, &str)> {
    let mut pairs = Vec::new();
    let mut rest = s;
    loop {
        rest = rest.trim_start_matches('\\');
        if rest.is_empty() {
            return pairs;
        }
        let (key, after) = rest.split_once('\\').unwrap_or((rest, ""));
        let (value, next) = after.split_once('\\').unwrap_or((after, ""));
        pairs.push((key, value));
        rest = next;
    }
}

/// Mirrors GET_KEY_VALUE (the engine's Info_ValueForKey). Returns the value of the
/// first pair whose key is exactly `key`.
fn key_value<'a>(rules: &'a str, key: &str) -> Option<&'a str> {
    info_pairs(rules)
        .into_iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v)
}

/// Mirrors REMOVE_KEY_VALUE (the engine's Info_RemoveKey), with the same prefix
/// match as gs-proto's `info_remove_key`. The rest of the string is rebuilt as
/// `\key\value` pairs, where the engine would cut the pair out in place.
fn remove_key(rules: &str, key: &str) -> String {
    let mut out = String::new();
    for (k, v) in info_pairs(rules) {
        if !k.starts_with(key) {
            out.push('\\');
            out.push_str(k);
            out.push('\\');
            out.push_str(v);
        }
    }
    out
}

/// Truncates to `max` bytes, the Q_strlcpy into a `max`-byte buffer.
fn truncate(bytes: &[u8], max: usize) -> String {
    let end = bytes.len().min(max - 1);
    gs_proto::text::decode(&bytes[..end]).into_owned()
}

/// Parses the text of a cycle file. `max_players` is gpGlobals->maxClients, the
/// upper clamp of min and max players. `is_valid` is IS_MAP_VALID. A name it rejects
/// goes to `skipped`.
///
/// Each line is `mapname [rules]`. The rules are one quoted token, read only when
/// more non-space text follows the name on the same line.
pub fn parse(text: &[u8], max_players: i32, mut is_valid: impl FnMut(&str) -> bool) -> MapCycle {
    let mut cycle = MapCycle::default();
    let mut rest = text;
    let mut token = Vec::new();
    loop {
        rest = shared_parse(rest, &mut token).unwrap_or_default();
        if token.is_empty() {
            break;
        }
        let map = truncate(&token, MAX_MAPNAME);

        let mut buffer = String::new();
        if token_waiting(rest) {
            rest = shared_parse(rest, &mut token).unwrap_or_default();
            if !token.is_empty() {
                buffer = truncate(&token, MAX_RULE_BUFFER);
            }
        }

        if !is_valid(&map) {
            cycle.skipped.push(map);
            continue;
        }
        let mut item = CycleItem {
            map,
            min_players: 0,
            max_players: 0,
            rules: String::new(),
        };
        if !buffer.is_empty() {
            if let Some(s) = key_value(&buffer, "minplayers").filter(|s| !s.is_empty()) {
                item.min_players = atoi(s.raw()).max(0).min(max_players);
            }
            if let Some(s) = key_value(&buffer, "maxplayers").filter(|s| !s.is_empty()) {
                item.max_players = atoi(s.raw()).max(0).min(max_players);
            }
            let stripped = remove_key(&buffer, "minplayers");
            let stripped = remove_key(&stripped, "maxplayers");
            item.rules = truncate(&stripped.raw(), MAX_RULE_BUFFER);
        }
        cycle.items.push(item);
    }
    cycle
}

/// Chooses the next map.
///
/// `players` is CountPlayers, the non-bot players on the server. The walk starts at `cycle.next`
/// and visits every item except the last one in rotation, as the original loop condition
/// `item->next != next_item` does. An item is taken when its player bounds hold. When none is taken
/// the walk starts over at `cycle.next`. The chosen item's successor becomes the new cursor. A name
/// `is_valid` rejects is replaced by `current`.
///
/// Quirk kept: with two items where the first is bounded out, the walk never tests
/// the second, so the first is picked anyway.
///
/// The `RULES`, `PLAYER COUNT` and `CHANGE LEVEL` lines are the caller's. The original executes the
/// rule commands with SERVER_COMMAND, and nothing runs them yet.
///
/// Called by ChangeLevel (multiplay/gameover.rs), where original calls it.
pub fn next_map(
    cycle: &MapCycle,
    current: &str,
    players: i32,
    mut is_valid: impl FnMut(&str) -> bool,
) -> NextMap {
    let n = cycle.items.len();
    if n == 0 {
        // do_cycle is false: the cycle is empty or unreadable. The original then uses the fallback
        // map and does not look at the current map.
        return NextMap {
            map: FALLBACK_MAP.to_string(),
            next: cycle.next,
            min_players: 0,
            max_players: 0,
            rules: String::new(),
        };
    }
    let start = cycle.next % n;
    let mut index = start;
    let mut found = false;
    let (mut min_players, mut max_players) = (0, 0);
    let mut step = start;
    // for (item = start; item->next != start; item = item->next)
    while (step + 1) % n != start {
        let item = &cycle.items[step];
        let mut keeplooking = false;
        if item.min_players != 0 {
            if players >= item.min_players {
                found = true;
                min_players = item.min_players;
            } else {
                keeplooking = true;
            }
        }
        if item.max_players != 0 {
            if players <= item.max_players {
                found = true;
                max_players = item.max_players;
            } else {
                keeplooking = true;
            }
        }
        if keeplooking {
            step = (step + 1) % n;
            index = step;
            continue;
        }
        found = true;
        index = step;
        break;
    }
    if !found {
        index = start;
    }
    let mut map = cycle.items[index].map.clone();
    if !is_valid(&map) {
        map = current.to_string();
    }
    NextMap {
        map,
        next: (index + 1) % n,
        min_players,
        max_players,
        rules: cycle.items[index].rules.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_valid(_: &str) -> bool {
        true
    }

    fn names(c: &MapCycle) -> Vec<&str> {
        c.items.iter().map(|i| i.map.as_str()).collect()
    }

    /// Comments, blank lines and tabs are skipped. Maps keep file order (ReloadMapCycleFile).
    #[test]
    fn comments_and_blank_lines_are_skipped() {
        let text = b"// header\n\n\tde_dust2\n// cs_office is off\n\ncs_office\n  de_aztec  \n";
        let c = parse(text, 32, all_valid);
        assert_eq!(names(&c), ["de_dust2", "cs_office", "de_aztec"]);
        assert_eq!(c.next, 0);
        assert!(c.skipped.is_empty());
    }

    /// SharedTokenWaiting: isspace has the vertical tab too, so the next map is no rule.
    #[test]
    fn a_vertical_tab_after_a_map_is_no_rule() {
        let c = parse(b"de_dust2 \x0b\ncs_office\n", 32, all_valid);
        assert_eq!(names(&c), ["de_dust2", "cs_office"]);
    }

    /// A rule string is one quoted token. A map with a `//` after it on the same line is a comment,
    /// not a rule (SharedTokenWaiting, then SharedParse).
    #[test]
    fn quoted_rules_and_min_max_keys() {
        let text = b"de_dust2 \"minplayers\\3\\maxplayers\\8\\extra\\x\"\n";
        let c = parse(text, 32, all_valid);
        assert_eq!(c.items.len(), 1);
        let item = &c.items[0];
        assert_eq!(item.min_players, 3);
        assert_eq!(item.max_players, 8);
        assert_eq!(item.rules, "\\extra\\x");
    }

    /// The min and max values are clamped to [0, maxClients].
    #[test]
    fn min_and_max_are_clamped() {
        let text = b"a \"minplayers\\99\\maxplayers\\-4\"\nb \"minplayers\\\"\"\n";
        let c = parse(text, 16, all_valid);
        assert_eq!(c.items[0].min_players, 16);
        assert_eq!(c.items[0].max_players, 0);
        assert_eq!(c.items[1].min_players, 0);
        assert_eq!(c.items[1].rules, "");
    }

    /// A name the validity check rejects is skipped and reported. It does not stop the parse
    ///.
    #[test]
    fn a_missing_map_is_skipped() {
        let text = b"missing_map\nde_dust2\n";
        let c = parse(text, 32, |m| m != "missing_map");
        assert_eq!(names(&c), ["de_dust2"]);
        assert_eq!(c.skipped, ["missing_map"]);
    }

    /// Names longer than 31 bytes are cut before the validity check (szMap[32]).
    #[test]
    fn long_names_are_cut_to_31_bytes() {
        let long = "x".repeat(40);
        let text = format!("{long}\n");
        let c = parse(text.as_bytes(), 32, all_valid);
        assert_eq!(c.items[0].map.len(), 31);
    }

    /// Plain rotation: the cursor wraps from the last item to the first.
    #[test]
    fn the_cycle_wraps_around() {
        let c = parse(b"a\nb\nc\n", 32, all_valid);
        let mut cursor = c.clone();
        let mut seen = Vec::new();
        for _ in 0..4 {
            let n = next_map(&cursor, "cur", 0, all_valid);
            seen.push(n.map);
            cursor.next = n.next;
        }
        assert_eq!(seen, ["a", "b", "c", "a"]);
    }

    /// An item whose minimum is not met is passed over. The walk ends
    /// on the last item of the rotation, so the first one is picked by the quirk.
    #[test]
    fn a_minimum_that_is_not_met_is_passed_over() {
        let c = parse(b"x \"minplayers\\5\"\ny\nz\n", 32, all_valid);
        assert_eq!(next_map(&c, "cur", 2, all_valid).map, "y");
        assert_eq!(next_map(&c, "cur", 5, all_valid).map, "x");
    }

    /// The quirk: with two items, the walk never tests the last one, so a bounded-out
    /// first item is taken anyway.
    #[test]
    fn two_items_quirk_takes_the_bounded_first_item() {
        let c = parse(b"big \"minplayers\\10\"\nsmall\n", 32, all_valid);
        assert_eq!(next_map(&c, "cur", 2, all_valid).map, "big");
    }

    /// A maximum that is exceeded is passed over, and so is a minimum that is not met.
    #[test]
    fn a_maximum_that_is_exceeded_is_passed_over() {
        let c = parse(b"crowded \"maxplayers\\2\"\nquiet\nmore\n", 32, all_valid);
        assert_eq!(next_map(&c, "cur", 3, all_valid).map, "quiet");
    }

    /// No item is taken: the walk starts over at the cursor.
    #[test]
    fn nothing_taken_starts_over_at_the_cursor() {
        let c = parse(
            b"a \"minplayers\\9\"\nb \"minplayers\\9\"\nc \"minplayers\\9\"\n",
            32,
            all_valid,
        );
        let n = next_map(&c, "cur", 1, all_valid);
        assert_eq!(n.map, "a");
        assert_eq!(n.next, 1);
    }

    /// An invalid chosen name falls back to the current map, which
    /// starts szFirstMapInList when the cycle is used.
    #[test]
    fn an_invalid_choice_falls_back_to_the_current_map() {
        let c = parse(b"gone\n", 32, all_valid);
        let n = next_map(&c, "de_dust2", 0, |m| m != "gone");
        assert_eq!(n.map, "de_dust2");
    }

    /// An empty cycle (no file or no valid maps) uses the fallback map.
    #[test]
    fn an_empty_cycle_uses_the_fallback() {
        let c = parse(b"", 32, all_valid);
        assert!(c.items.is_empty());
        assert_eq!(next_map(&c, "de_dust2", 0, all_valid).map, FALLBACK_MAP);
    }

    #[test]
    fn cycle_rules_become_commands_after_the_level_change() {
        assert_eq!(
            extract_command_string("\\sv_gravity\\600\\exec\\next.cfg"),
            "sv_gravity 600\nexec next.cfg\n"
        );
        assert_eq!(extract_command_string("echo"), "echo\n");
        // value[512]: the rest of a longer value is skipped up to the slash.
        let long = format!("\\say\\{}\\exec\\a.cfg", "x".repeat(600));
        let want = format!("say {}\nexec a.cfg\n", "x".repeat(512));
        assert_eq!(extract_command_string(&long), want);
    }
}
