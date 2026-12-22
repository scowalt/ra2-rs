//! What an impact looks like. The host reports each accepted impact once as a [`Strike`];
//! every machine turns the same strike into the same sparks, shrapnel and chassis mark.
//! Nothing here changes HP, scoring or physics.
use crate::{Vec3, health::ContactMaterial};
use serde::{Deserialize, Serialize};

/// Hits at or above this HP play the original `critical_hit.wav` and throw shrapnel.
pub const CRITICAL_HP: f32 = 35.;
/// Below this HP a hit leaves no chassis mark, as it leaves no dent.
pub const MARK_HP: f32 = 1.;
/// Strikes one robot can queue, or one network message can carry, before the oldest are dropped.
pub const MAX_STRIKES: usize = 64;

/// Chassis mark families, named after the original `Arenas/decals` images.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mark {
    Batter,
    Slash,
    Pierce,
    Fire,
}
impl Mark {
    /// `piercing` belongs to the striking part; the speeds are its closing and sliding speed.
    pub fn from_contact(piercing: f32, closing: f32, sliding: f32) -> Self {
        if sliding > closing {
            Self::Slash
        } else if piercing > 0. {
            Self::Pierce
        } else {
            Self::Batter
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Debris {
    Metal,
    Rubber,
}
impl From<ContactMaterial> for Debris {
    fn from(material: ContactMaterial) -> Self {
        if material == ContactMaterial::Rubber {
            Self::Rubber
        } else {
            Self::Metal
        }
    }
}

/// One authoritative impact, in the frame of the struck rigid body so that a client which
/// draws that body slightly late still shows the impact on its surface.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Strike {
    pub component: u16,
    /// Index into the robot's bodies.
    pub body: u16,
    pub point: Vec3,
    /// Unit vector out of the struck surface.
    pub outward: Vec3,
    /// Strength in HP before it is capped by what the part had left.
    pub hp: f32,
    pub sparks: bool,
    pub debris: Debris,
    pub mark: Option<Mark>,
    /// This strike used up the part's HP, so it broke off (or the chassis died).
    pub broke: bool,
}
impl Strike {
    pub fn valid(&self) -> bool {
        self.component < 256
            && self.body < 256
            && self.point.is_finite()
            && self.point.abs().max_element() < 1000.
            && self.outward.is_normalized()
            && self.hp.is_finite()
            && self.hp >= 0.
    }
    /// Particle counts for a full-detail scene.
    pub fn burst(&self) -> Burst {
        let critical = self.hp >= CRITICAL_HP;
        Burst {
            sparks: if self.sparks {
                (4. * self.hp.max(0.).sqrt()).round().clamp(2., 48.) as usize
            } else {
                0
            },
            shrapnel: if self.broke {
                16
            } else if critical {
                (4. + self.hp / 12.).min(16.) as usize
            } else {
                0
            },
            smoke: if self.broke { 5 } else { 0 },
            speed: (0.7 + self.hp.max(0.).sqrt() * 0.08).min(2.),
        }
    }
    /// Half-width in metres of the mark left on the chassis.
    pub fn mark_radius(&self) -> f32 {
        (0.05 + self.hp.max(0.).sqrt() * 0.018).min(0.28)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Burst {
    pub sparks: usize,
    pub shrapnel: usize,
    pub smoke: usize,
    /// Multiplier on launch speed.
    pub speed: f32,
}

/// Smoke puffs per second from a part with this fraction of its HP left. The original smokes
/// from failing internals as well as the hull; parts above half HP stay clean.
pub fn smoke_rate(fraction: f32, chassis: bool) -> f32 {
    let severity = ((0.5 - fraction) / 0.5).clamp(0., 1.);
    severity * if chassis { 14. } else { 5. }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn strike(hp: f32) -> Strike {
        Strike {
            component: 0,
            body: 0,
            point: Vec3::ZERO,
            outward: Vec3::Y,
            hp,
            sparks: true,
            debris: Debris::Metal,
            mark: Some(Mark::Batter),
            broke: false,
        }
    }
    #[test]
    fn sparks_grow_with_intensity_and_stay_bounded() {
        let counts = [1., 10., 60., 1e6].map(|hp| strike(hp).burst().sparks);
        assert!(counts.is_sorted() && counts[0] >= 2 && counts[0] < counts[2]);
        assert_eq!(counts[3], 48);
        let soft = Strike {
            sparks: false,
            ..strike(60.)
        };
        assert_eq!(soft.burst().sparks, 0);
    }
    #[test]
    fn shrapnel_needs_a_critical_hit_or_a_break() {
        assert_eq!(strike(CRITICAL_HP - 0.1).burst().shrapnel, 0);
        assert!(strike(CRITICAL_HP).burst().shrapnel > 0);
        let broke = Strike {
            broke: true,
            ..strike(2.)
        }
        .burst();
        assert!(broke.shrapnel > 0 && broke.smoke > 0);
        assert!(strike(1e6).burst().shrapnel <= 16);
    }
    #[test]
    fn only_heavily_damaged_parts_smoke() {
        assert_eq!(smoke_rate(1., true), 0.);
        assert_eq!(smoke_rate(0.5, false), 0.);
        assert!(smoke_rate(0.1, true) > smoke_rate(0.4, true));
        assert!(smoke_rate(0.1, true) > smoke_rate(0.1, false));
        assert_eq!(smoke_rate(-1., true), smoke_rate(0., true));
    }
    #[test]
    fn marks_follow_the_weapon_and_the_direction_of_motion() {
        assert_eq!(Mark::from_contact(0., 8., 1.), Mark::Batter);
        assert_eq!(Mark::from_contact(1., 8., 1.), Mark::Pierce);
        assert_eq!(Mark::from_contact(1., 2., 9.), Mark::Slash);
        assert!(strike(1.).mark_radius() < strike(100.).mark_radius());
        assert_eq!(strike(1e6).mark_radius(), 0.28);
    }
    #[test]
    fn hostile_strikes_are_rejected() {
        assert!(strike(5.).valid());
        for bad in [
            Strike {
                hp: f32::NAN,
                ..strike(1.)
            },
            Strike {
                hp: -1.,
                ..strike(1.)
            },
            Strike {
                outward: Vec3::ZERO,
                ..strike(1.)
            },
            Strike {
                point: Vec3::splat(f32::INFINITY),
                ..strike(1.)
            },
            Strike {
                body: 300,
                ..strike(1.)
            },
        ] {
            assert!(!bad.valid(), "{bad:?}");
        }
    }
}
