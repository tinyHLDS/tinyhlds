//! TheBotPhrases: the places and the phrases of BotChatter.db, and the sounds that say them.

use gs_hooks::shared_util::shared_parse;
use gs_hooks::surface::EngineApi;
use gs_nav::{Place, PlaceNames, ANY_PLACE, UNDEFINED_PLACE};
use gs_proto::text::Text as _;

use super::shuffle::LibcRand;
use super::util::echo;

/// UNDEFINED_COUNT and COUNT_MANY.
const UNDEFINED_COUNT: u32 = 0xFFFF;
const COUNT_MANY: u32 = 4;
/// MAX_PLACES_PER_MAP.
const MAX_PLACES_PER_MAP: usize = 64;
/// RadioPathLen: one more than the longest name of a sound.
const RADIO_PATH_LEN: usize = 128;

/// The names that NameToGameEvent finds strictly between EVENT_START_RADIO_1 and EVENT_END_RADIO.
pub(super) const RADIO_EVENTS: [&str; 23] = [
    "EVENT_RADIO_COVER_ME",
    "EVENT_RADIO_YOU_TAKE_THE_POINT",
    "EVENT_RADIO_HOLD_THIS_POSITION",
    "EVENT_RADIO_REGROUP_TEAM",
    "EVENT_RADIO_FOLLOW_ME",
    "EVENT_RADIO_TAKING_FIRE",
    "EVENT_START_RADIO_2",
    "EVENT_RADIO_GO_GO_GO",
    "EVENT_RADIO_TEAM_FALL_BACK",
    "EVENT_RADIO_STICK_TOGETHER_TEAM",
    "EVENT_RADIO_GET_IN_POSITION_AND_WAIT",
    "EVENT_RADIO_STORM_THE_FRONT",
    "EVENT_RADIO_REPORT_IN_TEAM",
    "EVENT_START_RADIO_3",
    "EVENT_RADIO_AFFIRMATIVE",
    "EVENT_RADIO_ENEMY_SPOTTED",
    "EVENT_RADIO_NEED_BACKUP",
    "EVENT_RADIO_SECTOR_CLEAR",
    "EVENT_RADIO_IN_POSITION",
    "EVENT_RADIO_REPORTING_IN",
    "EVENT_RADIO_GET_OUT_OF_THERE",
    "EVENT_RADIO_NEGATIVE",
    "EVENT_RADIO_ENEMY_DOWN",
];

/// BotSpeakable: a sound that says a phrase.
#[derive(Debug, PartialEq)]
pub(super) struct Speakable {
    /// Its name under `sound/`.
    pub(super) file: String,
    /// How long it plays, in seconds.
    pub(super) duration: f32,
    place: Place,
    count: u32,
}

/// The sounds of one voice for a phrase, and the one to look at next.
#[derive(Default)]
struct Bank {
    sounds: Vec<Speakable>,
    next: usize,
}

struct Phrase {
    /// Counts the places and the phrases of the file together, from 1.
    id: Place,
    name: Vec<u8>,
    /// The event of the radio message with the same meaning, or 0. It counts from
    /// EVENT_START_RADIO_1.
    radio_event: usize,
    /// The bots say it with `bot_chatter minimal` too.
    is_important: bool,
    /// For each voice.
    banks: Vec<Bank>,
    /// Only a sound for this place or this number of enemies is said.
    place: Place,
    count: u32,
}

/// BotPhraseManager: the phrases of BotChatter.db, in its order.
#[derive(Default)]
pub struct Phrases {
    places: Vec<Phrase>,
    chatter: Vec<Phrase>,
    /// The master lists of the places and of the phrases. The file of another voice puts the
    /// phrases it uses on the list again, so that a round shuffles them more than once.
    place_order: Vec<usize>,
    chatter_order: Vec<usize>,
    /// m_placeStatementHistory: when a bot last named a place, with -1 for never.
    history: Vec<(Place, f32)>,
}

impl Phrases {
    /// The first file (`is_default`) names the phrases, and the file of another voice may only
    /// use those names. An error ends the reading and keeps the phrases before it. A server
    /// without bots keeps the names only.
    pub(super) fn read(
        &mut self,
        eng: &mut dyn EngineApi,
        filename: &str,
        bank: usize,
        bots_allowed: bool,
    ) {
        let error = match eng.load_file(filename) {
            Some(file) => self.parse(eng, bots_allowed, &file, filename, bank).err(),
            None if bots_allowed => Some(format!(
                "WARNING: Cannot access bot phrase database '{filename}'\n"
            )),
            None => None,
        };
        if let Some(error) = error {
            echo(eng, &error);
        }
    }

    /// The radio event of a phrase is found in RADIO_EVENTS; a name outside the radio range is an
    /// error, as the check after NameToGameEvent makes it.
    fn parse(
        &mut self,
        eng: &mut dyn EngineApi,
        bots_allowed: bool,
        mut rest: &[u8],
        filename: &str,
        bank: usize,
    ) -> Result<(), String> {
        let is_default = bank == 0;
        let no_name = || format!("Error parsing '{filename}' - expected identifier\n");
        let expected = |what: &str| format!("Error parsing {filename} - expected {what}\n");
        let (mut token, mut next_id) = (Vec::new(), 1);
        let mut base_dir = String::new();
        while let Some(after) = shared_parse(rest, &mut token) {
            rest = after;
            let is_place = token.eq_ignore_ascii_case(b"Place");
            if token.eq_ignore_ascii_case(b"BaseDir") {
                rest = shared_parse(rest, &mut token).ok_or_else(no_name)?;
                token.truncate(RADIO_PATH_LEN - 1);
                base_dir = gs_proto::text::decode(&token).into_owned();
                continue;
            }
            if !is_place && !token.eq_ignore_ascii_case(b"Chatter") {
                continue;
            }
            rest = shared_parse(rest, &mut token).ok_or_else(no_name)?;
            let name = token.clone();
            let known = self.list(is_place).iter().position(|p| p.is_called(&name));
            if !is_default && known.is_none() {
                let name = gs_proto::text::decode(&name);
                return Err(format!(
                    "Error parsing '{filename}' - phrase '{name}' is invalid\n"
                ));
            }
            let (mut sounds, mut radio_event, mut is_important) = (Vec::new(), 0, false);
            let (mut place, mut count) = (ANY_PLACE, UNDEFINED_COUNT);
            let ended = loop {
                let Some(after) = shared_parse(rest, &mut token) else {
                    break Err(expected("'End'"));
                };
                rest = after;
                let is = |word: &str| token.eq_ignore_ascii_case(&word.raw());
                if is("End") {
                    break Ok(());
                }
                if is("Important") {
                    is_important = true;
                    continue;
                }
                // An attribute with a value. Any other token is a sound.
                let (is_place, is_count, is_radio) = (is("Place"), is("Count"), is("Radio"));
                if !is_place && !is_count && !is_radio {
                    if bots_allowed {
                        let file = format!("{base_dir}{}", gs_proto::text::decode(&token));
                        sounds.extend(Speakable::load(eng, file, place, count));
                    }
                    continue;
                }
                let Some(after) = shared_parse(rest, &mut token) else {
                    break Err(expected(match (is_place, is_count) {
                        (true, _) => "Place name",
                        (_, true) => "Count value",
                        _ => "radio event",
                    }));
                };
                rest = after;
                let is = |word: &str| token.eq_ignore_ascii_case(&word.raw());
                if is_place {
                    place = match () {
                        () if is("ANY") => ANY_PLACE,
                        () if is("UNDEFINED") => UNDEFINED_PLACE,
                        () => gs_nav::find_place(&*self, &token),
                    };
                } else if is_count {
                    count = match is("Many") {
                        true => COUNT_MANY,
                        false => gs_hooks::strtools::atoi(&token) as u32,
                    };
                } else {
                    let Some(event) = RADIO_EVENTS.iter().position(|event| is(event)) else {
                        let event = gs_proto::text::decode(&token);
                        break Err(format!(
                            "Error parsing {filename} - invalid radio event '{event}'\n"
                        ));
                    };
                    radio_event = event + 1;
                }
            };
            let index = known.filter(|_| !is_default);
            let (list, order) = match is_place {
                true => (&mut self.places, &mut self.place_order),
                false => (&mut self.chatter, &mut self.chatter_order),
            };
            // An error leaves a known phrase with the sounds that it got until then.
            if is_default {
                ended.clone()?;
                list.push(Phrase {
                    id: next_id,
                    name,
                    radio_event,
                    is_important,
                    banks: Vec::new(),
                    place: ANY_PLACE,
                    count: UNDEFINED_COUNT,
                });
                next_id += 1;
            }
            let index = index.unwrap_or(list.len() - 1);
            let banks = &mut list[index].banks;
            if banks.len() <= bank {
                banks.resize_with(bank + 1, Bank::default);
            }
            banks[bank].sounds.extend(sounds);
            ended?;
            order.push(index);
        }
        Ok(())
    }

    pub(super) fn restart_round(&mut self, rand: &mut LibcRand) {
        self.history.clear();
        for &index in &self.place_order {
            self.places[index].randomize(rand);
        }
        for &index in &self.chatter_order {
            self.chatter[index].randomize(rand);
        }
    }

    pub(super) fn change_map(&mut self) {
        self.history.clear();
    }

    /// The number of the phrase with this name, or 0, for `say`.
    pub(super) fn phrase(&self, name: &[u8]) -> Place {
        let found = self.chatter.iter().find(|p| p.is_called(name));
        found.map_or(UNDEFINED_PLACE, |p| p.id)
    }

    pub(super) fn is_important(&self, id: Place) -> bool {
        self.all().any(|p| p.id == id && p.is_important)
    }

    fn find_mut(&mut self, id: Place) -> Option<&mut Phrase> {
        let mut all = self.places.iter_mut().chain(&mut self.chatter);
        all.find(|p| p.id == id)
    }

    /// SetCountCriteria: how many enemies the phrase is about.
    pub(super) fn set_count(&mut self, id: Place, count: i32) {
        if let Some(phrase) = self.find_mut(id) {
            phrase.count = count as u32;
        }
    }

    /// GetRadioEquivalent: the radio message with the meaning of the phrase, or 0.
    pub(super) fn radio_event(&self, id: Place) -> usize {
        let phrase = self.all().find(|p| p.id == id);
        phrase.map_or(0, |p| p.radio_event)
    }

    /// The sound that a voice says the phrase with now, about `place`.
    pub(super) fn speakable(&mut self, id: Place, bank: usize, place: Place) -> Option<&Speakable> {
        let phrase = self.find_mut(id)?;
        phrase.place = place;
        phrase.speakable(bank)
    }

    /// The same with the criteria that somebody left there.
    pub(super) fn speakable_as_before(&mut self, id: Place, bank: usize) -> Option<&Speakable> {
        self.find_mut(id)?.speakable(bank)
    }

    /// Whether nobody named this place in the last 20 seconds. Then somebody does it now.
    /// Any other phrase may always be said.
    pub(super) fn may_name(&mut self, now: f32, id: Place) -> bool {
        const MIN_REPEAT_TIME: f64 = 20.0;
        if !self.places.iter().any(|p| p.id == id) {
            return true;
        }
        let known = self.history.iter().position(|&(place, _)| place == id);
        let index = known.unwrap_or(self.history.len());
        if known.is_none() {
            if index == MAX_PLACES_PER_MAP {
                return true;
            }
            self.history.push((id, -1.0));
        }
        let last = &mut self.history[index].1;
        let repeats = *last > 0.0 && f64::from(now) - f64::from(*last) < MIN_REPEAT_TIME;
        if !repeats {
            *last = now;
        }
        !repeats
    }

    fn list(&self, places: bool) -> &[Phrase] {
        if places {
            &self.places
        } else {
            &self.chatter
        }
    }

    fn all(&self) -> impl Iterator<Item = &Phrase> {
        self.places.iter().chain(&self.chatter)
    }

    /// The name of a place, and of no other phrase.
    pub fn place_name(&self, place: Place) -> Option<&[u8]> {
        let mut places = self.places.iter();
        places.find(|p| p.id == place).map(|p| p.name.as_slice())
    }
}

impl Speakable {
    /// The sound, when the file is there.
    fn load(eng: &mut dyn EngineApi, file: String, place: Place, count: u32) -> Option<Self> {
        let wave = eng.load_file(&format!("sound/{file}").replace('\\', "/"))?;
        let mut duration = (f64::from(wave_play_length(&wave)) / 1000.0) as f32;
        if duration <= 0.0 {
            echo(
                eng,
                &format!("Warning: Couldn't get duration of phrase 'sound\\{file}'\n"),
            );
            duration = 1.0;
        }
        Some(Speakable {
            file,
            duration,
            place,
            count,
        })
    }
}

/// In milliseconds, from the size of the file and the bytes of a second in its header.
pub(crate) fn wave_play_length(wave: &[u8]) -> u32 {
    const HEADER: usize = 128;
    let is = |at: usize, name: &[u8]| wave[at..at + 4].eq_ignore_ascii_case(name);
    if wave.len() <= HEADER || !is(0, b"RIFF") || !is(8, b"WAVE") || !is(12, b"fmt ") {
        return 0;
    }
    let size = (wave.len() - HEADER) as u32;
    let per_second = u32::from_le_bytes([wave[28], wave[29], wave[30], wave[31]]);
    match per_second {
        0 => 0,
        1..=999 => size.wrapping_mul(1000) / per_second,
        _ => size / (per_second / 1000),
    }
}

impl Phrase {
    fn speakable(&mut self, bank: usize) -> Option<&Speakable> {
        let (place, count) = (self.place, self.count.min(COUNT_MANY));
        let Bank { sounds, next } = self.banks.get_mut(bank)?;
        for _ in 0..sounds.len() {
            let at = *next;
            *next = (at + 1) % sounds.len();
            let sound = &sounds[at];
            if (sound.place == ANY_PLACE || sound.place == place)
                && (sound.count == UNDEFINED_COUNT || sound.count == count)
            {
                return sounds.get(at);
            }
        }
        None
    }

    fn randomize(&mut self, rand: &mut LibcRand) {
        for bank in &mut self.banks {
            rand.shuffle(&mut bank.sounds);
        }
    }

    fn is_called(&self, name: &[u8]) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }
}

impl PlaceNames for Phrases {
    fn is_valid(&self) -> bool {
        !self.places.is_empty()
    }

    fn name_to_id(&self, name: &[u8]) -> Place {
        let found = self.all().find(|p| p.is_called(name));
        found.map_or(UNDEFINED_PLACE, |p| p.id)
    }

    fn id_to_name(&self, place: Place) -> Option<&[u8]> {
        self.all()
            .find(|p| p.id == place)
            .map(|p| p.name.as_slice())
    }
}
