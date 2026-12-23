//! Original Multiplayer / IP Connect / Create / Prematch GIBs and native robot picker.
use super::*;
use crate::{
    legacy_ui::widgets::{patch, text},
    legacy_ui::{Cell, State, UiEvent, assets::LegacyAssets, controls::set, widgets::*},
};
use arena_core::match_rules::Mode;
use arena_net::password::MAX_PASSWORD_CHARS;
use bevy::clipboard::Clipboard;
use ra2_formats::gib::Widget;
const MODES: [(&str, Mode); 5] = [
    ("deathmatch checkbox", Mode::Deathmatch),
    ("battle royal checkbox", Mode::BattleRoyal),
    ("teams checkbox", Mode::Teams),
    ("tabletop checkbox", Mode::TableTop),
    ("kingofhill checkbox", Mode::KingOfHill),
];
pub(super) fn mode(n: u8) -> Mode {
    MODES.get(n as usize).map_or(Mode::Deathmatch, |(_, m)| *m)
}
fn show_error(n: &mut Multiplayer, r: Result<(), String>) {
    if let Err(e) = r {
        n.error = Some(e);
    }
}
#[allow(clippy::too_many_arguments)]
pub(super) fn input(
    mut net: ResMut<Multiplayer>,
    mut battle: ResMut<battle::Session>,
    mut events: ResMut<legacy_ui::Events>,
    mut state: ResMut<State>,
    mut nav: ResMut<Navigation>,
    mut sounds: ResMut<crate::ui_sound::Sounds>,
    mut draft: ResMut<crate::frontend::Draft>,
    settings: Res<crate::settings::EngineSettings>,
    mut clipboard: ResMut<Clipboard>,
    mut editor: ResMut<crate::editor::Editor>,
    catalog: Res<Catalog>,
    time: Res<Time<Real>>,
) {
    if nav.page != Page::Multiplayer {
        return;
    }
    if let Some((slot, index)) = net.editing.take() {
        if let Some(entry) = battle.library.get_mut(index) {
            if let Ok(bytes) = std::fs::read(&entry.path)
                && let Ok(robot) = ra2_formats::bot::decode(&bytes)
            {
                entry.robot = Arc::new(robot);
            }
        }
        let result = if net.is_local(slot) {
            net.choose(&battle, &catalog, index)
        } else {
            net.choose_computer(&battle, &catalog, slot, index)
        };
        show_error(&mut net, result);
    }
    for event in std::mem::take(&mut events.0) {
        let event = match event {
            UiEvent::Submit(field) if field == "chat textbox" && net.screen == Screen::Lobby => {
                let message = std::mem::take(&mut net.chat.draft);
                net.say(message);
                state.focused = field;
                net.revision += 1;
                continue;
            }
            UiEvent::Submit(field)
                if field == PASSWORD_FIELD
                    && net.password_prompt.is_some()
                    && net.error.is_none() =>
            {
                net.answer_password();
                net.revision += 1;
                continue;
            }
            UiEvent::Submit(field) if field == "IP address" && net.ip_dialog => UiEvent::Activate {
                double: false,
                name: "connect button".into(),
                owner: String::new(),
                point: Vec2::ZERO,
            },
            other => other,
        };
        match event {
            UiEvent::Activate {
                name,
                owner,
                double,
                ..
            } => {
                if net.screen == Screen::Lobby
                    && !net.picker
                    && !double
                    && name.split_once('/').is_some_and(|(_, control)| {
                        matches!(control, "team name" | "bot name" | "bot img")
                    })
                {
                    continue;
                }
                sounds.play("Sounds/button_click.wav");
                if let Some(choice) = crate::legacy_ui::widgets::dropdown(&mut state, &name, &owner)
                {
                    if let crate::legacy_ui::widgets::Choice::Selected {
                        field,
                        value: choice_value,
                    } = choice
                    {
                        value(&mut net, &battle, &mut state, &field, &choice_value);
                        net.revision += 1;
                    }
                    continue;
                }
                if net.error.is_some() {
                    if ["ok button", "cancel button"].contains(&name.as_str()) {
                        net.error = None;
                    }
                    net.revision += 1;
                    continue;
                }
                if net.help {
                    if name == "close button" {
                        net.help = false;
                        net.revision += 1;
                    }
                    continue;
                }
                if net.password_prompt.is_some() {
                    match name.as_str() {
                        "ok button" => net.answer_password(),
                        "cancel button" => net.disconnect(),
                        _ => {}
                    }
                } else if net.ip_dialog {
                    match name.as_str() {
                        "cancel button" => net.ip_dialog = false,
                        "connect button" => {
                            if net.join_iroh && net.join_input.parse::<JoinTarget>().is_err() {
                                continue;
                            }
                            let route = if net.join_iroh {
                                net.join_input.parse().map(JoinRoute::Internet)
                            } else {
                                service::address(&net.ip).map(JoinRoute::Lan)
                            };
                            let result = route.and_then(|route| net.join(route));
                            show_error(&mut net, result);
                        }
                        _ => {}
                    }
                } else if let Some(slot) = net.ejecting {
                    if name == "yes button" {
                        net.send(Request::Eject(slot));
                    }
                    if ["yes button", "no button"].contains(&name.as_str()) {
                        net.ejecting = None;
                    }
                } else if net.picker {
                    match name.as_str() {
                        "cancel button" => net.picker = false,
                        "ok button" => {
                            if let Some(i) = net.picker_bot {
                                let result = if let Some(slot) = net.picker_slot {
                                    net.choose_computer(&battle, &catalog, slot, i)
                                } else {
                                    net.choose(&battle, &catalog, i)
                                };
                                show_error(&mut net, result);
                                net.picker = false;
                            }
                        }
                        _ => {
                            if let Some(i) = name
                                .strip_prefix("robot:")
                                .and_then(|n| n.parse::<usize>().ok())
                            {
                                net.picker_bot = Some(i);
                            }
                        }
                    }
                } else {
                    if net.screen == Screen::Browse
                        && let Some(lobby) = name
                            .strip_prefix("server:")
                            .and_then(|s| s.parse::<u64>().ok())
                            .and_then(|id| net.server_list.get(&id))
                        && let Some(route) = lobby.lan.map(JoinRoute::Lan).or_else(|| {
                            lobby
                                .internet
                                .map(|c| JoinRoute::Internet(JoinTarget::Known(c)))
                        })
                    {
                        net.join_input.clear();
                        let result = net.join(route);
                        show_error(&mut net, result);
                    }
                    if let Some(index) = name
                        .strip_prefix("arena:")
                        .and_then(|n| n.parse::<usize>().ok())
                        && let Some(a) = battle.arenas.get(index)
                        && a.modes.contains(&mode(net.settings.mode))
                    {
                        net.settings.arena = a.key.clone();
                    }
                    if let Some(i) = MODES.iter().position(|(key, _)| *key == name) {
                        net.settings.mode = i as u8;
                        if battle
                            .arenas
                            .iter()
                            .find(|a| a.key == net.settings.arena)
                            .is_none_or(|a| !a.modes.contains(&mode(i as u8)))
                            && let Some(a) = battle
                                .arenas
                                .iter()
                                .find(|a| a.modes.contains(&mode(i as u8)))
                        {
                            net.settings.arena = a.key.clone();
                        }
                    }
                    match name.as_str() {
                        "IROH button" | "Internet radio but" | "Internet Label"
                            if net.screen == Screen::Browse =>
                        {
                            net.join_iroh = true;
                            net.ip_dialog = true;
                            state.focused = "IP address".into();
                        }
                        "generate invite" | "regenerate invite"
                            if net.host && net.screen == Screen::Lobby =>
                        {
                            let (invite, command) = match (&net.invite, name.as_str()) {
                                (None, "generate invite") => {
                                    let invite = match net.invite_to_publish() {
                                        Ok(invite) => invite,
                                        Err(e) => {
                                            net.error = Some(e);
                                            net.revision += 1;
                                            continue;
                                        }
                                    };
                                    (invite.clone(), service::Command::PublishInvite(invite))
                                }
                                (Some(old), "regenerate invite") => {
                                    let mut invite = old.clone();
                                    invite.regenerate_code();
                                    let code = invite.code;
                                    (invite, service::Command::Regenerate(code))
                                }
                                _ => continue,
                            };
                            let result = net
                                .service
                                .as_ref()
                                .ok_or_else(|| "Network worker unavailable".to_string())
                                .and_then(|service| service.send(command));
                            if let Err(error) = result {
                                net.error = Some(error);
                            } else {
                                net.publication = Some(Publication::Publishing(invite.code));
                                net.save_invite(invite.clone());
                                net.invite = Some(invite);
                                net.copied_invite = false;
                            }
                        }
                        "Help button" => net.help = true,
                        "copy invite" => {
                            if let Some(invite) = &net.invite {
                                match clipboard.set_text(invite.share_text()) {
                                    Ok(()) => net.copied_invite = true,
                                    Err(e) => {
                                        net.error = Some(format!("Could not copy invite: {e}"))
                                    }
                                }
                            }
                        }
                        "Refresh button" | "LAN radio but" if net.screen == Screen::Browse => {
                            net.refresh_servers(time.elapsed());
                        }
                        "Create Game button" => {
                            net.open_settings();
                            net.host = true;
                            net.invite = None;
                            net.publication = None;
                            net.copied_invite = false;
                        }
                        "IP connect button" => {
                            net.join_iroh = false;
                            net.ip_dialog = true;
                            state.focused = "IP address".into();
                        }
                        "gametype button" => net.tab = 0,
                        "arena button" => net.tab = 1,
                        "mp settings button" => net.tab = 2,
                        "hazard checkbox" => net.settings.hazards = !net.settings.hazards,
                        "all classes cb" => net.settings.weight = None,
                        "lightweight cb" => net.settings.weight = Some(0),
                        "mediumweight cb" => net.settings.weight = Some(1),
                        "heavyweight cb" => net.settings.weight = Some(2),
                        "start game button" => {
                            let result = net.start_host(&battle, &catalog);
                            show_error(&mut net, result);
                        }
                        "cancel game button" => {
                            net.screen = Screen::Browse;
                            net.invite = None;
                            net.copied_invite = false;
                        }
                        "disconnect button" => {
                            net.disconnect();
                            battle.network = false;
                        }
                        "spectate button" => net.send(Request::Sit(None)),
                        "begin match button" => net.send(Request::Start),
                        "accept button" => {
                            let settings = net.settings.clone();
                            net.pending_ready = None;
                            net.send(Request::Settings(settings));
                            net.accept_password();
                            net.screen = Screen::Lobby;
                        }
                        "cancel button" => net.screen = Screen::Lobby,
                        "settings button" if net.host => net.open_settings(),
                        "MainMenu button" | "main menu button" | "Quit Session button" => {
                            nav.page = Page::Main
                        }
                        "Options button" | "options button" => {
                            nav.back = nav.page;
                            nav.page = Page::Settings;
                            draft.0 = settings.clone();
                        }
                        _ => {
                            let key = if name.starts_with('p') { &name } else { &owner };
                            let slot = key.get(1..2).and_then(|n| n.parse::<usize>().ok());
                            if key.ends_with("eject button") {
                                if let Some(slot) = slot
                                    && net.host
                                    && !net.is_local(slot)
                                    && net.screen == Screen::Lobby
                                {
                                    if net.computer_slot(slot) {
                                        net.send(Request::Eject(slot as u8));
                                    } else {
                                        net.ejecting = Some(slot as u8);
                                    }
                                }
                            } else if let Some(slot) = slot
                                && (net.is_local(slot)
                                    || (net.spectating() && name.ends_with("human player button"))
                                    || (net.host
                                        && (net.computer_slot(slot)
                                            || !net
                                                .players
                                                .iter()
                                                .any(|p| p.slot as usize == slot))))
                            {
                                if key.ends_with("human player button") {
                                    if net.spectating() {
                                        net.send(Request::Sit(Some(slot as u8)));
                                    }
                                } else if key.ends_with("bot name") || key.ends_with("bot img") {
                                    let player =
                                        net.players.iter().find(|p| p.slot as usize == slot);
                                    let index = player.and_then(|p| {
                                        battle.library.iter().position(|e| {
                                            e.robot.name == p.bot_name && e.team == p.team
                                        })
                                    });
                                    if let Some(index) = index {
                                        let entry = &battle.library[index];
                                        match crate::editor::controls::load(
                                            &mut editor,
                                            &entry.path,
                                        ) {
                                            Ok(()) => {
                                                editor.team_slot = None;
                                                editor.team_root = None;
                                                editor.return_page = Page::Multiplayer;
                                                editor.mode = crate::editor::Mode::Overview;
                                                editor.dialog = None;
                                                net.editing = Some((slot, index));
                                                net.send(Request::Ready(false));
                                                nav.back = Page::Multiplayer;
                                                nav.page = Page::Workshop;
                                            }
                                            Err(error) => net.error = Some(error),
                                        }
                                    }
                                } else if key.ends_with("computer player button") && net.host {
                                    net.picker_slot = Some(slot);
                                    net.picker = true;
                                    net.picker_bot = battle.library.iter().position(|e| {
                                        net.settings
                                            .weight
                                            .is_none_or(|w| e.robot.weight_class == w as u32)
                                    });
                                    net.picker_team = net
                                        .picker_bot
                                        .and_then(|i| battle.library.get(i))
                                        .map_or_else(String::new, |e| e.team_key.clone());
                                } else if key.ends_with("ready checkbox") {
                                    net.toggle_ready();
                                } else if key.ends_with("change robot button")
                                    || key.ends_with("team name")
                                {
                                    net.picker = true;
                                    net.picker_slot = (!net.is_local(slot)).then_some(slot);
                                    net.picker_bot = net
                                        .players
                                        .iter()
                                        .find(|p| p.slot as usize == slot)
                                        .and_then(|p| {
                                            battle.library.iter().position(|e| {
                                                e.robot.name == p.bot_name && e.team == p.team
                                            })
                                        })
                                        .or(net.selected);
                                    net.picker_team = net
                                        .picker_bot
                                        .and_then(|i| battle.library.get(i))
                                        .map_or_else(String::new, |e| e.team_key.clone());
                                }
                            }
                        }
                    }
                }
                net.revision += 1;
            }
            UiEvent::Value { name, value: v } => {
                value(&mut net, &battle, &mut state, &name, &v);
                net.revision += 1;
            }
            UiEvent::Wheel { name, delta } => {
                let scroll = state.scroll.entry(name).or_default();
                *scroll = (*scroll as i32 - delta.signum() as i32).max(0) as usize;
                net.revision += 1;
            }
            _ => {}
        }
    }
}
/// Name of the text field in password.gib.
const PASSWORD_FIELD: &str = "password field";
fn password(typed: &str) -> String {
    typed.chars().take(MAX_PASSWORD_CHARS).collect()
}
fn value(n: &mut Multiplayer, b: &battle::Session, state: &mut State, key: &str, v: &str) {
    match key {
        "IP address" if n.join_iroh => n.join_input = v.chars().take(128).collect(),
        "IP address" => n.ip = v.chars().take(128).collect(),
        "screen name" => {
            n.name = v[..v.floor_char_boundary(64.min(v.len()))].into();
            if n.screen == Screen::Lobby && !n.name.trim().is_empty() {
                n.send(Request::Alias(n.name.trim().into()));
            }
        }
        PASSWORD_FIELD => {
            if let Some(prompt) = &mut n.password_prompt {
                prompt.text = password(v);
            }
        }
        "password textbox" => n.password_draft = password(v),
        "chat textbox" => n.chat.draft = v[..v.floor_char_boundary(256.min(v.len()))].into(),
        "team dropdown" => {
            if let Some((team, _)) = crate::content::robots::teams(&b.library)
                .into_iter()
                .find(|(_, label)| label == v)
            {
                n.picker_team = team.team_key.clone();
                n.picker_bot = b.library.iter().position(|e| {
                    e.team_key == n.picker_team
                        && n.settings
                            .weight
                            .is_none_or(|w| e.robot.weight_class == w as u32)
                });
                state.scroll.remove("robots grid");
            }
        }
        "time dropdown" => {
            if let Some(m) = v
                .split_whitespace()
                .next()
                .and_then(|v| v.parse::<u16>().ok())
                && (1..=20).contains(&m)
            {
                n.settings.minutes = m;
            }
        }
        _ => {}
    }
}
#[allow(clippy::too_many_arguments)]
pub(super) fn bind(
    net: Res<Multiplayer>,
    battle: Res<battle::Session>,
    nav: Res<Navigation>,
    assets: Res<LegacyAssets>,
    mut state: ResMut<State>,
    time: Res<Time<Real>>,
    mut last: Local<Option<(u64, usize)>>,
) {
    if nav.page != Page::Multiplayer
        && !(nav.page == Page::Settings && nav.back == Page::Multiplayer)
    {
        *last = None;
        return;
    }
    let dots = if net.screen == Screen::Browse {
        net.search.dots(time.elapsed())
    } else {
        0
    };
    let version = (net.revision, dots);
    if *last == Some(version) {
        return;
    }
    *last = Some(version);
    state.rebuild();
    match net.screen {
        Screen::Browse => {
            if let Err(error) = super::browser::build(&net, &assets, &mut state, dots) {
                warn!("Multiplayer browser: {error}");
            }
        }
        Screen::Create => {
            let layout = if net.seats.is_empty() {
                "multiplayer/mp_create.gib"
            } else {
                "multiplayer/changeoptions.gib"
            };
            if let Some(mut root) = widget(&assets, layout) {
                if !net.players.is_empty()
                    && let Some(tabs) = find_mut(&mut root, "mp create optiongroup")
                {
                    // Only the window for a new game has this tab in the original.
                    match settings_tab(&assets) {
                        Ok(tab) => tabs.children.push(tab),
                        Err(e) => warn!("Multiplayer settings: {e}"),
                    }
                }
                patch(
                    &mut root,
                    "mp create optiongroup",
                    "Selection",
                    "gametype button",
                );
                state.root = Some(Arc::new(root));
            }
            let file = [
                "exhibition/gametype.gib",
                "exhibition/arena.gib",
                "multiplayer/mpc_settings.gib",
            ][net.tab];
            if let Some(mut panel) = widget(&assets, file) {
                if net.tab == 1
                    && let Some(a) = battle.arenas.iter().find(|a| a.key == net.settings.arena)
                {
                    image(&mut panel, "arena preview img", &a.preview);
                    state.values.insert(
                        "description".into(),
                        format!("<text font fg_mcn14>{}</text>", a.description),
                    );
                }
                if net.tab == 2 {
                    // Invitations replaced GameSpy, and nobody chooses a modem speed.
                    for name in [
                        "LAN internet optgrp",
                        "connection speed label",
                        "connection dropdown",
                    ] {
                        remove(&mut panel, name);
                    }
                    patch(&mut panel, "password label", "Position", "50 0 90 0");
                    patch(&mut panel, "password textbox", "Position", "140 0 73 0");
                    let name = Settings::lobby_name(&net.name);
                    state.values.insert("server name textbox".into(), name);
                    state.read_only.insert("server name textbox".into());
                    state
                        .values
                        .insert("password textbox".into(), net.password_draft.clone());
                }
                state.slots.insert("content group".into(), Arc::new(panel));
            }
            for (i, (key, _)) in MODES.iter().enumerate() {
                state
                    .checked
                    .insert((*key).into(), net.settings.mode == i as u8);
            }
            for (key, w) in [
                ("all classes cb", None),
                ("lightweight cb", Some(0)),
                ("mediumweight cb", Some(1)),
                ("heavyweight cb", Some(2)),
            ] {
                state.checked.insert(key.into(), net.settings.weight == w);
            }
            for (i, key) in ["gametype button", "arena button", "mp settings button"]
                .iter()
                .enumerate()
            {
                state.checked.insert((*key).into(), i == net.tab);
            }
            state
                .checked
                .insert("hazard checkbox".into(), net.settings.hazards);
            state.values.insert(
                "time dropdown".into(),
                format!("{} minutes", net.settings.minutes),
            );
            state.choices.insert(
                "time dropdown".into(),
                [1, 2, 3, 4, 5, 10, 15, 20]
                    .iter()
                    .map(|m| format!("{m} minutes"))
                    .collect(),
            );
            state.cells.insert(
                "arena listbox".into(),
                battle
                    .arenas
                    .iter()
                    .enumerate()
                    .filter(|(_, a)| a.modes.contains(&mode(net.settings.mode)))
                    .map(|(i, a)| Cell {
                        key: format!("arena:{i}"),
                        label: a.name.clone(),
                        selected: net.settings.arena == a.key,
                        ..default()
                    })
                    .collect(),
            );
        }
        Screen::Lobby | Screen::Loading | Screen::Playing => {
            if let Some(mut root) = widget(&assets, "multiplayer/prematch.gib") {
                if net.host {
                    // The host's sidebar holds the invitation as well: the chat below gives up
                    // the empty space under its text field.
                    patch(&mut root, "lower group", "Position", "8 0 310 0");
                    patch(&mut root, "lower group", "Size", "0.9 1 204 0");
                }
                if let Some(sidebar) = find_parent_of(&mut root, "spectators label") {
                    if net.host {
                        let locked = !net.room_password.trim().is_empty();
                        let list = if locked { "0.95 1 74 0" } else { "0.95 1 90 0" };
                        shrink_list(sidebar, "spectator list", list);
                        if locked {
                            let line = invite_text("Password required", 5, 120, "fg_mcn14");
                            sidebar.children.push(line);
                        }
                        invite_controls(sidebar, &assets, &net, 5, 140);
                        set(sidebar, "Size", "0.9 1 220 0");
                    }
                    if net.slot().is_some()
                        && net.screen == Screen::Lobby
                        && let Ok(dialog) = assets.widget("multiplayer/ip_connect.gib")
                        && let Some(button) = action_button(
                            &dialog,
                            "connect button",
                            "spectate button",
                            "Spectate",
                            84,
                            4,
                            72,
                        )
                    {
                        sidebar.children.push(button);
                    }
                    if net.seats.is_empty() {
                        sidebar.children.clear();
                        let lines = if net.join_iroh
                            && net
                                .join_input
                                .parse::<arena_net_io::native::RoomCode>()
                                .is_ok()
                        {
                            vec!["Finding lobby...", net.join_input.as_str()]
                        } else {
                            vec!["Connecting to host..."]
                        };
                        for (i, line) in lines.into_iter().enumerate() {
                            sidebar.children.push(invite_text(
                                line,
                                4,
                                18 + i as u16 * 20,
                                "fg_mcn14",
                            ));
                        }
                    }
                }
                state.root = Some(Arc::new(root));
            }
            state.cells.insert(
                "spectator list".into(),
                net.spectators()
                    .map(|(_, alias)| Cell {
                        label: alias.into(),
                        ..default()
                    })
                    .collect(),
            );
            state.values.insert("screen name".into(), net.name.clone());
            state.values.insert(
                "arena name".into(),
                battle
                    .arenas
                    .iter()
                    .find(|a| a.key == net.settings.arena)
                    .map_or_else(|| net.settings.arena.clone(), |a| a.name.clone()),
            );
            state
                .values
                .insert("game type".into(), mode(net.settings.mode).tag().into());
            state.values.insert(
                "chat messages".into(),
                assets.font("fg_mcn14").map_or_else(String::new, |font| {
                    // The inside of "chat messages": relative to the sidebar, so not in the file.
                    let size = Vec2::new(152., 133.);
                    super::chat::display(font, size, net.chat.log.all().map(|text| (text, 1.)))
                }),
            );
            state
                .values
                .insert("chat textbox".into(), net.chat.draft.clone());
            for slot in net.settings.capacity()..arena_net::MAX_PLAYERS {
                if let Some(mut card) = widget(&assets, "multiplayer/closedplayer.gib") {
                    rename(&mut card, &format!("p{slot}/"));
                    state
                        .slots
                        .insert(format!("player{} group", slot + 1), Arc::new(card));
                }
            }
            for slot in 0..net.settings.capacity() {
                let p = net.players.iter().find(|p| p.slot as usize == slot);
                if let Some(mut card) = widget(
                    &assets,
                    if p.is_some() {
                        "multiplayer/activeplayer.gib"
                    } else {
                        "multiplayer/noplayer.gib"
                    },
                ) {
                    if let Some(p) = p {
                        // Both text rows sit inside the two-pixel frame in activeplayer.gib.
                        patch(&mut card, "team name", "Position", "2 0 2 0");
                        patch(&mut card, "team name", "Size", "146 0 14 0");
                        patch(&mut card, "bot name", "Position", "2 0 16 0");
                        patch(&mut card, "bot name", "Size", "146 0 16 0");
                        text(&mut card, "team name", &p.team);
                        text(&mut card, "bot name", &p.bot_name);
                        visible(&mut card, "spectator [TextBox]", false);
                        visible(
                            &mut card,
                            "eject button",
                            net.host && !net.is_local(slot) && net.screen == Screen::Lobby,
                        );
                        visible(
                            &mut card,
                            "change robot button",
                            net.is_local(slot) || (net.host && p.computer),
                        );
                        image(
                            &mut card,
                            "player icon img",
                            if p.computer {
                                "multiplayer/computer_player_icon.bmp"
                            } else if net.is_local(slot) {
                                "multiplayer/local_player_icon.bmp"
                            } else {
                                "multiplayer/remote_player_icon.bmp"
                            },
                        );
                        if let Some(bot) = net.bots.get(&p.digest)
                            && let Some(bytes) = &bot.snapshot
                        {
                            let key = thumbnail(p);
                            image(&mut card, "bot img", &key);
                            let _ = bytes;
                        }
                    }
                    if p.is_none() && !net.spectating() {
                        state
                            .disabled
                            .insert(format!("p{slot}/human player button"));
                    }
                    if net.is_local(slot) || (net.host && p.is_some_and(|p| p.computer)) {
                        state.lines.push(legacy_ui::Lines {
                            region: format!("p{slot}/name group"),
                            points: vec![Vec2::new(0.02, 0.46), Vec2::new(0.98, 0.46)],
                            color: [0.4, 0.6, 0.7, 0.6],
                            width: 1.,
                            dots: false,
                            dot_size: 0.,
                            dot_image: None,
                        });
                        for name in ["team name", "bot name", "bot img"] {
                            state.interactive.insert(format!("p{slot}/{name}"));
                        }
                    }
                    if let Some(player) = p {
                        connection_badge(&mut card, &mut state, &net, player);
                    }
                    rename(&mut card, &format!("p{slot}/"));
                    state
                        .slots
                        .insert(format!("player{} group", slot + 1), Arc::new(card));
                    state.checked.insert(
                        format!("p{slot}/ready checkbox"),
                        if net.is_local(slot) {
                            net.local_ready()
                        } else {
                            p.is_some_and(|p| p.ready)
                        },
                    );
                    if !net.is_local(slot) {
                        state.read_only.insert(format!("p{slot}/ready checkbox"));
                    } else if p.is_none_or(|p| {
                        net.bots.get(&p.digest).is_none_or(|b| {
                            net.settings
                                .weight
                                .is_some_and(|w| b.weight_class != w as u32)
                        })
                    }) {
                        state.disabled.insert(format!("p{slot}/ready checkbox"));
                    }
                }
            }
            if !net.host
                || !net.start_available
                || net.pending_ready.is_some()
                || net.screen != Screen::Lobby
            {
                state.disabled.insert("begin match button".into());
            }
            if !net.host {
                state.disabled.insert("settings button".into());
            }
        }
    }
    if net.ip_dialog
        && let Some(mut dialog) = widget(&assets, "multiplayer/ip_connect.gib")
    {
        if net.join_iroh {
            text(&mut dialog, "caption bar", "Join by Room Code");
            state.input_filters.insert(
                "IP address".into(),
                crate::legacy_ui::input_filter::GroupedCode {
                    digits: 8,
                    group: 4,
                    hex_paste: 64,
                },
            );
            if net.join_input.parse::<JoinTarget>().is_err() {
                state.disabled.insert("connect button".into());
            }
            relabel(
                &mut dialog,
                "Enter the server IP",
                "Enter the room code or paste your invitation.",
            );
            relabel(&mut dialog, "example:", "Example: 0427-9136");
            patch(&mut dialog, "IP address", "Position", "28 0 97 0");
            patch(&mut dialog, "IP address", "Size", "284 0 25 0");
        }
        state.values.insert(
            "IP address".into(),
            if net.join_iroh {
                net.join_input.clone()
            } else {
                net.ip.clone()
            },
        );
        state.dialogs.push(Arc::new(dialog));
    }
    if let Some(player) = net
        .ejecting
        .and_then(|slot| net.players.iter().find(|p| p.slot == slot))
        && let Some(mut dialog) = widget(&assets, "common/messagebox.gib")
    {
        text(&mut dialog, "caption bar", "Eject Player");
        state.values.insert(
            "text box".into(),
            format!(
                "Remove {} ({}) from the lobby?",
                player.alias, player.bot_name
            ),
        );
        for (key, shown) in [
            ("yes button", true),
            ("no button", true),
            ("ok button", false),
            ("cancel button", false),
        ] {
            visible(&mut dialog, key, shown);
        }
        state.dialogs.push(Arc::new(dialog));
    }
    if let Some(prompt) = &net.password_prompt
        && let Some(mut dialog) = widget(&assets, "multiplayer/password.gib")
    {
        if prompt.refused {
            text(&mut dialog, "caption bar", "Wrong Password");
            relabel(
                &mut dialog,
                "The host has required",
                "The host did not accept that password. Try again.",
            );
        }
        let limit = MAX_PASSWORD_CHARS.to_string();
        patch(&mut dialog, PASSWORD_FIELD, "MaxCharacters", &limit);
        state
            .values
            .insert(PASSWORD_FIELD.into(), prompt.text.clone());
        if prompt.text.trim().is_empty() {
            state.disabled.insert("ok button".into());
        }
        state.focused = PASSWORD_FIELD.into();
        state.dialogs.push(Arc::new(dialog));
    }
    if net.picker {
        use crate::legacy_ui::robot_picker::{Picker, Robot, Team};
        let teams = crate::content::robots::teams(&battle.library);
        let teams: Vec<_> = teams
            .iter()
            .map(|(entry, label)| Team {
                key: &entry.team_key,
                label,
                motto: &entry.motto,
                logo: &entry.logo,
            })
            .collect();
        let robots = battle
            .library
            .iter()
            .enumerate()
            .map(|(index, entry)| Robot {
                index,
                team: &entry.team_key,
                name: &entry.robot.name,
                weight: entry.robot.weight_class,
            });
        let picker = Picker {
            computer: net.picker_slot.is_some_and(|slot| net.computer_slot(slot)),
            team: &net.picker_team,
            selected: net.picker_bot,
            weight: net.settings.weight.map(u32::from),
        };
        match picker.bind(&assets, &mut state, &teams, robots) {
            Ok(dialog) => state.dialogs.push(Arc::new(dialog)),
            Err(error) => warn!("Robot picker: {error}"),
        }
    }
    if net.help {
        let instructions = match net.screen {
            Screen::Browse => {
                "Click a lobby to join. Refresh finds nearby games and hosts you have joined before. Use Join by Code for a new invitation."
            }
            Screen::Create => {
                "Choose your arena and rules, then open your lobby. Friends on your network can join immediately. Use Generate Invite in the lobby to invite others."
            }
            _ => {
                "Choose your robot and click Ready. When all players are ready, the host can begin the match. Click Spectate to give up your robot slot and watch, or the player button of an open slot to compete. In the match, press \\ to chat. Spectators change robots with the left and right arrow keys."
            }
        };
        help(
            &mut state,
            &assets,
            "Multiplayer Help",
            "help/help_blank.gib",
        );
        state.values.insert("help text".into(), instructions.into());
    }
    if let Some(error) = &net.error
        && let Some(mut dialog) = widget(&assets, "common/messagebox.gib")
    {
        text(&mut dialog, "caption bar", "Multiplayer");
        state.values.insert("text box".into(), error.clone());
        for key in ["yes button", "no button", "cancel button"] {
            visible(&mut dialog, key, false);
        }
        visible(&mut dialog, "ok button", true);
        state.dialogs.push(Arc::new(dialog));
    }
}

fn find_mut<'a>(w: &'a mut Widget, name: &str) -> Option<&'a mut Widget> {
    if w.name() == name {
        return Some(w);
    }
    w.wrapped
        .iter_mut()
        .map(|inner| &mut **inner)
        .chain(&mut w.children)
        .find_map(|child| find_mut(child, name))
}
/// Replaces the unnamed text that starts with `original`.
fn relabel(w: &mut Widget, original: &str, replacement: &str) {
    if w.kind == "Text" && w.value("_Text").trim().starts_with(original) {
        w.fields
            .insert("_Text".into(), vec![replacement.to_string()]);
    }
    if let Some(inner) = w.wrapped.as_deref_mut() {
        relabel(inner, original, replacement);
    }
    for child in &mut w.children {
        relabel(child, original, replacement);
    }
}
fn settings_tab(assets: &LegacyAssets) -> Result<Widget, String> {
    let mut tab = crate::legacy_ui::controls::Controls(assets).prototype(
        "multiplayer/changeoptions.gib",
        "arena button",
        "mp settings button",
        [26., 85., 108., 24.],
    )?;
    fn caption(w: &mut Widget) {
        if w.kind == "Text" {
            w.fields.insert("_Text".into(), vec!["MP Settings".into()]);
            w.fields.insert("Position".into(), vec!["18 0 15 0".into()]);
        }
        if let Some(inner) = w.wrapped.as_deref_mut() {
            caption(inner);
        }
        w.children.iter_mut().for_each(caption);
    }
    caption(&mut tab);
    Ok(tab)
}
fn find_parent_of<'a>(w: &'a mut Widget, name: &str) -> Option<&'a mut Widget> {
    if w.children.iter().any(|child| child.name() == name) {
        return Some(w);
    }
    w.wrapped
        .as_deref_mut()
        .and_then(|inner| find_parent_of(inner, name))
        .or_else(|| {
            w.children
                .iter_mut()
                .find_map(|child| find_parent_of(child, name))
        })
}

/// A scrolling list and the scroller around it each have their own size.
fn shrink_list(parent: &mut Widget, name: &str, size: &str) {
    for child in &mut parent.children {
        if child.find(name).is_none() {
            continue;
        }
        let mut layer = Some(child);
        while let Some(w) = layer {
            set(w, "Size", size);
            layer = w.wrapped.as_deref_mut();
        }
    }
}

fn action_button(
    root: &Widget,
    original: &str,
    name: &str,
    caption: &str,
    x: u16,
    y: u16,
    width: u16,
) -> Option<Widget> {
    fn template<'a>(w: &'a Widget, name: &str) -> Option<&'a Widget> {
        if w.kind == "Border"
            && w.wrapped
                .as_deref()
                .is_some_and(|caption| caption.kind == "Caption" && caption.find(name).is_some())
        {
            return Some(w);
        }
        w.wrapped
            .as_deref()
            .and_then(|inner| template(inner, name))
            .or_else(|| w.children.iter().find_map(|child| template(child, name)))
    }
    let mut button = template(root, original)?.clone();
    let wrapper = button.wrapped.as_mut()?;
    let control = wrapper.wrapped.as_mut()?;
    control.fields.insert("Name".into(), vec![name.into()]);
    control
        .fields
        .insert("Position".into(), vec![format!("{x} 0 {y} 0")]);
    control
        .fields
        .insert("Size".into(), vec![format!("{width} 0 22 0")]);
    let label = wrapper.children.iter_mut().find(|w| w.kind == "Text")?;
    label.fields.insert("_Text".into(), vec![caption.into()]);
    label
        .fields
        .insert("Position".into(), vec!["6 0 14 0".into()]);
    Some(button)
}

fn link_quality(rtt: Option<u64>, stale: bool) -> (usize, [f32; 4]) {
    if stale {
        return (0, [1., 0.35, 0.25, 1.]);
    }
    match rtt {
        Some(0..=100_000) => (3, [0.3, 0.9, 0.5, 1.]),
        Some(100_001..=200_000) => (2, [1., 0.78, 0.25, 1.]),
        Some(_) => (1, [1., 0.4, 0.25, 1.]),
        None => (0, [0.65, 0.7, 0.73, 1.]),
    }
}
fn connection_badge(card: &mut Widget, state: &mut State, net: &Multiplayer, player: &Player) {
    let seat = Seat::Robot(player.slot);
    let peer = net
        .seats
        .iter()
        .find(|(_, other)| **other == seat)
        .and_then(|(peer, _)| net.peers.get(&(peer.0 as u8)))
        .copied()
        .unwrap_or_default();
    let local = net.is_local(player.slot as usize);
    let (bars, color) = link_quality(peer.rtt, peer.stale);
    let (caption, color) = if player.computer {
        ("CPU".into(), [0.6, 0.72, 0.8, 1.])
    } else if local {
        ("LOCAL".into(), [0.6, 0.72, 0.8, 1.])
    } else {
        (peer.ping(), color)
    };
    let path = peer.path_label().filter(|_| !local && !player.computer);
    let height = if path.is_some() { 25 } else { 13 };
    card.children.push(Widget {
        kind: "Rectangle".into(),
        wrapped: None,
        children: vec![],
        fields: [
            ("Position".into(), vec!["4 0 22 0".into()]),
            ("Size".into(), vec![format!("47 0 {height} 0")]),
            ("Filled".into(), vec!["true".into()]),
            ("FillColor".into(), vec!["0.03 0.06 0.08 0.86".into()]),
            ("ChildOrder".into(), vec!["99".into()]),
            ("Visible".into(), vec!["true".into()]),
        ]
        .into(),
    });
    let mut label = invite_text(&caption, 7, 33, "fg_mcn14");
    label
        .fields
        .insert("Name".into(), vec!["connection ping".into()]);
    label.fields.insert(
        "_ForeColor".into(),
        vec![format!(
            "{} {} {} {}",
            color[0], color[1], color[2], color[3]
        )],
    );
    label.fields.insert("ChildOrder".into(), vec!["100".into()]);
    card.children.push(label);
    if let Some(path) = path {
        let mut line = invite_text(path, 7, 45, "fg_mcn14");
        line.fields
            .insert("_ForeColor".into(), vec!["0.85 0.9 0.92 1".into()]);
        line.fields.insert("ChildOrder".into(), vec!["100".into()]);
        card.children.push(line);
    }
    if local || player.computer {
        return;
    }
    for i in 0..3 {
        state.lines.push(legacy_ui::Lines {
            region: format!("p{}/player icon img", player.slot),
            points: vec![
                Vec2::new(0.65 + i as f32 * 0.13, 0.92),
                Vec2::new(0.65 + i as f32 * 0.13, 0.76 - i as f32 * 0.16),
            ],
            color: if i < bars {
                color
            } else {
                [0.25, 0.3, 0.33, 1.]
            },
            width: 2.,
            dots: false,
            dot_size: 0.,
            dot_image: None,
        });
    }
}
fn invite_text(value: &str, x: u16, baseline: u16, font: &str) -> Widget {
    Widget {
        kind: "Text".into(),
        wrapped: None,
        children: vec![],
        fields: [
            ("_Font".to_string(), vec![font.into()]),
            ("_Text".into(), vec![value.into()]),
            ("Position".into(), vec![format!("{x} 0 {baseline} 0")]),
            ("Visible".into(), vec!["true".into()]),
        ]
        .into(),
    }
}

fn invite_controls(panel: &mut Widget, assets: &LegacyAssets, net: &Multiplayer, x: u16, y: u16) {
    let Some(invite) = &net.invite else {
        panel
            .children
            .push(invite_text("Local network game", x, y, "fg_mcn14"));
        if let Ok(dialog) = assets.widget("multiplayer/ip_connect.gib")
            && let Some(button) = action_button(
                &dialog,
                "connect button",
                "generate invite",
                "Generate invite",
                x,
                y + 6,
                124,
            )
        {
            panel.children.push(button);
        }
        return;
    };
    panel
        .children
        .push(invite_text("Room code", x, y, "fg_mcn14"));
    let code = invite.code.to_string();
    panel.children.push(invite_text(&code, x, y + 22, "fg_d18"));
    if net.host && matches!(net.screen, Screen::Create | Screen::Lobby) {
        let width = assets.font("fg_d18").map_or(92., |f| f.measure(&code));
        panel
            .children
            .push(refresh_button(x + width.ceil() as u16 + 2, y + 4));
    }
    let caption = if net.copied_invite {
        "Copied!"
    } else {
        "Copy invite"
    };
    if let Ok(dialog) = assets.widget("multiplayer/ip_connect.gib")
        && let Some(button) = action_button(
            &dialog,
            "connect button",
            "copy invite",
            caption,
            x,
            y + 29,
            80,
        )
    {
        panel.children.push(button);
    }
    let status = match net.publication {
        None => "Preparing invite...",
        Some(Publication::Publishing(_)) => "Publishing code...",
        Some(Publication::Ready(_)) => "Code ready",
        Some(Publication::Retrying(_)) => "Use Copy invite to share.",
    };
    panel
        .children
        .push(invite_text(status, x, y + 69, "fg_mcn14"));
}
fn refresh_button(x: u16, y: u16) -> Widget {
    let children = ["0.85 0.88 0.89 0.95", "1 1 1 1", "1 0.77 0.40 1"]
        .into_iter()
        .map(|tint| Widget {
            kind: "Image".into(),
            wrapped: None,
            children: vec![],
            fields: [
                ("_Filename".into(), vec!["multiplayer/refresh.png".into()]),
                ("_Alpha".into(), vec!["true".into()]),
                ("_ForeColor".into(), vec![tint.into()]),
                ("Position".into(), vec!["4 0 3 0".into()]),
                ("Size".into(), vec!["16 0 16 0".into()]),
            ]
            .into(),
        })
        .collect();
    Widget {
        kind: "Button".into(),
        wrapped: None,
        children,
        fields: [
            ("Name".into(), vec!["regenerate invite".into()]),
            ("Position".into(), vec![format!("{x} 0 {y} 0")]),
            ("Size".into(), vec!["24 0 22 0".into()]),
            (
                "StateImage".into(),
                vec!["0 true 0".into(), "1 true 1".into(), "2 true 2".into()],
            ),
        ]
        .into(),
    }
}
