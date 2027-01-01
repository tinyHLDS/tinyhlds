//! Players posed as the client of a shooter draws them (`sv_drawn_hitboxes`). The original moves
//! a target back to where the shooter saw it, but poses it as it is now and with still legs. The
//! client works out the legs, the frame and the change of sequence by itself, from what it has
//! received. This does the same with the frames sent to that client.

use gs_studio::{Drawn, LastSequence, Model, Pose};

use super::{StudioState, CENTRED_CONTROLLER};
use crate::unlag::{between, find_ent_in_pack, SentFrame, Slots, MAX_CLIENTS};
use gs_hooks::surface::{EntityState, PlayerBlend};

const PITCH: usize = 0;
const YAW: usize = 1;
const ROLL: usize = 2;
/// `STUDIO_LOOPING`.
const LOOPING: i32 = 1;
/// The gait sequences that the client treats on its own.
const GAIT_WALK: i32 = 3;
const GAIT_JUMP: i32 = 6;
/// The yaw blend that the client takes off a walking player.
const WALK_YAW: f32 = 26.0;
/// How long a new sequence blends with the one before it.
const CHANGE_SECONDS: f64 = 0.2;

/// What one command's shooter saw of the other players.
pub(crate) struct View<'a> {
    /// The slot of the shooter.
    pub viewer: usize,
    /// The server time on the shooter's screen.
    pub time: f64,
    /// The players that the lag compensation has put between `older` and `newer`, `frac` of
    /// the way.
    pub placed: Slots,
    pub older: SentFrame<'a>,
    pub newer: SentFrame<'a>,
    pub frac: f32,
    /// The newest entities that the shooter had.
    pub latest: &'a [EntityState],
}

/// The pictures of every client, and the one that the traces use now.
#[derive(Debug, Clone, Default)]
pub(super) struct Pictures {
    /// `sv_drawn_hitboxes`. Off until the cvars are read.
    pub on: bool,
    /// By client slot. A client gets its picture with its first command.
    clients: Vec<Option<Box<Picture>>>,
    /// The client whose command runs, and the players it saw.
    current: Option<(usize, Slots)>,
}

/// What one client draws of the other players.
#[derive(Debug, Clone, Default)]
struct Picture {
    time: f64,
    /// The players that were in its latest entities.
    seen: Slots,
    figures: [Figure; MAX_CLIENTS],
}

/// One player on the screen of one client.
#[derive(Debug, Clone, Copy, Default)]
struct Figure {
    origin: [f32; 3],
    roll: f32,
    gaityaw: f32,
    yaw_modifier: f32,
    gaitframe: f32,
    gaitsequence: i32,
    sequence: i32,
    /// The frame in the unit of `Pose::frame`.
    frame: f32,
    yaw: f32,
    pitch: f32,
    last: Option<LastSequence>,
    /// The sequence before this one, the frame it stopped at and when this one began.
    before: i32,
    stopped: f32,
    began: f64,
}

impl StudioState {
    /// Whether the players are posed as the clients draw them.
    pub(crate) fn draws(&self) -> bool {
        self.pictures.on
    }

    #[cfg(test)]
    pub(crate) fn pose_as_drawn(&mut self) {
        self.pictures.on = true;
    }

    /// Poses the players as `view` shows them, until `stop_showing`.
    pub(crate) fn show(&mut self, view: &View<'_>) {
        let clients = &mut self.pictures.clients;
        if clients.len() <= view.viewer {
            clients.resize_with(view.viewer + 1, || None);
        }
        let picture = clients[view.viewer].get_or_insert_default();
        let passed = view.time - picture.time;
        // Several commands can come for one picture. After a late update the clock goes back, and
        // the legs wait.
        if passed != 0.0 {
            picture.advance(view, passed.clamp(0.0, 1.0), &self.models);
        }
        self.pictures.current = Some((view.viewer, view.placed.both(picture.seen)));
    }

    /// Poses the players as they are now.
    pub(crate) fn stop_showing(&mut self) {
        self.pictures.current = None;
    }

    /// Forgets what the client in `slot` has drawn: a new one connects.
    pub(crate) fn forget_picture(&mut self, slot: usize) {
        if let Some(picture) = self.pictures.clients.get_mut(slot) {
            *picture = None;
        }
    }

    /// The pose of the player `num` on the screen of the client whose command runs, at
    /// `origin`.
    pub(super) fn shown_pose(&self, num: usize, origin: [f32; 3]) -> Option<Pose> {
        let (viewer, shown) = self.pictures.current.filter(|_| self.pictures.on)?;
        let slot = num.checked_sub(1).filter(|&slot| shown.has(slot))?;
        let figure = &self.pictures.clients[viewer].as_ref()?.figures[slot];
        Some(figure.pose(origin))
    }

    /// The pose of a player nobody watches: as in `pose`, with the legs of the game's record.
    pub(super) fn walking_pose(pose: Pose, record: &PlayerBlend) -> Pose {
        Pose {
            angles: [0.0, pose.angles[YAW], pose.angles[ROLL]],
            yaw: gait_yaw_blend(record.yaw.trunc(), record.gaitsequence),
            pitch: record.pitch.trunc(),
            drawn: Some(Drawn {
                gaitframe: record.gaitframe,
                last: None,
            }),
            ..pose
        }
    }
}

impl Picture {
    /// Draws the next picture, `dt` seconds after the one before.
    fn advance(&mut self, view: &View<'_>, dt: f64, models: &[Option<std::sync::Arc<Model>>]) {
        self.time = view.time;
        let before = std::mem::take(&mut self.seen);
        for state in view.latest {
            // The list is sorted by number, so the players come first.
            let Ok(slot) = usize::try_from(state.number - 1) else {
                continue;
            };
            if slot >= MAX_CLIENTS {
                break;
            }
            if slot == view.viewer || state.health <= 0 {
                continue;
            }
            let model = usize::try_from(state.modelindex).ok();
            let Some(Some(model)) = model.and_then(|i| models.get(i)) else {
                continue;
            };
            let placed = view.placed.has(slot);
            let (origin, angles) = match find_ent_in_pack(state.number, view.older.entities) {
                Some(a) if placed => match find_ent_in_pack(state.number, view.newer.entities) {
                    Some(b) => (
                        between(a.origin, b.origin, view.frac),
                        turned(a.angles, b.angles, view.frac),
                    ),
                    None => (a.origin, a.angles),
                },
                _ => (state.origin, state.angles),
            };
            let figure = &mut self.figures[slot];
            let fresh = !placed || !before.has(slot);
            if figure.draw(model, state, origin, angles, view.time, dt, fresh) {
                self.seen.set(slot, true);
            }
        }
    }
}

impl Figure {
    /// Brings the figure to `state`, at `origin` and `angles`. `fresh` is set for a player that
    /// has just come into sight, whose sequence does not blend. False when the model does not
    /// have the sequence.
    #[allow(clippy::too_many_arguments)]
    fn draw(
        &mut self,
        model: &Model,
        state: &EntityState,
        origin: [f32; 3],
        angles: [f32; 3],
        time: f64,
        dt: f64,
        fresh: bool,
    ) -> bool {
        let sequences = model.sequences();
        let at = |index: i32| usize::try_from(index).ok().and_then(|i| sequences.get(i));
        let Some(seq) = at(state.sequence) else {
            return false;
        };

        // The gait.
        let mut moved = self.estimate_gait(origin, angles[YAW], dt);
        let mut turn = whole_turn(f64::from(angles[YAW]) - f64::from(self.gaityaw));
        if moved != 0.0 && turn.abs() > 120.0 {
            // The player walks backwards.
            let half = 180.0f64.copysign(turn);
            self.gaityaw -= half as f32;
            turn -= half;
            moved = -moved;
        }
        let yaw = 255.0 - (turn / 90.0 * 128.0 + 127.0).clamp(0.0, 255.0);
        self.yaw = gait_yaw_blend(yaw.trunc() as f32, state.gaitsequence);
        self.pitch = pitch_blend(angles[PITCH]);
        self.roll = angles[ROLL];
        if let Some(gait) = at(state.gaitsequence).filter(|_| state.gaitsequence != 0) {
            let frames = f64::from(gait.numframes.max(1));
            let step = if gait.linearmovement[0] > 0.0 {
                moved / f64::from(gait.linearmovement[0]) * frames
            } else {
                f64::from(state.framerate) * f64::from(gait.fps) * dt
            };
            self.gaitframe = (f64::from(self.gaitframe) + step).rem_euclid(frames) as f32;
            if state.gaitsequence == GAIT_JUMP && self.gaitsequence != GAIT_JUMP {
                self.gaitframe = 0.0;
            }
        }
        self.gaitsequence = state.gaitsequence;

        // The sequence. A packet has whole frames, and its times are in 1/100 s.
        let animtime = (f64::from(state.animtime) * 100.0).trunc() / 100.0;
        if fresh {
            self.before = state.sequence;
            self.began = f64::NEG_INFINITY;
        } else if state.sequence != self.sequence {
            self.before = self.sequence;
            self.began = animtime + 0.01;
        }
        self.sequence = state.sequence;
        let top = f64::from(seq.numframes - 1);
        let frame = if top <= 0.0 {
            0.0
        } else {
            let run = (time - animtime).max(0.0) * f64::from(state.framerate) * f64::from(seq.fps);
            let frame = f64::from(state.frame.trunc()) * top / 256.0 + run;
            if seq.flags & LOOPING != 0 {
                frame.rem_euclid(top)
            } else {
                frame.clamp(0.0, top - 0.001)
            }
        };
        self.frame = pose_frame(frame, seq.numframes);
        let left = 1.0 - (time - self.began) / CHANGE_SECONDS;
        self.last = None;
        if left <= 0.0 {
            self.stopped = frame as f32;
        } else if let Some(before) = at(self.before) {
            // The client takes the first frame for one past the last.
            let stopped = f64::from(self.stopped);
            let stopped = if stopped > f64::from(before.numframes - 1) {
                0.0
            } else {
                stopped
            };
            self.last = Some(LastSequence {
                sequence: self.before,
                frame: pose_frame(stopped, before.numframes),
                weight: left.min(1.0) as f32,
            });
        }
        true
    }

    /// Turns the legs: along the way the player went, or slowly after the view when it stands.
    /// Returns how far it went, 0 when it stands.
    fn estimate_gait(&mut self, origin: [f32; 3], yaw: f32, dt: f64) -> f64 {
        if dt == 0.0 {
            return 0.0;
        }
        let way: [f64; 3] =
            std::array::from_fn(|i| f64::from(origin[i]) - f64::from(self.origin[i]));
        self.origin = origin;
        let length = way.iter().map(|d| d * d).sum::<f64>().sqrt();
        if length / dt >= 5.0 && (way[0] != 0.0 || way[1] != 0.0) {
            self.gaityaw = way[1].atan2(way[0]).to_degrees() as f32;
            return length;
        }
        let turn = whole_turn(f64::from(yaw) - f64::from(self.gaityaw));
        if turn.abs() < 5.0 {
            self.yaw_modifier = 0.05;
        } else if turn.abs() > 90.0 {
            self.yaw_modifier = 3.5;
        }
        let share = if dt < 0.25 {
            dt * f64::from(self.yaw_modifier)
        } else {
            dt
        };
        let step = turn * share;
        if step.abs() >= 0.1 {
            self.gaityaw = ((f64::from(self.gaityaw) + step) % 360.0) as f32;
        }
        0.0
    }

    fn pose(&self, origin: [f32; 3]) -> Pose {
        Pose {
            frame: self.frame,
            sequence: self.sequence,
            angles: [0.0, self.gaityaw, self.roll],
            origin,
            controller: [CENTRED_CONTROLLER; 4],
            blending: [self.yaw as u8, self.pitch as u8],
            yaw: self.yaw,
            pitch: self.pitch,
            gaitsequence: self.gaitsequence,
            gaityaw: Some(self.gaityaw),
            drawn: Some(Drawn {
                gaitframe: self.gaitframe,
                last: self.last,
            }),
        }
    }
}

/// `frame` of a sequence of `numframes` frames in the unit of `Pose::frame`.
fn pose_frame(frame: f64, numframes: i32) -> f32 {
    if numframes <= 1 {
        return 0.0;
    }
    (frame * 256.0 / f64::from(numframes - 1)) as f32
}

/// The yaw blend, less for a walking player.
fn gait_yaw_blend(yaw: f32, gaitsequence: i32) -> f32 {
    if gaitsequence == GAIT_WALK {
        (yaw - WALK_YAW).max(0.0)
    } else {
        yaw
    }
}

/// The pitch blend: 255 up, 0 down.
fn pitch_blend(pitch: f32) -> f32 {
    let range = (f64::from(pitch) * 3.0).trunc().clamp(-45.0, 45.0);
    ((45.0 - range) * 255.0 / 90.0).trunc() as f32
}

/// An angle in degrees as -180..=180.
fn whole_turn(degrees: f64) -> f64 {
    let turn = degrees % 360.0;
    if turn > 180.0 {
        turn - 360.0
    } else if turn < -180.0 {
        turn + 360.0
    } else {
        turn
    }
}

/// The angles `frac` of the way from `a` to `b`, the short way round.
fn turned(a: [f32; 3], b: [f32; 3], frac: f32) -> [f32; 3] {
    std::array::from_fn(|i| {
        let turn = whole_turn(f64::from(b[i]) - f64::from(a[i]));
        (f64::from(a[i]) + turn * f64::from(frac)) as f32
    })
}

#[cfg(test)]
mod tests;
