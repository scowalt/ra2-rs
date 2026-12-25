use super::*;
use arena_core::robot::{ControlBinding, Controller, RobotComponent};

#[test]
fn wiring_then_matching_control_then_scripts_then_majority() {
    let scripts = ZoneTriggers::parse(
        "list.append(('Hammer', 'Striker', {'triggers': ['Lift']}))\nlist.append(('Mod', 'Missing', {'zone':'weapon', 'trigger':'Lift'}))",
        [r#"
class A:
    self.zone = 'weapon'
    self.triggers = ['Srimech']
class B:
    self.zone = 'weapon'
    self.triggers = ['Fire']
class Striker:
    self.zone = 'weapon'
    self.triggers = ['Fire']
"#],
    );
    let mut r = arena_core::editor::Workshop::new().robot;
    r.name = "Hammer".into();
    let zone = r.components.len();
    r.components.push(RobotComponent {
        parent: Some(0),
        parent_mount: 0,
        own_mount: 0,
        mounting: Default::default(),
        class: "SmartZone".into(),
        definition: String::new(),
        settings: [("zone".into(), " Weapon ".into())].into(),
    });
    for (i, name) in ["Fire", "WEAPON", "Lift"].iter().enumerate() {
        r.controllers.push(Controller {
            name: format!("Name: {name}"),
            position: [i as i32, 2],
            kind: 1,
            keys: vec![vec![]; 2],
        });
    }
    r.bindings.push(ControlBinding {
        component: zone,
        action: "Activate".into(),
        controller: [2, 2],
        key: 1,
    });
    assert_eq!(inputs(&r, zone, &scripts), [(2, 1)]);
    r.bindings[0].key = 5;
    assert_eq!(inputs(&r, zone, &scripts), [(1, 0)]);
    r.controllers[1].name = "Name: Other".into();
    assert_eq!(inputs(&r, zone, &scripts), [(2, 0)]);
    r.name = "MOD".into();
    assert_eq!(inputs(&r, zone, &scripts), [(2, 0)]);
    r.name = "Mine".into();
    assert_eq!(inputs(&r, zone, &scripts), [(0, 0)]);
    r.components[zone].settings.clear();
    assert!(inputs(&r, zone, &scripts).is_empty());
}
