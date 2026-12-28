//! Damage a robot carries from one event match to the next, and what the repair bench charges
//! to undo it.
use crate::{Vec3, health::Health, robot::RobotDefinition};
use std::collections::BTreeMap;

/// The original bench gives half an hour between rounds.
pub const BENCH_SECONDS: u32 = 30 * 60;
/// Restoring a part with no HP left. A part that lost only some of its HP takes the same share of
/// this time, as in the original (`0x4d671b`). See docs/COMPETITION_EVENTS.md.
pub const FULL_REPAIR_SECONDS: u32 = 20 * 60;

/// Shares of a part's full HP. The two are apart because only `left` can break a part off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartWear {
    /// Left after direct hits on a part that another part carries. It breaks off its mount
    /// when this reaches zero.
    pub left: f32,
    /// Lost by a part fixed to the chassis, which stays on.
    pub internal: f32,
}
impl PartWear {
    pub fn destroyed(&self) -> bool {
        self.left <= 0.
    }
}

/// Everything here is damage: an undamaged robot has an empty `Wear`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wear {
    /// The damaged components. A destroyed one was knocked off, except the chassis, component 0,
    /// which has no mount.
    pub parts: BTreeMap<usize, PartWear>,
    /// Chassis skin vertices that were pushed away from the design, by index.
    pub dents: BTreeMap<usize, Vec3>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Repair {
    pub component: usize,
    pub seconds: u32,
    pub knocked_off: bool,
}

impl Wear {
    pub fn new(health: &Health, dents: BTreeMap<usize, Vec3>) -> Self {
        Self {
            parts: health
                .parts
                .iter()
                .map(|part| PartWear {
                    left: part.current.max(0.) / part.maximum,
                    internal: part.internal / part.maximum,
                })
                .enumerate()
                .filter(|(_, part)| part.left < 1. || part.internal > 0.)
                .collect(),
            dents,
        }
    }
    /// The repairs on offer, knocked-off parts first and then in component order. A part that came
    /// off together with the part it was mounted on is not an item of its own: it returns with its
    /// mount.
    pub fn repairs(&self) -> Vec<Repair> {
        let mut repairs: Vec<_> = self
            .parts
            .iter()
            .map(|(&component, part)| {
                let lost = (1. - part.left + part.internal).min(1.);
                Repair {
                    component,
                    seconds: ((FULL_REPAIR_SECONDS as f32 * lost).round() as u32).max(1),
                    knocked_off: component > 0 && part.destroyed(),
                }
            })
            .collect();
        repairs.sort_by_key(|repair| !repair.knocked_off);
        repairs
    }
    pub fn repair(&mut self, component: usize) {
        self.parts.remove(&component);
        if component == 0 {
            self.dents.clear();
        }
    }
    /// Takes the damage out of fresh health and disconnects what was knocked off. Returns the
    /// mounts that are broken.
    pub fn apply(&self, health: &mut Health, robot: &RobotDefinition) -> Vec<usize> {
        for (&component, wear) in &self.parts {
            if let Some(part) = health.parts.get_mut(component) {
                part.current = part.maximum * wear.left;
                part.internal = part.maximum * wear.internal;
            }
        }
        let broken: Vec<_> = self
            .repairs()
            .into_iter()
            .filter(|repair| repair.knocked_off)
            .map(|repair| repair.component)
            .collect();
        for &mount in &broken {
            health.disconnect(robot, mount);
        }
        broken
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::health::PartHealth;

    fn robot(parents: &[usize]) -> RobotDefinition {
        let mut robot = crate::editor::Workshop::new().robot;
        for &parent in parents {
            let mut part = robot.components[0].clone();
            part.parent = Some(parent);
            robot.components.push(part);
        }
        robot
    }
    fn health(parts: usize) -> Health {
        Health {
            parts: vec![PartHealth::new(400., true); parts],
            ..Default::default()
        }
    }

    #[test]
    fn repair_time_is_the_lost_share_of_twenty_minutes() {
        let mut worn = health(4);
        worn.apply(0, 100., Vec3::ZERO);
        worn.apply(1, 400., Vec3::ZERO);
        worn.apply(3, 0.01, Vec3::ZERO);
        let wear = Wear::new(&worn, BTreeMap::new());
        assert_eq!(
            wear.repairs()
                .into_iter()
                .map(|r| (r.component, r.seconds, r.knocked_off))
                .collect::<Vec<_>>(),
            [(1, 1200, true), (0, 300, false), (3, 1, false)]
        );
        assert_eq!(Wear::new(&health(4), BTreeMap::new()), Wear::default());
    }

    #[test]
    fn a_spent_chassis_takes_twenty_minutes_and_is_not_knocked_off() {
        let mut worn = health(1);
        worn.apply(0, 400., Vec3::ZERO);
        worn.apply(0, 41., Vec3::ZERO);
        assert_eq!(worn.critical_hits, 1);
        let wear = Wear::new(&worn, BTreeMap::new());
        assert_eq!(wear.parts[&0].left, 0.);
        assert_eq!(
            wear.repairs(),
            [Repair {
                component: 0,
                seconds: FULL_REPAIR_SECONDS,
                knocked_off: false
            }]
        );
        let mut next = health(1);
        assert!(wear.apply(&mut next, &robot(&[])).is_empty());
        assert_eq!((next.parts[0].current, next.critical_hits), (0., 0));
        assert!(next.operational(0));
    }

    #[test]
    fn a_knocked_off_mount_takes_its_parts_along_until_it_is_repaired() {
        // 1 carries 2, which carries 3. Part 3 broke off first, then mount 1 with part 2 on it.
        let design = robot(&[0, 1, 2, 0]);
        let mut worn = health(5);
        worn.apply(2, 100., Vec3::ZERO);
        worn.apply(3, 400., Vec3::ZERO);
        worn.disconnect(&design, 3);
        worn.apply(1, 400., Vec3::ZERO);
        worn.disconnect(&design, 1);
        let mut wear = Wear::new(&worn, BTreeMap::new());

        let mut next = health(5);
        assert_eq!(wear.apply(&mut next, &design), [1, 3]);
        let attached = |h: &Health| h.parts.iter().map(|p| p.attached).collect::<Vec<_>>();
        assert_eq!(attached(&next), attached(&worn));
        assert_eq!(attached(&next), [true, false, false, false, true]);
        assert_eq!(next.parts[2].current, 300.);

        wear.repair(1);
        let mut next = health(5);
        assert_eq!(wear.apply(&mut next, &design), [3]);
        assert_eq!(attached(&next), [true, true, true, false, true]);
        assert_eq!(
            next.parts.iter().map(|p| p.current).collect::<Vec<_>>(),
            [400., 400., 300., 0., 400.]
        );
    }

    #[test]
    fn a_part_worn_out_by_chassis_hits_takes_the_full_time_but_stays_mounted() {
        let design = robot(&[0, 1]);
        let mut worn = health(3);
        worn.apply(1, 100., Vec3::ZERO);
        worn.parts[1].internal = 400.;
        worn.parts[2].internal = 100.;
        let mut wear = Wear::new(&worn, BTreeMap::new());
        assert_eq!(
            wear.repairs()
                .into_iter()
                .map(|r| (r.component, r.seconds, r.knocked_off))
                .collect::<Vec<_>>(),
            [(1, 1200, false), (2, 300, false)]
        );
        let mut next = health(3);
        assert!(wear.apply(&mut next, &design).is_empty());
        for (part, was) in next.parts.iter().zip(&worn.parts) {
            assert!(part.attached);
            assert_eq!((part.current, part.internal), (was.current, was.internal));
        }
        wear.repair(1);
        wear.repair(2);
        assert_eq!(wear, Wear::default());
    }

    #[test]
    fn repairing_the_chassis_also_beats_out_its_dents() {
        let mut worn = health(2);
        worn.apply(0, 40., Vec3::ZERO);
        worn.apply(1, 40., Vec3::ZERO);
        let mut wear = Wear::new(&worn, [(7, Vec3::X)].into());
        wear.repair(1);
        assert_eq!(wear.dents.len(), 1);
        wear.repair(0);
        assert_eq!(wear, Wear::default());
    }
}
