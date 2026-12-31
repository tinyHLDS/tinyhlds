//! The bot profiles: the reader of BotProfile.db and the choice of a free profile.

use gs_proto::text::Text as _;
use std::sync::Arc;

use gs_hooks::shared_util::shared_parse;
use gs_hooks::strtools::atoi;
use gs_hooks::surface::EngineApi;

use super::util::echo;
use crate::entvars::atof_f64;
use crate::weapons::alias::{alias_to_weapon_id, weapon_class, weapon_id_to_alias, WeaponClass};

/// g_flBotFullThinkInterval: a bot decides ten times a second.
pub(crate) const FULL_THINK_INTERVAL: f32 = 0.1;

/// FirstCustomSkin.
const FIRST_CUSTOM_SKIN: i32 = 100;
/// NumCustomSkins.
const NUM_CUSTOM_SKINS: usize = 100;
/// MAX_WEAPON_PREFS.
const MAX_WEAPON_PREFS: usize = 16;

/// BotDifficultyType. The value is the bit of `BotProfile::difficulty`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Difficulty {
    Easy,
    Normal,
    Hard,
    Expert,
}

const DIFFICULTIES: [(&str, Difficulty); 4] = [
    ("EASY", Difficulty::Easy),
    ("NORMAL", Difficulty::Normal),
    ("HARD", Difficulty::Hard),
    ("EXPERT", Difficulty::Expert),
];

/// BotProfileTeamType.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProfileTeam {
    Terrorist,
    Ct,
    #[default]
    Any,
}

/// One personality of BotProfile.db.
#[derive(Clone, Debug, PartialEq)]
pub struct BotProfile {
    pub name: String,
    pub aggression: f32,
    pub skill: f32,
    pub teamwork: f32,
    /// WeaponIdType values, 99 for the shield.
    pub weapon_preference: Vec<i32>,
    pub cost: i32,
    /// 0 for a random skin, 1 to 4 for a stock skin, 100 and up for a `Skin` of the file.
    pub skin: i32,
    /// One bit per `Difficulty`.
    pub difficulty: u8,
    pub voice_pitch: i32,
    pub reaction_time: f32,
    pub attack_delay: f32,
    pub teams: ProfileTeam,
    pub prefers_silencer: bool,
    pub voice_bank: usize,
}

impl Default for BotProfile {
    fn default() -> Self {
        BotProfile {
            name: String::new(),
            aggression: 0.0,
            skill: 0.0,
            teamwork: 0.0,
            weapon_preference: Vec::new(),
            cost: 0,
            skin: 0,
            difficulty: 0,
            voice_pitch: 100,
            reaction_time: 0.3,
            attack_delay: 0.0,
            teams: ProfileTeam::Any,
            prefers_silencer: false,
            voice_bank: 0,
        }
    }
}

impl BotProfile {
    pub fn weapon_preference_alias(&self, i: usize) -> Option<&'static str> {
        weapon_id_to_alias(*self.weapon_preference.get(i)?)
    }

    pub fn has_primary_preference(&self) -> bool {
        self.weapon_preference.iter().any(|&id| {
            matches!(
                weapon_class(id),
                WeaponClass::SubMachineGun
                    | WeaponClass::Shotgun
                    | WeaponClass::MachineGun
                    | WeaponClass::Rifle
                    | WeaponClass::SniperRifle
            )
        })
    }

    pub fn has_pistol_preference(&self) -> bool {
        let mut ids = self.weapon_preference.iter();
        ids.any(|&id| weapon_class(id) == WeaponClass::Pistol)
    }

    pub fn is_valid_for_team(&self, team: ProfileTeam) -> bool {
        team == ProfileTeam::Any || self.teams == ProfileTeam::Any || team == self.teams
    }

    pub fn is_difficulty(&self, difficulty: Difficulty) -> bool {
        self.difficulty & (1 << difficulty as u8) != 0
    }

    /// Two weapon lists of the same length count as equal.
    fn inherit(&mut self, parent: &BotProfile, baseline: &BotProfile) {
        fn take<T: PartialEq + Copy>(to: &mut T, parent: T, baseline: T) {
            if parent != baseline {
                *to = parent;
            }
        }
        take(&mut self.aggression, parent.aggression, baseline.aggression);
        take(&mut self.skill, parent.skill, baseline.skill);
        take(&mut self.teamwork, parent.teamwork, baseline.teamwork);
        if parent.weapon_preference.len() != baseline.weapon_preference.len() {
            self.weapon_preference.clone_from(&parent.weapon_preference);
        }
        take(&mut self.cost, parent.cost, baseline.cost);
        take(&mut self.skin, parent.skin, baseline.skin);
        take(&mut self.difficulty, parent.difficulty, baseline.difficulty);
        take(
            &mut self.voice_pitch,
            parent.voice_pitch,
            baseline.voice_pitch,
        );
        take(
            &mut self.reaction_time,
            parent.reaction_time,
            baseline.reaction_time,
        );
        take(
            &mut self.attack_delay,
            parent.attack_delay,
            baseline.attack_delay,
        );
        take(&mut self.teams, parent.teams, baseline.teams);
        take(&mut self.voice_bank, parent.voice_bank, baseline.voice_bank);
    }
}

/// A `Skin` block: a player model only bots use.
#[derive(Debug)]
struct CustomSkin {
    /// `FILE/NAME`, the name profiles of the same file reach it by.
    name: String,
    /// `models/player/MODEL/MODEL.mdl`.
    file: String,
    model: String,
}

/// BotProfileManager: the profiles of every file read, in file order.
#[derive(Debug, Default)]
pub struct ProfileManager {
    profiles: Vec<Arc<BotProfile>>,
    voice_banks: Vec<String>,
    skins: Vec<CustomSkin>,
}

/// The tokens of a profile file.
struct Tokens<'a> {
    rest: &'a [u8],
    token: Vec<u8>,
}

impl Tokens<'_> {
    /// SharedParse and SharedGetToken: None at the end of the file.
    fn next(&mut self) -> Option<&str> {
        self.rest = shared_parse(self.rest, &mut self.token)?;
        // A name in another encoding is kept readable; the keywords are plain ASCII.
        if std::str::from_utf8(&self.token).is_err() {
            self.token = gs_proto::text::decode(&self.token).into_owned().into();
        }
        std::str::from_utf8(&self.token).ok()
    }
}

fn percent(token: &str) -> f32 {
    (atof_f64(token) / 100.0) as f32
}

impl ProfileManager {
    pub fn profiles(&self) -> &[Arc<BotProfile>] {
        &self.profiles
    }

    pub fn voice_banks(&self) -> &[String] {
        &self.voice_banks
    }

    /// One draw for each template and profile says whether it likes silencers. A broken file
    /// keeps the profiles before the error.
    pub(crate) fn init(&mut self, eng: &mut dyn EngineApi, filename: &str, bots_allowed: bool) {
        let Some(data) = eng.load_file(filename) else {
            if bots_allowed {
                echo(
                    eng,
                    &format!("WARNING: Cannot access bot profile database '{filename}'\n"),
                );
            }
            return;
        };
        if let Err(text) = self.parse(eng, filename, &data) {
            echo(eng, &text);
        }
    }

    /// The loop of BotProfileManager::Init. The error is the line it prints before it gives up.
    fn parse(
        &mut self,
        eng: &mut dyn EngineApi,
        filename: &str,
        data: &[u8],
    ) -> Result<(), String> {
        let mut tokens = Tokens {
            rest: data,
            token: Vec::new(),
        };
        let mut templates: Vec<BotProfile> = Vec::new();
        let mut default = BotProfile::default();

        while let Some(token) = tokens.next() {
            if token.eq_ignore_ascii_case("Skin") {
                self.parse_skin(&mut tokens, filename)?;
                continue;
            }
            let mut profile = default.clone();
            if token.eq_ignore_ascii_case("Default") {
                self.parse_attributes(eng, &mut tokens, filename, &mut profile)?;
                default = profile;
                continue;
            }
            let is_template = token.eq_ignore_ascii_case("Template");
            if !is_template {
                let mut inherit = None;
                for name in token.split('+') {
                    let found = templates.iter().find(|t| t.name.eq_ignore_ascii_case(name));
                    // After a first good name, an unknown one takes the last template again.
                    inherit = found.or(inherit);
                    let Some(parent) = inherit else {
                        return Err(format!(
                            "Error parsing '{filename}' - invalid template reference '{name}'\n"
                        ));
                    };
                    profile.inherit(parent, &default);
                }
            }
            let Some(name) = tokens.next() else {
                return Err(format!("Error parsing '{filename}' - expected name\n"));
            };
            profile.name = name.to_string();
            profile.prefers_silencer = eng.random_long(0, 2) == 2;
            self.parse_attributes(eng, &mut tokens, filename, &mut profile)?;
            if is_template {
                templates.push(profile);
            } else {
                self.profiles.push(Arc::new(profile));
            }
        }
        Ok(())
    }

    /// `NAME Model = VALUE End`, after the word `Skin`.
    fn parse_skin(&mut self, tokens: &mut Tokens<'_>, filename: &str) -> Result<(), String> {
        let name = tokens
            .next()
            .ok_or_else(|| expected(filename, "skin name"))?;
        let name = decorated_skin_name(&cut(name), filename);
        if !tokens
            .next()
            .is_some_and(|t| t.eq_ignore_ascii_case("Model"))
        {
            return Err(expected(filename, "'Model'"));
        }
        if tokens.next() != Some("=") {
            return Err(expected(filename, "'='"));
        }
        let model = tokens
            .next()
            .ok_or_else(|| expected(filename, "attribute value"))?;
        if self.skins.len() < NUM_CUSTOM_SKINS && self.custom_skin_index(&name) == 0 {
            self.skins.push(CustomSkin {
                name,
                file: format!("models/player/{model}/{model}.mdl"),
                model: model.to_string(),
            });
        }
        if tokens.next() != Some("End") {
            return Err(expected(filename, "'End'"));
        }
        Ok(())
    }

    /// The `ATTRIBUTE = VALUE` lines up to `End`.
    fn parse_attributes(
        &mut self,
        eng: &mut dyn EngineApi,
        tokens: &mut Tokens<'_>,
        filename: &str,
        profile: &mut BotProfile,
    ) -> Result<(), String> {
        let mut first_preference = true;
        loop {
            let attribute = tokens.next().ok_or_else(|| expected(filename, "'End'"))?;
            if attribute.eq_ignore_ascii_case("End") {
                return Ok(());
            }
            let attribute = cut(attribute).to_string();
            if tokens.next() != Some("=") {
                return Err(expected(filename, "'='"));
            }
            let token = tokens
                .next()
                .ok_or_else(|| expected(filename, "attribute value"))?;
            match attribute.to_ascii_lowercase().as_str() {
                "aggression" => profile.aggression = percent(token),
                "skill" => profile.skill = percent(token),
                "skin" => {
                    profile.skin = atoi(token.raw());
                    if profile.skin == 0 {
                        let name = decorated_skin_name(token, filename);
                        profile.skin = self.custom_skin_index(&name);
                    }
                }
                "teamwork" => profile.teamwork = percent(token),
                "cost" => profile.cost = atoi(token.raw()),
                "voicepitch" => profile.voice_pitch = atoi(token.raw()),
                "voicebank" => profile.voice_bank = self.find_voice_bank(token),
                "weaponpreference" => {
                    // The first one replaces what the templates gave.
                    if std::mem::take(&mut first_preference) || token.eq_ignore_ascii_case("none") {
                        profile.weapon_preference.clear();
                    }
                    if !token.eq_ignore_ascii_case("none")
                        && profile.weapon_preference.len() < MAX_WEAPON_PREFS
                    {
                        profile.weapon_preference.push(alias_to_weapon_id(token));
                    }
                }
                "reactiontime" => {
                    profile.reaction_time = atof_f64(token) as f32 - FULL_THINK_INTERVAL;
                }
                "attackdelay" => profile.attack_delay = atof_f64(token) as f32,
                "difficulty" => {
                    profile.difficulty = DIFFICULTIES
                        .iter()
                        .filter(|d| token.split('+').any(|t| t.eq_ignore_ascii_case(d.0)))
                        .fold(0, |bits, d| bits | 1 << d.1 as u8);
                }
                "team" => {
                    profile.teams = match token.to_ascii_lowercase().as_str() {
                        "t" => ProfileTeam::Terrorist,
                        "ct" => ProfileTeam::Ct,
                        _ => ProfileTeam::Any,
                    };
                }
                _ => echo(
                    eng,
                    &format!("Error parsing {filename} - unknown attribute '{attribute}'\n"),
                ),
            }
        }
    }

    /// A skin holds its name, model and file together, as Init sets the three at once, so the menu
    /// asks for the model where the original asks for the name.
    fn custom_skin(&self, index: i32) -> Option<&CustomSkin> {
        self.skins
            .get(usize::try_from(index.checked_sub(FIRST_CUSTOM_SKIN)?).ok()?)
    }

    pub fn custom_skin_file(&self, index: i32) -> Option<&str> {
        self.custom_skin(index).map(|s| s.file.as_str())
    }

    pub fn custom_skin_model(&self, index: i32) -> Option<&str> {
        self.custom_skin(index).map(|s| s.model.as_str())
    }

    /// The name has its file in front (`decorated_skin_name`). 0 when there is none.
    fn custom_skin_index(&self, name: &str) -> i32 {
        let mut skins = self.skins.iter();
        let i = skins.position(|s| s.name.eq_ignore_ascii_case(name));
        i.map_or(0, |i| FIRST_CUSTOM_SKIN + i as i32)
    }

    pub(crate) fn find_voice_bank(&mut self, filename: &str) -> usize {
        let mut banks = self.voice_banks.iter();
        if let Some(i) = banks.position(|b| b.eq_ignore_ascii_case(filename)) {
            return i;
        }
        self.voice_banks.push(filename.to_string());
        self.voice_banks.len() - 1
    }

    pub(crate) fn profile(&self, name: &str, team: ProfileTeam) -> Option<Arc<BotProfile>> {
        let mut profiles = self.profiles.iter();
        profiles
            .find(|p| p.name.eq_ignore_ascii_case(name) && p.is_valid_for_team(team))
            .cloned()
    }

    /// `taken` is UTIL_IsNameTaken. The original walks the list twice; one walk keeps the numbers
    /// of the valid profiles.
    pub(crate) fn random_profile(
        &self,
        eng: &mut dyn EngineApi,
        difficulty: Difficulty,
        team: ProfileTeam,
        taken: impl Fn(&str) -> bool,
    ) -> Option<Arc<BotProfile>> {
        let valid: Vec<&Arc<BotProfile>> = self
            .profiles
            .iter()
            .filter(|p| p.is_difficulty(difficulty) && p.is_valid_for_team(team) && !taken(&p.name))
            .collect();
        if valid.is_empty() {
            return None;
        }
        let which = eng.random_long(0, valid.len() as i32 - 1);
        Some(Arc::clone(valid.get(which as usize)?))
    }
}

fn decorated_skin_name(name: &str, filename: &str) -> String {
    format!("{filename}/{name}")
}

fn expected(filename: &str, what: &str) -> String {
    format!("Error parsing {filename} - expected {what}\n")
}

/// The 63 bytes that fit the reader's `char[64]` buffers.
fn cut(token: &str) -> std::borrow::Cow<'_, str> {
    crate::chat::cut(token, 63)
}
