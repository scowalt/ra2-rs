//! Online players send each other the part textures that differ from their own files. The
//! original sends none, and every machine draws all parts from its own.
use super::while_on;
use crate::multiplayer::rules;
use bevy::prelude::*;

pub(super) const ID: &str = "shared-textures";

pub(super) fn add(app: &mut App) {
    app.add_systems(
        Update,
        while_on(ID, share.after(rules::clear).before(rules::send)),
    );
}

fn share(mut wanted: ResMut<rules::Wanted>) {
    wanted.0.share_textures = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        multiplayer::testing::{Player, Room, chat, repainted, replaced, session},
        plugins::tests::install,
        settings::EngineSettings,
    };

    #[test]
    fn the_host_asks_for_it_only_while_the_plugin_is_on() {
        for (enabled, expected) in [(false, false), (true, true)] {
            let mut app = App::new();
            let mut asked = rules::probe(&mut app);
            install(&mut app, ID, enabled);
            let rules = asked(&mut app);
            assert_eq!(rules.len(), usize::from(expected));
            assert!(
                rules
                    .iter()
                    .all(|r| r.share_textures && !r.computer_stands_in)
            );
            assert!(asked(&mut app).is_empty(), "asked twice");
        }
    }

    /// The host's game and a guest who repainted every part.
    fn lobby() -> (Room, usize) {
        let scout = crate::test_assets::robot("AI/Team0/Bot0.bot");
        let paint = repainted(&scout);
        let parts = paint.len();
        assert!(parts > 1);
        let players = [(true, vec![]), (false, paint)].map(|(game, paint)| Player {
            robot: scout.clone(),
            game,
            paint,
        });
        let room = Room::open("box", 0, &players, |app| install(app, ID, false));
        (room, parts)
    }
    fn switch(room: &mut Room, on: bool) {
        let mut settings = room.app(0).world_mut().resource_mut::<EngineSettings>();
        if on {
            settings.plugins.insert(ID.into());
        } else {
            settings.plugins.remove(ID);
        }
    }
    fn told(room: &mut Room) -> Vec<String> {
        let lines = chat(room.app(0)).into_iter();
        lines
            .filter(|line| line.contains("custom texture"))
            .collect()
    }

    #[test]
    #[ignore = "requires original robots and arenas (RA2_GAME_DIR)"]
    fn without_it_a_guests_parts_are_drawn_from_the_hosts_own_files() {
        let (mut room, _) = lobby();
        room.run(1.);
        assert_eq!(told(&mut room), Vec::<String>::new());
        room.play();
        assert!(replaced(room.app(0), 1).is_empty());
        assert!(session(room.app(0)).robots[1].textures.is_empty());
    }

    #[test]
    #[ignore = "requires original robots and arenas (RA2_GAME_DIR)"]
    fn switched_in_the_lobby_it_brings_and_drops_the_chosen_robots_parts() {
        let (mut room, parts) = lobby();
        room.request(0, arena_net_io::session::Request::Ready(true));
        room.request(1, arena_net_io::session::Request::Ready(true));
        room.until(5., "Ready", |room| room.node(0).can_start());
        for _ in 0..2 {
            switch(&mut room, true);
            room.until(10., "The textures", |room| {
                replaced(room.app(0), 1).len() == parts && room.node(0).can_start()
            });
            let ready = |room: &Room| room.node(0).players.values().all(|p| p.ready);
            assert!(ready(&room));
            switch(&mut room, false);
            room.run(0.5);
            assert!(replaced(room.app(0), 1).is_empty());
            assert!(ready(&room) && room.node(0).can_start());
        }
        assert!(
            told(&mut room)[0].starts_with("Getting "),
            "{:?}",
            told(&mut room)
        );
        switch(&mut room, true);
        room.run(0.5);
        room.play();
        assert_eq!(session(room.app(0)).robots[1].textures.len(), parts);
    }
}
