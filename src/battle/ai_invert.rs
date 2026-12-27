//! The original's `Invert` tactic and the handlers in `AI/*.py`.
use arena_core::{
    robot::RobotDefinition,
    smart_zone::{self, Input},
};
use ra2_formats::ai_scripts::Overturned;

/// Throttle and turn (1 is right) of the common `InvertHandler`, in its order.
const DIRECTIONS: [(f32, f32); 8] = [
    (1., -1.),
    (0., -1.),
    (-1., -1.),
    (1., 0.),
    (-1., 0.),
    (1., 1.),
    (0., 1.),
    (-1., 1.),
];
const TICKS_PER_DIRECTION: usize = 4;
const TICKS_BETWEEN_STRIKES: usize = 8;

pub(super) struct Invert {
    response: Option<Overturned<Input>>,
    /// Script ticks that the handler has run. It is a generator, so it never starts over.
    ticks: usize,
    /// Whether `Unstuck` comes before `Invert`. They have the same priority, and the
    /// original's sort leaves the one in front that was there first.
    unstuck_first: bool,
}

impl Invert {
    pub fn new(robot: &RobotDefinition, script: Option<Overturned>) -> Self {
        let response = script.and_then(|script| match script {
            Overturned::FightsOn => Some(Overturned::FightsOn),
            Overturned::DrivesAbout => Some(Overturned::DrivesAbout),
            Overturned::Strikes(controls) => {
                let inputs = smart_zone::resolve(robot, &controls);
                (!inputs.is_empty()).then_some(Overturned::Strikes(inputs))
            }
        });
        Self {
            response,
            ticks: 0,
            unstuck_first: false,
        }
    }

    pub fn wins(&mut self, upside_down: bool, unstuck: bool) -> bool {
        let invert = upside_down
            && matches!(
                self.response,
                Some(Overturned::DrivesAbout | Overturned::Strikes(_))
            );
        if invert != unstuck {
            self.unstuck_first = unstuck;
        }
        invert && !(unstuck && self.unstuck_first)
    }

    pub fn execute(&mut self) -> (f32, f32) {
        let direction = self.ticks / TICKS_PER_DIRECTION;
        self.ticks += 1;
        match self.response {
            Some(Overturned::DrivesAbout) => DIRECTIONS[direction % DIRECTIONS.len()],
            _ => (0., 0.),
        }
    }

    /// A weapon handler releases all keys between strikes. Other handlers use normal controls.
    pub fn strikes(&self) -> Option<&[Input]> {
        let Overturned::Strikes(inputs) = self.response.as_ref()? else {
            return None;
        };
        Some(if self.ticks % TICKS_BETWEEN_STRIKES == 1 {
            inputs
        } else {
            &[]
        })
    }

    pub fn fights_on(&self, upside_down: bool) -> bool {
        upside_down && matches!(self.response, Some(Overturned::FightsOn))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invert(script: Overturned) -> Invert {
        let mut robot = arena_core::editor::Workshop::new().robot;
        for (i, name) in ["Forward", "Fire"].into_iter().enumerate() {
            robot.controllers.push(arena_core::robot::Controller {
                name: format!("Name: {name}"),
                position: [i as i32, 0],
                kind: 1,
                keys: vec![vec![]],
            });
        }
        Invert::new(&robot, Some(script))
    }

    #[test]
    fn being_stuck_first_keeps_a_robot_from_getting_up() {
        for (states, chosen) in [
            (&[(true, false), (true, true), (true, true)][..], [true; 3]),
            (&[(true, true); 3], [true; 3]),
            (
                &[(false, true), (true, true), (true, false)],
                [false, false, true],
            ),
            (&[(false, false), (false, true), (false, false)], [false; 3]),
        ] {
            let mut invert = invert(Overturned::DrivesAbout);
            let got: Vec<_> = states
                .iter()
                .map(|&(upside_down, stuck)| invert.wins(upside_down, stuck))
                .collect();
            assert_eq!(got, chosen, "{states:?}");
        }
    }

    #[test]
    fn a_robot_without_the_named_control_keeps_to_the_fight() {
        let strikes = |control: &str| Overturned::Strikes(vec![control.into()]);
        assert!(invert(strikes("Fire")).wins(true, false));
        assert!(!invert(strikes("Flip")).wins(true, false));
        assert!(!invert(Overturned::FightsOn).wins(true, false));
    }
}
