use super::*;
use crate::{
    editor::Editor,
    gameplay::device_tests::{TARGET, duel_as, enter_zone, robot, striking},
    plugins::{player_zones, tests::install},
    settings::EngineSettings,
    test_assets,
};

fn duel(path: &str, ids: [u32; 2]) -> App {
    let mut app = duel_as(
        ids,
        test_assets::robot(path),
        test_assets::robot(TARGET),
        5.,
    );
    install(&mut app, ID, false);
    install(&mut app, player_zones::ID, false);
    app
}

fn switch(app: &mut App, ai: bool, player: bool) {
    app.world_mut().resource_mut::<EngineSettings>().plugins =
        [(ID, ai), (player_zones::ID, player)]
            .into_iter()
            .filter(|(_, on)| *on)
            .map(|(id, _)| id.to_string())
            .collect();
    enter_zone(app, true);
    app.update();
    assert_eq!(app.world().resource::<Editor>().zone_wiring, player);
}

fn check_drivers(path: &str, scripted: bool) {
    for ids in [[1, 2], [2, 1]] {
        let mut app = duel(path, ids);
        let computer = ids[0] == 2;
        let mut struck = false;
        for (ai, player) in [
            (false, false),
            (true, false),
            (true, true),
            (false, true),
            (false, false),
        ] {
            switch(&mut app, ai, player);
            let r = robot(&app, 0);
            let expected = if computer { scripted || ai } else { player };
            let fire = r.automatic.iter().any(|c| c.fire);
            println!(
                "{} | {} | ai-zones {ai} | player-zones {player} | zone fire {fire}",
                r.document.as_ref().unwrap().name,
                if computer { "Computer" } else { "Player" }
            );
            assert_eq!(
                r.zones.iter().any(|z| z.occupied),
                computer || player,
                "{path}"
            );
            assert_eq!(fire, expected, "{path}");
            if !struck {
                assert_eq!(striking(&app), expected, "{path}");
                struck = expected;
            }
        }
    }
}

#[test]
#[ignore = "requires original robots and garage (RA2_GAME_DIR)"]
fn scripted_hammer_keeps_firing_with_either_switch() {
    check_drivers("AI/Team13/Bot2.bot", true);
}

#[test]
#[ignore = "requires original robots and garage (RA2_GAME_DIR)"]
fn a_workshop_wire_only_overrides_the_script_while_enabled() {
    let mut hammer = test_assets::robot("AI/Team13/Bot2.bot");
    let zone = hammer
        .components
        .iter()
        .position(|p| p.class == "SmartZone")
        .unwrap();
    let forward = hammer
        .controllers
        .iter()
        .find(|c| c.name.ends_with("Forward"))
        .unwrap()
        .position;
    let motor = hammer
        .bindings
        .iter()
        .find(|b| b.action == "Fire")
        .unwrap()
        .component;
    hammer.bindings.push(arena_core::robot::ControlBinding {
        component: zone,
        action: "Activate".into(),
        controller: forward,
        key: 0,
    });
    let mut app = duel_as([2, 1], hammer, test_assets::robot(TARGET), 5.);
    install(&mut app, ID, false);
    install(&mut app, player_zones::ID, false);
    for ai in [false, true, false] {
        switch(&mut app, ai, true);
        let commands = &robot(&app, 0).automatic;
        assert_eq!(commands[motor].fire, !ai);
        assert_eq!(commands.iter().any(|c| c.drive != 0.), ai);
    }
}

const CASSIUS: &str = "Robot Designs/Cassius.bot";
const FIRESTORM: &str = "Robot Designs/Firestorm.bot";

#[test]
#[ignore = "requires community Cassius and Firestorm packs in RA2_GAME_DIR"]
fn community_flippers_follow_only_their_drivers_switch() {
    for path in [CASSIUS, FIRESTORM] {
        check_drivers(path, false);
    }
}

#[test]
#[ignore = "requires community Cassius and Firestorm packs in RA2_GAME_DIR"]
fn community_flippers_still_fire_manually() {
    for (path, key) in [(CASSIUS, 28), (FIRESTORM, 57)] {
        for ai in [false, true] {
            let mut app = duel(path, [1, 2]);
            switch(&mut app, ai, false);
            assert!(!striking(&app));
            let mut session = app.world_mut().resource_mut::<Session>();
            let r = &mut session.robots[0];
            let doc = r.document.as_ref().unwrap();
            let samples: Vec<_> = doc
                .controllers
                .iter()
                .map(|c| {
                    c.keys
                        .iter()
                        .map(|k| f32::from(k[k.len() - 2] == key))
                        .collect()
                })
                .collect();
            r.commands = r.controls.evaluate(doc, &samples);
            app.update();
            assert!(striking(&app), "{path}");
        }
    }
}

#[test]
#[ignore = "requires community Cassius pack in RA2_GAME_DIR"]
fn community_host_does_not_treat_a_second_human_as_the_computer() {
    let mut app = duel(CASSIUS, [2, 1]);
    app.init_resource::<Multiplayer>();
    app.world_mut().resource_mut::<Multiplayer>().host = true;
    let mut session = app.world_mut().resource_mut::<Session>();
    session.network = true;
    session.authority = true;
    switch(&mut app, true, false);
    assert!(!striking(&app));
    switch(&mut app, false, true);
    assert!(striking(&app));
}

#[test]
#[ignore = "requires community Cassius pack in RA2_GAME_DIR"]
fn community_client_only_displays_the_hosts_zone_press() {
    let mut app = duel(CASSIUS, [1, 2]);
    app.world_mut().resource_mut::<Session>().network = true;
    app.world_mut().resource_mut::<Session>().authority = false;
    switch(&mut app, false, false);
    let mut session = app.world_mut().resource_mut::<Session>();
    let r = &mut session.robots[0];
    let doc = r.document.as_ref().unwrap();
    let flip = doc
        .bindings
        .iter()
        .find(|b| b.action == "Fire")
        .unwrap()
        .component;
    r.commands[flip].fire = true;
    r.show_zones(true);
    r.commands[flip].fire = false;
    assert!(r.command(flip).fire);
    r.show_zones(true);
    switch(&mut app, true, true);
    assert!(!robot(&app, 0).command(flip).fire);
}
