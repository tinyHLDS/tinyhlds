//! CHostageManager's improved-hostage voice table.

use gs_hooks::surface::EngineApi;

use super::improv::Chatter;
use crate::bots::wave_play_length;
use crate::consts::{ATTN_NORM, CHAN_VOICE, VOL_NORM};

const TYPES: usize = 21;

#[derive(Clone, Debug)]
struct Sound {
    file: String,
    duration: f32,
}

#[derive(Debug, Default)]
struct Set {
    files: Vec<Sound>,
    index: usize,
    needs_shuffle: bool,
}

/// SimpleChatter. The fixed array in the source has one set per chatter enum.
#[derive(Debug)]
pub(crate) struct SimpleChatter {
    sets: [Set; TYPES],
}

impl Default for SimpleChatter {
    fn default() -> Self {
        SimpleChatter {
            sets: std::array::from_fn(|_| Set::default()),
        }
    }
}

impl Chatter {
    const ALL: [Chatter; TYPES] = [
        Chatter::StartFollow,
        Chatter::StopFollow,
        Chatter::Intimidated,
        Chatter::Retreat,
        Chatter::Pain,
        Chatter::ScaredOfGunfire,
        Chatter::ScaredOfMurder,
        Chatter::LookOut,
        Chatter::PleaseRescueMe,
        Chatter::ImpatientForRescue,
        Chatter::SeeRescueZone,
        Chatter::CtsWin,
        Chatter::TerroristsWin,
        Chatter::Rescued,
        Chatter::WarnNearby,
        Chatter::WarnSpotted,
        Chatter::CallToRescuer,
        Chatter::Cough,
        Chatter::Blinded,
        Chatter::SawHeGrenade,
        Chatter::DeathCry,
    ];

    const fn index(self) -> usize {
        match self {
            Chatter::StartFollow => 0,
            Chatter::StopFollow => 1,
            Chatter::Intimidated => 2,
            Chatter::Pain => 3,
            Chatter::ScaredOfGunfire => 4,
            Chatter::ScaredOfMurder => 5,
            Chatter::LookOut => 6,
            Chatter::PleaseRescueMe => 7,
            Chatter::SeeRescueZone => 8,
            Chatter::ImpatientForRescue => 9,
            Chatter::CtsWin => 10,
            Chatter::TerroristsWin => 11,
            Chatter::Rescued => 12,
            Chatter::WarnNearby => 13,
            Chatter::WarnSpotted => 14,
            Chatter::CallToRescuer => 15,
            Chatter::Retreat => 16,
            Chatter::Cough => 17,
            Chatter::Blinded => 18,
            Chatter::SawHeGrenade => 19,
            Chatter::DeathCry => 20,
        }
    }

    fn files(self) -> &'static [&'static str] {
        match self {
            Chatter::StartFollow => &[
                "hostage/huse/getouttahere.wav",
                "hostage/huse/illfollow.wav",
                "hostage/huse/letsdoit.wav",
                "hostage/huse/letsgo.wav",
                "hostage/huse/letshurry.wav",
                "hostage/huse/letsmove.wav",
                "hostage/huse/okletsgo.wav",
                "hostage/huse/youlead.wav",
            ],
            Chatter::StopFollow => &[
                "hostage/hunuse/comeback.wav",
                "hostage/hunuse/dontleaveme.wav",
                "hostage/hunuse/illstayhere.wav",
                "hostage/hunuse/notleaveme.wav",
                "hostage/hunuse/yeahillstay.wav",
            ],
            Chatter::Intimidated => &[
                "hostage/hseenbyt/donthurtme1.wav",
                "hostage/hseenbyt/donthurtme2.wav",
                "hostage/hseenbyt/dontkill.wav",
                "hostage/hseenbyt/endpeace.wav",
                "hostage/hseenbyt/nevernegotiate.wav",
                "hostage/hseenbyt/nottellanything.wav",
                "hostage/hseenbyt/surrender.wav",
                "hostage/hseenbyt/whatdoyou.wav",
                "hostage/hseenbyt/whyareyou.wav",
            ],
            Chatter::Pain => &[
                "hostage/hpain/hpain1.wav",
                "hostage/hpain/hpain2.wav",
                "hostage/hpain/hpain3.wav",
                "hostage/hpain/hpain4.wav",
                "hostage/hpain/hpain5.wav",
                "hostage/hpain/hpain6.wav",
            ],
            Chatter::ScaredOfGunfire => &[
                "hostage/hreactions/awwcrap1.wav",
                "hostage/hreactions/awwcrap2.wav",
                "hostage/hreactions/getdown1.wav",
                "hostage/hreactions/getdown2.wav",
                "hostage/hreactions/getdown3.wav",
                "hostage/hreactions/lookout1.wav",
                "hostage/hreactions/lookout2.wav",
                "hostage/hreactions/lookshooting1.wav",
                "hostage/hreactions/lookshooting2.wav",
                "hostage/hreactions/lookshooting3.wav",
                "hostage/hreactions/ohgod1.wav",
                "hostage/hreactions/ohgod2.wav",
            ],
            Chatter::ScaredOfMurder => &[
                "hostage/hreactions/awwcrap1.wav",
                "hostage/hreactions/awwcrap2.wav",
                "hostage/hreactions/deargod1.wav",
                "hostage/hreactions/deargod2.wav",
                "hostage/hreactions/deargod3.wav",
                "hostage/hreactions/ohgod1.wav",
                "hostage/hreactions/ohgod2.wav",
                "hostage/hreactions/ohno1.wav",
                "hostage/hreactions/ohno2.wav",
                "hostage/hreactions/awww2.wav",
                "hostage/hreactions/awww4.wav",
            ],
            Chatter::LookOut => &[
                "hostage/hreactions/awwcrap1.wav",
                "hostage/hreactions/awwcrap2.wav",
                "hostage/hreactions/lookout1.wav",
                "hostage/hreactions/lookout2.wav",
            ],
            Chatter::PleaseRescueMe => &[
                "hostage/hseenbyct/areyousave.wav",
                "hostage/hseenbyct/getmeoutta1.wav",
                "hostage/hseenbyct/getmeoutta2.wav",
                "hostage/hseenbyct/imahostage.wav",
                "hostage/hseenbyct/rescueme1.wav",
                "hostage/hseenbyct/rescueme2.wav",
                "hostage/hseenbyct/theyregonna.wav",
            ],
            Chatter::SeeRescueZone => &[
                "hostage/hseezone/almostouttahere.wav",
                "hostage/hseezone/almostthere.wav",
                "hostage/hseezone/keepgoing.wav",
                "hostage/hseezone/notfar.wav",
            ],
            Chatter::ImpatientForRescue => &[
                "hostage/hseenbyct/areyousave.wav",
                "hostage/hseenbyct/getmeoutta1.wav",
                "hostage/hseenbyct/getmeoutta2.wav",
                "hostage/hseenbyct/rescueme1.wav",
                "hostage/hseenbyct/rescueme2.wav",
            ],
            Chatter::CtsWin => &[
                "hostage/hctwin/alldead.wav",
                "hostage/hctwin/goodnews.wav",
                "hostage/hctwin/outtahere.wav",
                "hostage/hctwin/over1.wav",
                "hostage/hctwin/over2.wav",
                "hostage/hctwin/over3.wav",
                "hostage/hctwin/over4.wav",
                "hostage/hctwin/over5.wav",
                "hostage/hctwin/relief.wav",
            ],
            Chatter::TerroristsWin => &[
                "hostage/htwin/doomed.wav",
                "hostage/htwin/godno.wav",
                "hostage/htwin/nowwhat.wav",
                "hostage/htwin/ohman.wav",
                "hostage/htwin/ohno.wav",
            ],
            Chatter::Rescued => &[
                "hostage/hrescued/finally.wav",
                "hostage/hrescued/finallysafe.wav",
                "hostage/hrescued/thankyou.wav",
                "hostage/hrescued/wemadeit1.wav",
                "hostage/hrescued/wemadeit2.wav",
                "hostage/hrescued/wemadeit3.wav",
            ],
            Chatter::WarnNearby => &[
                "hostage/hwarn/becareful1.wav",
                "hostage/hwarn/becareful2.wav",
                "hostage/hwarn/stillaround1.wav",
                "hostage/hwarn/stillaround2.wav",
            ],
            Chatter::WarnSpotted => &[
                "hostage/hwarn/lookout1.wav",
                "hostage/hwarn/lookout2.wav",
                "hostage/hwarn/overthere1.wav",
                "hostage/hwarn/overthere2.wav",
            ],
            Chatter::CallToRescuer => &[
                "hostage/hwavect/helpme1.wav",
                "hostage/hwavect/helpme2.wav",
                "hostage/hwavect/hey1.wav",
                "hostage/hwavect/hey2.wav",
                "hostage/hwavect/overhere1.wav",
            ],
            Chatter::Retreat => &[
                "hostage/hseenbyt/donthurtme1.wav",
                "hostage/hseenbyt/donthurtme2.wav",
                "hostage/hseenbyt/dontkill.wav",
                "hostage/hseenbyt/dontkill.wav",
                "hostage/hretreat/illgoback1.wav",
                "hostage/hretreat/illgoback2.wav",
                "hostage/hretreat/okokgoing.wav",
                "hostage/hretreat/okokgoing2.wav",
                "hostage/hretreat/sorry1.wav",
                "hostage/hretreat/sorry2.wav",
                "hostage/hretreat/sorry3.wav",
            ],
            Chatter::Cough => &[
                "hostage/hsmoke/cough1.wav",
                "hostage/hsmoke/cough2.wav",
                "hostage/hsmoke/cough3.wav",
                "hostage/hsmoke/cough4.wav",
                "hostage/hsmoke/cough5.wav",
                "hostage/hsmoke/cough6.wav",
            ],
            Chatter::Blinded => &["hostage/hflash/cantsee.wav", "hostage/hflash/myeyes.wav"],
            Chatter::SawHeGrenade => &[
                "hostage/hgrenade/grenade1.wav",
                "hostage/hgrenade/grenade2.wav",
                "hostage/hgrenade/run.wav",
                "hostage/hgrenade/watchout.wav",
            ],
            Chatter::DeathCry => &[
                "hostage/hdie/hdeath1.wav",
                "hostage/hdie/hdeath2.wav",
                "hostage/hdie/hdeath3.wav",
            ],
        }
    }
}

impl SimpleChatter {
    /// CHostageManager::ServerActivate calls AddSound for this source-order table. The manager
    /// is new for each map, so the sets start empty. A sound file that is missing is left out.
    pub(crate) fn load(&mut self, eng: &mut dyn EngineApi) {
        *self = Self::default();
        for chatter in Chatter::ALL {
            for &file in chatter.files() {
                let Some(wave) = eng.load_file(&format!("sound/{file}")) else {
                    continue;
                };
                // (double)GET_APPROX_WAVE_PLAY_LEN / 1000.0, stored in a float.
                let duration = (f64::from(wave_play_length(&wave)) / 1000.0) as f32;
                self.sets[chatter.index()].files.push(Sound {
                    file: file.to_string(),
                    duration,
                });
                self.sets[chatter.index()].needs_shuffle = true;
                eng.precache_sound(file);
            }
        }
    }

    /// `model` is CHostage::m_whichModel (A through D). The call to the rescuer also tells the
    /// bots, but CCSBot::OnEvent returns for an entity that is not a player, and the hostages only
    /// restart an unread noise timer.
    pub(super) fn play(
        &mut self,
        eng: &mut dyn EngineApi,
        ent: u16,
        chatter: Chatter,
        model: usize,
    ) -> f32 {
        let set = &mut self.sets[chatter.index()];
        if set.files.is_empty() {
            return 0.0;
        }
        if set.needs_shuffle {
            for i in 1..set.files.len() {
                for j in i..set.files.len() {
                    if eng.random_long(0, 100) < 50 {
                        set.files.swap(i - 1, j);
                    }
                }
            }
            set.needs_shuffle = false;
        }
        let sound = set.files[set.index].clone();
        set.index = (set.index + 1) % set.files.len();
        let pitch = match model {
            0 => 92,
            1 => 88,
            2 => 86,
            3 => 100,
            _ => 88,
        };
        eng.emit_sound(ent, CHAN_VOICE, &sound.file, VOL_NORM, ATTN_NORM, 0, pitch);
        sound.duration
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::double::Double;

    /// CHostageManager loads its chatter table in source order: Retreat follows Intimidated and
    /// ImpatientForRescue precedes SeeRescueZone.
    #[test]
    fn chatter_assets_preload_in_the_cxx_table_order() {
        let mut eng = Double::new(2);
        for chatter in Chatter::ALL {
            for &file in chatter.files() {
                eng.files.insert(format!("sound/{file}"), vec![0; 129]);
            }
        }

        let mut chatter = SimpleChatter::default();
        chatter.load(&mut eng);

        assert_eq!(
            eng.precached_sounds[22], "hostage/hretreat/illgoback1.wav",
            "Retreat follows Intimidated"
        );
        assert_eq!(
            Chatter::ALL[8],
            Chatter::PleaseRescueMe,
            "the retreat entry shifted the following table"
        );
        assert_eq!(
            Chatter::ALL[9],
            Chatter::ImpatientForRescue,
            "ImpatientForRescue precedes SeeRescueZone"
        );
        assert_eq!(Chatter::ALL[10], Chatter::SeeRescueZone);
    }
}
