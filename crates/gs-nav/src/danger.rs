//! How dangerous each area is for a team. The bots avoid the places where they died.

use crate::geom::{diff, length, Vec3};
use crate::mesh::{AreaId, NavMesh};
use crate::search::NavSearch;
use crate::world::NavWorld;

/// MAX_AREA_TEAMS.
const TEAMS: usize = 2;

#[derive(Clone, Copy, Debug, Default)]
struct Danger {
    amount: f32,
    /// When `amount` was right.
    time: f32,
}

/// `m_danger` and `m_dangerTimestamp` of every area, which the mesh does not hold here. The
/// teams are 0 and 1.
#[derive(Debug, Default)]
pub struct DangerMap {
    /// Indexed by [`AreaId`].
    areas: Vec<[Danger; TEAMS]>,
}

impl DangerMap {
    /// Also returns the amounts before they are rounded.
    fn decayed(&mut self, area: AreaId, now: f32) -> (&mut [Danger; TEAMS], [f64; TEAMS]) {
        // One kill is 1. It is forgotten after two minutes.
        const DECAY_RATE: f32 = 1.0 / 120.0;
        let index = area.index();
        if index >= self.areas.len() {
            self.areas.resize(index + 1, Default::default());
        }
        let teams = &mut self.areas[index];
        let mut amounts = [0.0; TEAMS];
        for (danger, amount) in teams.iter_mut().zip(&mut amounts) {
            let decay = f64::from(DECAY_RATE) * (f64::from(now) - f64::from(danger.time));
            *amount = f64::from(danger.amount) - decay;
            if *amount < 0.0 {
                *amount = 0.0;
            }
            danger.amount = *amount as f32;
            danger.time = now;
        }
        (teams, amounts)
    }

    pub fn increase(&mut self, area: AreaId, team: usize, amount: f64, now: f32) {
        let danger = &mut self.decayed(area, now).0[team].amount;
        *danger = (f64::from(*danger) + amount) as f32;
    }

    /// The danger right now. Each question rounds the amount again, so the map changes.
    pub fn get(&mut self, area: AreaId, team: usize, now: f32) -> f32 {
        self.decayed(area, now).0[team].amount
    }

    /// The full amount for `start`, and a part for each area on the same floor within the radius.
    /// As in the original, that part grows with the distance.
    #[allow(clippy::too_many_arguments)]
    pub fn increase_nearby(
        &mut self,
        search: &mut NavSearch,
        mesh: &NavMesh,
        team: usize,
        amount: f32,
        start: AreaId,
        pos: Vec3,
        max_radius: f32,
        now: f32,
    ) {
        search.begin(mesh);
        search.visit_later(start, None, 0.0);
        let (amount, max_radius) = (f64::from(amount), f64::from(max_radius));
        self.increase(start, team, amount, now);
        while let Some((area, _)) = search.next_visit() {
            for &to in mesh[area].connect.iter().flatten().flatten() {
                let distance = length(diff(mesh[to].center, pos));
                if !search.is_marked(to) && distance <= max_radius {
                    search.visit_later(to, Some(area), 0.0);
                    self.increase(to, team, amount * distance / max_radius, now);
                }
            }
        }
    }

    /// A beam on each dangerous area, red for team 0 and blue for team 1.
    pub fn draw(&mut self, mesh: &NavMesh, now: f32, world: &mut dyn NavWorld) {
        for (id, area) in mesh.areas() {
            let [x, y, _] = area.center;
            let z = area.z_at(x, y) as f32;
            let mut beam = |danger: f64, color| {
                let is_dangerous = danger > f64::from(0.1_f32);
                if is_dangerous {
                    let top = (danger * 10.0 + f64::from(z)) as f32;
                    world.beam([x, y, z], [x, y, top], 3, color);
                }
                is_dangerous
            };
            let (stored, [red, mut blue]) = self.decayed(id, now);
            // The published game reads the second danger again after a beam.
            if beam(red, [255, 0, 0]) {
                blue = stored[1].amount.into();
            }
            beam(blue, [0, 0, 255]);
        }
    }

    /// Forgets everything, for a new mesh.
    pub fn clear(&mut self) {
        self.areas.clear();
    }
}
