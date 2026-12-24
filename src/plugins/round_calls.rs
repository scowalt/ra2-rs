//! The announcer opens each round of an event: "We begin round one of the event. The winner of this
//! match will head to round two!" The recordings ship with the original, but nothing plays them.
use super::on;
use crate::{
    battle::{Announcer, Scene},
    frontend::{Navigation, Page},
    legacy_ui,
    team_hq::event::{self, Event, EventRun, Stage},
};
use bevy::prelude::*;

pub(super) const ID: &str = "round-calls";

pub(super) fn add(app: &mut App) {
    app.add_systems(
        Update,
        call.after(event::ui::input)
            .before(legacy_ui::Paint)
            .run_if(on(ID)),
    );
}

/// Once per round of a visit: a replayed draw or a look at Options adds no lines.
fn call(
    event: Res<Event>,
    nav: Res<Navigation>,
    mut announcer: ResMut<Announcer>,
    mut called: Local<Option<usize>>,
) {
    if nav.page == Page::TeamHQ {
        *called = None;
    }
    // A match that was left still has to be scored as a loss.
    let Some(run) = event
        .run
        .as_ref()
        .filter(|run| nav.page == Page::Event && !run.in_match)
    else {
        return;
    };
    if called.replace(run.rounds_won()) == Some(run.rounds_won()) {
        return;
    }
    for line in lines(run) {
        announcer.say(Scene::Bracket, format!("Sounds/announcers/{line}.wav"));
    }
}

/// The "head to" lines are about the match ahead.
fn lines(run: &EventRun) -> Vec<String> {
    let Stage::Round { round } = run.stage else {
        return vec![];
    };
    let number = round + 1;
    let mut lines = vec![format!("Event_Round{number}")];
    if number + 1 == run.total_rounds {
        lines.push("Event_HeadToFinal".into());
    } else if number < run.total_rounds {
        lines.push(format!("Event_HeadToRound{}", number + 1));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        plugins::tests::install,
        team_hq::event::flow_tests::{Sandbox, data, enter_event, enter_sized, play_round},
    };

    /// The recordings a bracket page queues, by name.
    fn bracket(enabled: bool) -> impl FnMut(Page, &Event) -> Vec<String> {
        let mut app = App::new();
        app.init_resource::<Event>()
            .init_resource::<Announcer>()
            .insert_resource(Navigation {
                page: Page::TeamHQ,
                back: Page::Main,
            });
        install(&mut app, ID, enabled);
        move |page, event| {
            let world = app.world_mut();
            world.resource_mut::<Navigation>().page = page;
            world.resource_mut::<Event>().run = event.run.clone();
            app.update();
            let said = std::mem::take(&mut *app.world_mut().resource_mut::<Announcer>());
            said.lines()
                .map(|line| line.replace("Sounds/announcers/", "").replace(".wav", ""))
                .collect()
        }
    }

    #[test]
    fn each_round_is_called_once_when_its_bracket_appears() {
        let sandbox = Sandbox::new("round-calls");
        let data = data(9);
        let mut hq = sandbox.hq(9);
        let mut event = enter_event(&mut hq, 0);
        let mut open = bracket(true);
        let mut silent = bracket(false);
        let rounds: [&[&str]; 4] = [
            &["Event_Round1", "Event_HeadToRound2"],
            &["Event_Round2", "Event_HeadToRound3"],
            &["Event_Round3", "Event_HeadToFinal"],
            &["Event_Round4"],
        ];
        for lines in rounds {
            assert_eq!(open(Page::Event, &event), lines);
            assert!(open(Page::Event, &event).is_empty());
            // A look at Options and a replayed draw come back to the same round.
            assert!(open(Page::Settings, &event).is_empty());
            assert!(open(Page::Match, &event).is_empty());
            assert!(open(Page::Event, &event).is_empty());
            // Coming back later does call it again.
            assert!(open(Page::TeamHQ, &event).is_empty());
            assert_eq!(open(Page::Event, &event), lines);
            assert!(silent(Page::Event, &event).is_empty());
            play_round(&mut hq, &data, &mut event).unwrap();
            assert!(open(Page::Match, &event).is_empty());
        }
        assert!(open(Page::Event, &event).is_empty(), "the event is won");
    }

    #[test]
    fn a_two_round_event_goes_straight_to_the_final() {
        let sandbox = Sandbox::new("round-calls-four");
        let mut hq = sandbox.hq(9);
        let mut event = enter_sized(&mut hq, 3, 4, 2);
        let mut open = bracket(true);
        assert_eq!(
            open(Page::Event, &event),
            ["Event_Round1", "Event_HeadToFinal"]
        );
        // The game was closed during the match, which is scored before anything is said.
        open(Page::TeamHQ, &event);
        event.run.as_mut().unwrap().in_match = true;
        assert!(open(Page::Event, &event).is_empty());
    }
}
