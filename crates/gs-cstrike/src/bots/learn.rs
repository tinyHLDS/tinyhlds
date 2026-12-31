//! Learning a map that has no mesh: the first bot walks over it and writes the `.nav` file
//! (CCSBot's learning and analysis processes). `gs_nav::MapLearner` does the walk.

use gs_hooks::surface::{CvarRef, EngineApi, MsgDest, NavFile};
use gs_nav::{LearnWorld, Learner, MapLearner, Progress, Vec3};

use super::commands::hint_to_all_players;
use super::{BotManager, Level, MapKnowledge};
use crate::actors::Actors;
use crate::consts::FL_DUCKING;
use crate::entity::GameState;
use crate::player::{Ids, Msg};

/// BotProgress.
const PROGRESS_DRAW: u8 = 0;
const PROGRESS_START: u8 = 1;
const PROGRESS_HIDE: u8 = 2;

/// The process of a bot that learns or analyses the map (CCSBot's m_processMode).
pub(super) struct Learning {
    pub(super) ent: u16,
    /// `None` when there was no floor, or once the bot left.
    pub(super) learner: Option<MapLearner>,
    /// m_isLearningMap: no bot joins and no bot does its upkeep. Only a saved mesh or a new
    /// level clears it. A `bot_nav_analyze` does not set it.
    pub(super) of_map: bool,
}

/// What [`Level`] needs to be the world of a learner.
pub(crate) struct Walker {
    ent: u16,
    quicksave: bool,
    message: u8,
    /// The navigation file that is open for writing.
    file: Option<Box<dyn NavFile>>,
    /// The hint of the save, which goes to everybody afterwards.
    pub(super) hint: Option<String>,
}

impl Walker {
    fn new(ent: u16, message: u8, quicksave: bool) -> Walker {
        Walker {
            ent,
            quicksave,
            message,
            file: None,
            hint: None,
        }
    }
}

impl Level<'_> {
    fn walker(&mut self) -> &mut Walker {
        self.walker.as_mut().expect("a level that a bot learns")
    }
}

impl LearnWorld for Level<'_> {
    fn time(&mut self) -> f32 {
        self.eng.float_time()
    }

    fn quicksave(&mut self) -> bool {
        self.walker().quicksave
    }

    fn learner(&mut self) -> Learner {
        let entity = self.walker().ent;
        let body = self.eng.ent(entity);
        Learner {
            entity,
            origin: body.map_or([0.0; 3], |v| v.origin),
            is_crouching: body.is_some_and(|v| v.flags & FL_DUCKING != 0),
        }
    }

    fn set_origin(&mut self, origin: Vec3) {
        let ent = self.walker().ent;
        self.eng.set_origin(ent, origin);
    }

    fn progress(&mut self, progress: Progress) {
        // The hint of the save goes before the meter is hidden: `think` sends both.
        if matches!(progress, Progress::Hide) && self.walker().hint.is_some() {
            return;
        }
        let (mut body, title) = match progress {
            Progress::Draw(percent, title) => (vec![PROGRESS_DRAW, percent], title),
            Progress::Start(title) => (vec![PROGRESS_START], title),
            Progress::Hide => (vec![PROGRESS_HIDE], ""),
        };
        if !matches!(progress, Progress::Hide) {
            body.extend(title.bytes());
            body.push(0);
        }
        let message = self.walker().message;
        self.eng.message(MsgDest::All, message, &body);
    }

    fn game_dir(&mut self) -> String {
        "cstrike".to_string()
    }

    /// The engine gives the file of the running map, whatever `name` says.
    fn begin_file(&mut self, _: &str) -> bool {
        let file = self.eng.begin_nav_file().ok();
        let made = file.is_some();
        self.walker().file = file;
        made
    }

    /// A write that fails leaves the old file, and nothing is said, as in the original.
    fn finish_file(&mut self, data: &[u8]) {
        if let Some(file) = self.walker().file.take() {
            let _ = file.finish(data);
        }
    }
}

impl BotManager {
    /// m_isLearningMap.
    pub(super) fn is_learning_map(&self) -> bool {
        self.learning.as_ref().is_some_and(|l| l.of_map)
    }

    /// Whether the process mode of `ent` is not the normal one.
    pub(super) fn is_processing(&self, ent: u16) -> bool {
        let learning = self.learning.as_ref();
        learning.is_some_and(|l| l.ent == ent && l.learner.is_some())
    }

    /// The first bot that spawns on a map without a mesh learns it. Where it has no floor to
    /// start from, it learns nothing, and still no other bot joins.
    pub(super) fn learn_if_unmapped(&mut self, eng: &mut dyn EngineApi, ids: &Ids, ent: u16) {
        if self.is_learning_map() || self.map.nav.areas().next().is_some() {
            return;
        }
        let walker = self.walker_of(eng, ids, ent);
        let level = &mut Level::of(eng, &self.phrases).walked(walker);
        let learner = MapLearner::start(&mut self.map.nav, level);
        self.learning = Some(Learning {
            ent,
            learner,
            of_map: true,
        });
    }

    /// The start of CCSBot::Update: a bot in the normal process takes the request of
    /// `bot_nav_analyze`.
    ///
    /// The original lets a second request give a second bot the same work while the first one
    /// runs. Here the second bot goes on alone.
    fn take_analysis_request(&mut self, eng: &mut dyn EngineApi, ids: &Ids, ent: u16) {
        if !self.analysis_requested || self.is_processing(ent) {
            return;
        }
        self.analysis_requested = false;
        let walker = self.walker_of(eng, ids, ent);
        let level = &mut Level::of(eng, &self.phrases).walked(walker);
        let learner = MapLearner::analyze(&mut self.map.nav, level);
        self.learning = Some(Learning {
            ent,
            learner: Some(learner),
            of_map: self.is_learning_map(),
        });
    }

    /// with the process part of CCSBot::Update before it. Half a second of work. After the last,
    /// the mesh is read back from its file, the round restarts, and the hint about the file is
    /// returned.
    fn learn(&mut self, eng: &mut dyn EngineApi, ids: &Ids) -> Option<String> {
        let walker = self.walker_of(eng, ids, self.learning.as_ref()?.ent);
        let learner = self.learning.as_mut()?.learner.as_mut()?;
        let mut level = Level::of(eng, &self.phrases).walked(walker);
        if learner.update(&mut self.map.nav, &mut level) {
            return None;
        }
        let hint = level.walker().hint.take();
        self.learning = None;
        self.analysis_requested = false;
        self.map = MapKnowledge::default();
        self.load_map(eng);
        if self.map.is_loaded {
            eng.cvar_set_float(CvarRef::Name("sv_restart"), 3.0);
        }
        hint
    }

    pub(crate) fn learner_left(&mut self, eng: &mut dyn EngineApi, ids: &Ids, ent: u16) {
        if !self.is_processing(ent) {
            return;
        }
        // The flag of a learned map stays, the bot's process goes.
        match self.learning.as_mut() {
            Some(learning) if learning.of_map => learning.learner = None,
            _ => self.learning = None,
        }
        let walker = self.walker_of(eng, ids, ent);
        Level::of(eng, &self.phrases)
            .walked(walker)
            .progress(Progress::Hide);
    }

    fn walker_of(&self, eng: &dyn EngineApi, ids: &Ids, ent: u16) -> Walker {
        let quicksave = self.cvar(eng, |c| c.quicksave) > 0.0;
        Walker::new(ent, ids.get(Msg::BotProgress), quicksave)
    }
}

/// The full think of a bot that learns or analyses the map, or is asked to.
pub(super) fn think(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    state.bots.take_analysis_request(eng, actors.ids, ent);
    let Some(text) = state.bots.learn(eng, actors.ids) else {
        return;
    };
    hint_to_all_players(actors.hooks, eng, actors.players, &text);
    let message = actors.ids.get(Msg::BotProgress);
    eng.message(MsgDest::All, message, &[PROGRESS_HIDE]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bots::tests::allow_bots;
    use crate::double::Double;
    use crate::Game;

    /// What the walk reads of the game: the clock, `bot_quicksave` and the body of its bot.
    #[test]
    fn the_learner_sees_and_moves_its_bot() {
        let (mut game, mut eng) = (Game::default(), Double::new(8));
        allow_bots(&mut game, &mut eng);
        let body = eng.ent_mut(1).expect("a free edict");
        (body.origin, body.flags) = ([1.0, 2.0, 3.0], FL_DUCKING | 1);
        for (value, expected) in [("0", false), ("1", true)] {
            eng.cvar_set_string(CvarRef::Name("bot_quicksave"), value);
            let walker = game.state.bots.walker_of(&eng, &game.ids, 1);
            assert_eq!(walker.quicksave, expected);
            let level = &mut Level::of(&mut eng, &game.state.bots.phrases).walked(walker);
            assert_eq!(level.quicksave(), expected);
        }

        let walker = game.state.bots.walker_of(&eng, &game.ids, 1);
        let level = &mut Level::of(&mut eng, &game.state.bots.phrases).walked(walker);
        let learner = level.learner();
        assert_eq!((learner.entity, learner.origin), (1, [1.0, 2.0, 3.0]));
        assert!(learner.is_crouching);
        level.set_origin([4.0, 5.0, 6.0]);
        assert_eq!(level.learner().origin, [4.0, 5.0, 6.0]);
        let before = level.time();
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert!(before >= 0.0 && level.time() > before, "a real clock");

        level.eng.ent_mut(1).unwrap().flags = 1;
        assert!(!level.learner().is_crouching);
    }
}
