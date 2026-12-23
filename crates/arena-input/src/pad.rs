//! Gamepad mapping: which pad input presses which of the robot's keys.
//!
//! The left stick drives through the wiring analysis (see the game's drive map), so the keys it
//! covers are left out here. Every other bound key gets a pad input: the two halves of an analog
//! control share one axis, everything else takes the next free button.

use crate::layout::{Role, Spec};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    RightX,
    RightY,
    DPadX,
    DPadY,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    RightTrigger,
    South,
    East,
    West,
    North,
    RightBumper,
    LeftBumper,
    LeftTrigger,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Button(Button),
    Positive(Axis),
    Negative(Axis),
}

const PAIR_AXES: [Axis; 4] = [Axis::RightY, Axis::RightX, Axis::DPadY, Axis::DPadX];
const BUTTONS: [Button; 8] = [
    Button::RightTrigger,
    Button::South,
    Button::East,
    Button::West,
    Button::North,
    Button::RightBumper,
    Button::LeftBumper,
    Button::LeftTrigger,
];

/// One pad input bound to one native key code.
#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub source: Source,
    pub code: i32,
    pub name: String,
}

/// Assigns pad inputs to `specs` in wiring order. Keys beyond the pad's inputs stay unbound.
/// Inputs that the robot's own wiring already uses (`claimed`) are left out.
pub fn bindings(specs: &[Spec], claimed: impl Fn(Source) -> bool) -> Vec<Binding> {
    let mut out = Vec::new();
    let mut axes = PAIR_AXES
        .iter()
        .filter(|&&a| !claimed(Source::Positive(a)) && !claimed(Source::Negative(a)));
    let mut buttons = BUTTONS.iter().filter(|&&b| !claimed(Source::Button(b)));
    let mut paired = vec![false; specs.len()];
    for (i, plus) in specs.iter().enumerate() {
        if plus.role != Role::Plus {
            continue;
        }
        let Some(j) = specs
            .iter()
            .position(|m| m.role == Role::Minus && m.group == plus.group)
        else {
            continue;
        };
        let Some(&axis) = axes.next() else { break };
        paired[i] = true;
        paired[j] = true;
        out.push(Binding {
            source: Source::Positive(axis),
            code: plus.code,
            name: plus.name.clone(),
        });
        out.push(Binding {
            source: Source::Negative(axis),
            code: specs[j].code,
            name: specs[j].name.clone(),
        });
    }
    for (spec, _) in specs.iter().zip(&paired).filter(|(_, p)| !**p) {
        let Some(&button) = buttons.next() else { break };
        out.push(Binding {
            source: Source::Button(button),
            code: spec.code,
            name: spec.name.clone(),
        });
    }
    out
}

/// Stick and trigger readings below this are noise from a resting pad.
pub const DEAD_ZONE: f32 = 0.15;

pub fn dead_zone(v: f32) -> f32 {
    if v.abs() < DEAD_ZONE {
        0.0
    } else {
        (v.signum() * (v.abs() - DEAD_ZONE) / (1.0 - DEAD_ZONE)).clamp(-1.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(group: u32, role: Role, code: i32) -> Spec {
        Spec {
            id: format!("{group}:{code}"),
            group,
            role,
            name: format!("c{group}"),
            key: String::new(),
            code,
        }
    }

    #[test]
    fn analog_pairs_share_an_axis_and_the_rest_take_buttons_in_wiring_order() {
        let specs = [
            spec(0, Role::Button, 57),
            spec(1, Role::Plus, 16),
            spec(1, Role::Minus, 18),
            spec(2, Role::Switch, 44),
        ];
        let b = bindings(&specs, |_| false);
        let find = |code| b.iter().find(|b| b.code == code).unwrap().source;
        assert_eq!(find(16), Source::Positive(Axis::RightY));
        assert_eq!(find(18), Source::Negative(Axis::RightY));
        assert_eq!(find(57), Source::Button(Button::RightTrigger));
        assert_eq!(find(44), Source::Button(Button::South));
    }

    #[test]
    fn a_plus_without_its_minus_is_a_button() {
        let b = bindings(&[spec(3, Role::Plus, 30)], |_| false);
        assert_eq!(b[0].source, Source::Button(Button::RightTrigger));
    }

    #[test]
    fn keys_beyond_the_pad_stay_unbound() {
        let specs: Vec<_> = (0..12).map(|i| spec(i, Role::Button, i as i32)).collect();
        assert_eq!(bindings(&specs, |_| false).len(), BUTTONS.len());
    }

    #[test]
    fn inputs_claimed_by_the_wiring_are_skipped() {
        let specs = [
            spec(0, Role::Button, 57),
            spec(1, Role::Plus, 16),
            spec(1, Role::Minus, 18),
        ];
        let b = bindings(&specs, |s| {
            matches!(
                s,
                Source::Button(Button::RightTrigger) | Source::Negative(Axis::RightY)
            )
        });
        let find = |code| b.iter().find(|b| b.code == code).unwrap().source;
        assert_eq!(find(57), Source::Button(Button::South));
        assert_eq!(find(16), Source::Positive(Axis::RightX));
    }

    #[test]
    fn a_resting_stick_requests_nothing_and_full_deflection_everything() {
        assert_eq!(dead_zone(0.1), 0.0);
        assert_eq!(dead_zone(-0.1), 0.0);
        assert_eq!(dead_zone(1.0), 1.0);
        assert_eq!(dead_zone(-1.0), -1.0);
    }
}
