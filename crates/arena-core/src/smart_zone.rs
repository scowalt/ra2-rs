//! Which controls a SmartZone presses, and what those controls do while pressed.
//! A BOT stores only a zone's name; the original AI scripts connect the name to
//! controls. Explicit wiring from the workshop comes first.
use crate::{mechanism::Command, robot::RobotDefinition};

/// Workshop action that wires a zone to a control.
pub const ACTION: &str = "Activate";
/// Index of a controller in the robot and of an input in the controller.
pub type Input = (usize, usize);

fn title(name: &str) -> &str {
    name.strip_prefix("Name:").unwrap_or(name).trim()
}
/// The scripts press the first input of a named control.
fn named<'a>(robot: &'a RobotDefinition, name: &'a str) -> impl Iterator<Item = Input> + 'a {
    robot
        .controllers
        .iter()
        .enumerate()
        .filter(move |(_, c)| {
            !c.keys.is_empty() && title(&c.name).eq_ignore_ascii_case(name.trim())
        })
        .map(|(i, _)| (i, 0))
}
/// `triggers` names the controls that the original AI scripts press for this zone.
pub fn resolve(robot: &RobotDefinition, zone: usize, triggers: &[String]) -> Vec<Input> {
    let wired: Vec<_> = robot
        .bindings
        .iter()
        .filter(|b| b.component == zone && b.action == ACTION)
        .filter_map(|b| {
            let c = robot
                .controllers
                .iter()
                .position(|c| c.position == b.controller)?;
            (b.key < robot.controllers[c].keys.len()).then_some((c, b.key))
        })
        .collect();
    if !wired.is_empty() {
        return wired;
    }
    let name = robot
        .components
        .get(zone)
        .and_then(|c| c.settings.get("zone"))
        .map_or("", |n| n.trim());
    if name.is_empty() {
        return vec![];
    }
    let same: Vec<_> = named(robot, name).collect();
    if !same.is_empty() {
        return same;
    }
    triggers.iter().flat_map(|t| named(robot, t)).collect()
}
/// Commands of every component while these inputs are held down. A burst weapon
/// ignores repeated requests until it has returned, then it fires again.
pub fn press(robot: &RobotDefinition, inputs: &[Input]) -> Vec<Command> {
    let mut result = vec![Command::default(); robot.components.len()];
    for b in &robot.bindings {
        let pressed = inputs
            .iter()
            .any(|&(c, key)| robot.controllers[c].position == b.controller && key == b.key);
        if pressed && let Some(part) = robot.components.get(b.component) {
            result[b.component].apply(&part.class, &b.action, 1., true);
        }
    }
    for c in &mut result {
        c.limit();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::robot::{ControlBinding, Controller, RobotComponent};
    fn robot(controls: &[(&str, usize)]) -> RobotDefinition {
        let mut r = crate::editor::Workshop::new().robot;
        for class in ["SmartZone", "BurstMotor", "SpinMotor"] {
            r.components.push(RobotComponent {
                parent: Some(0),
                parent_mount: 0,
                own_mount: 0,
                mounting: Default::default(),
                class: class.into(),
                definition: String::new(),
                settings: Default::default(),
            });
        }
        let zone = r.components.len() - 3;
        r.components[zone]
            .settings
            .insert("zone".into(), " Weapon ".into());
        for (i, (name, keys)) in controls.iter().enumerate() {
            r.controllers.push(Controller {
                name: format!("Name: {name}"),
                position: [i as i32, 2],
                kind: 1,
                keys: vec![vec![]; *keys],
            });
        }
        r
    }
    fn wire(r: &mut RobotDefinition, component: usize, control: i32, key: usize, action: &str) {
        r.bindings.push(ControlBinding {
            component,
            action: action.into(),
            controller: [control, 2],
            key,
        });
    }
    fn zone(r: &RobotDefinition) -> usize {
        r.components.len() - 3
    }
    #[test]
    fn wiring_beats_a_control_with_the_same_name_which_beats_the_ai_scripts() {
        let triggers = ["Fire".to_string(), "Missing".to_string()];
        let mut r = robot(&[("Fire", 1), ("WEAPON", 2), ("Lift", 2)]);
        let z = zone(&r);
        assert_eq!(resolve(&r, z, &triggers), [(1, 0)]);
        wire(&mut r, z, 2, 1, ACTION);
        assert_eq!(resolve(&r, z, &triggers), [(2, 1)]);
        // A stale binding to a removed control or input is not a wire.
        r.bindings[0].key = 5;
        assert_eq!(resolve(&r, z, &triggers), [(1, 0)]);
        r.controllers[1].name = "Name: Other".into();
        assert_eq!(resolve(&r, z, &triggers), [(0, 0)]);
        assert!(resolve(&r, z, &[]).is_empty());
        r.components[z].settings.clear();
        assert!(resolve(&r, z, &triggers).is_empty(), "unnamed zone");
    }
    #[test]
    fn a_pressed_control_drives_and_fires_everything_wired_to_that_input() {
        let mut r = robot(&[("Fire", 2)]);
        let (burst, spin) = (zone(&r) + 1, zone(&r) + 2);
        wire(&mut r, burst, 0, 0, "Fire");
        wire(&mut r, spin, 0, 0, "On/Off Counter-clockwise");
        wire(&mut r, burst, 0, 1, "Extend");
        let c = press(&r, &[(0, 0)]);
        assert!(c[burst].fire && c[burst].drive == 0.);
        assert_eq!(c[spin].drive, -1.);
        assert!(press(&r, &[]).iter().all(|c| !c.fire && c.drive == 0.));
    }
    #[test]
    fn pressing_through_a_zone_leaves_switches_and_toggles_alone() {
        let mut r = robot(&[("Fire", 1)]);
        let spin = zone(&r) + 2;
        wire(&mut r, spin, 0, 0, "On/Off Clockwise");
        let mut controls = crate::mechanism::Controls::default();
        controls.evaluate(&r, &[vec![0.]]);
        let before = controls.snapshot();
        assert_eq!(press(&r, &[(0, 0)])[spin].drive, 1.);
        assert_eq!(controls.snapshot(), before);
        assert_eq!(controls.evaluate(&r, &[vec![0.]])[spin].drive, 0.);
    }
}
