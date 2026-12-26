//! What the host of a room adds to the original's online play.
use super::*;

/// The host's wish in this frame. `clear` resets it to the original's rules, and a system that
/// runs between `clear` and `send` can add to it.
#[derive(Resource, Default)]
pub(crate) struct Wanted(pub HostRules);

pub(crate) fn clear(mut wanted: ResMut<Wanted>) {
    wanted.0 = HostRules::default();
}

/// Tells the host's session when the wish changes.
pub(crate) fn send(mut net: ResMut<Multiplayer>, wanted: Res<Wanted>) {
    if net.host
        && net.wanted_rules != wanted.0
        && net.service.as_ref().is_some_and(|service| {
            let request = service::Command::Game(Request::Rules(wanted.0));
            service.send(request).is_ok()
        })
    {
        net.wanted_rules = wanted.0;
    }
}

/// An app whose adapter hosts a room, and a reader of the rules it asked the session for.
#[cfg(test)]
pub(crate) fn probe(app: &mut App) -> impl FnMut(&mut App) -> Vec<HostRules> + use<> {
    let (tx, commands) = std::sync::mpsc::sync_channel(64);
    let (_, rx) = std::sync::mpsc::sync_channel(1);
    app.init_resource::<Wanted>()
        .insert_resource(Multiplayer {
            host: true,
            service: Some(service::Service {
                tx,
                rx: std::sync::Mutex::new(rx),
            }),
            ..default()
        })
        .add_systems(Update, (clear, send).chain());
    move |app| {
        app.update();
        commands
            .try_iter()
            .map(|command| match command {
                service::Command::Game(Request::Rules(rules)) => rules,
                _ => panic!("Unexpected command"),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_too_large_to_share_are_named_only_while_textures_are_shared() {
        let mut net = Multiplayer::default();
        net.unshared.insert(0, "Rivet: too large".into());
        let (settings, mut rules) = (net.settings.clone(), HostRules::default());
        for (share_textures, lines) in [(false, 0), (true, 1), (true, 1)] {
            rules.share_textures = share_textures;
            net.update_roster(settings.clone(), rules, vec![], Seats::new(), 0);
            assert_eq!(net.chat.log.all().count(), lines);
        }
    }
}
