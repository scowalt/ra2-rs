//! The ringside announcer remarks on the battle. The original ships these recordings but plays
//! none of them there: its announcer is silent from "Begin" to "End".
//!
//! This file notices what happens in a battle, and `rules` decides what deserves a line. In a
//! multiplayer match the host's announcer speaks, and the lines reach the guests as sounds.
mod rules;

use super::while_on;
use crate::{
    battle::{self, Phase, Session, hazards::Kind},
    gameplay::{self, RobotBody, RobotOwner},
};
use arena_core::effects::HEAVY_HIT;
use bevy::prelude::*;
use rules::{Commentator, LOW_TIME, Moment, Posture};

pub(super) const ID: &str = "commentary";

pub(super) fn add(app: &mut App) {
    app.init_resource::<Commentary>().add_systems(
        FixedUpdate,
        while_on(
            ID,
            (
                before
                    .after(gameplay::damage::contacts)
                    .before(battle::step),
                after.after(battle::step),
            ),
        ),
    );
}

/// The announcer's view of the running match.
#[derive(Resource, Default)]
struct Commentary {
    commentator: Commentator,
    postures: [Posture; 4],
    parts_lost: [usize; 4],
    last: Option<Standing>,
}
/// What the next step of the match can change.
struct Standing {
    revision: u64,
    remaining: f32,
    eliminated: [bool; 4],
    countdown: [u8; 4],
}

/// The step hands the hits on to the score, so they are read before it.
fn before(mut commentary: ResMut<Commentary>, session: Res<Session>, owners: Query<&RobotOwner>) {
    if session.phase != Phase::Playing {
        *commentary = Commentary {
            commentator: Commentator::new(session.announcement),
            ..default()
        };
        return;
    }
    commentary.last = Some(Standing {
        revision: session.revision,
        remaining: session.remaining,
        eliminated: session.eliminated,
        countdown: session.immobility_countdown,
    });
    let heavy = session.robots.iter().any(|robot| {
        robot.damage.impacts.iter().any(|&(source, _, amount, _)| {
            amount >= HEAVY_HIT
                && owners
                    .get(source)
                    .is_ok_and(|owner| owner.0 != robot.id && owner.0 > 0)
        })
    });
    if heavy {
        commentary.commentator.notice(Moment::HeavyHit);
    }
}

fn after(
    mut commentary: ResMut<Commentary>,
    mut session: ResMut<Session>,
    poses: Query<&Transform, With<RobotBody>>,
) {
    let Commentary {
        commentator,
        postures,
        parts_lost,
        last,
    } = &mut *commentary;
    // Even without a time limit a step advances the match revision, unless paused.
    let Some(last) = last.take().filter(|last| session.revision != last.revision) else {
        return;
    };
    if last.remaining > LOW_TIME && session.remaining <= LOW_TIME {
        commentator.notice(Moment::LowTime);
    }
    for moment in session
        .trap_strikes
        .iter()
        .filter_map(|&trap| trapped(trap))
    {
        commentator.notice(moment);
    }
    for robot in &session.robots {
        let slot = robot.id as usize - 1;
        let out = session.eliminated[slot];
        let pose = robot.bodies.first().and_then(|e| poses.get(*e).ok());
        if out && !last.eliminated[slot] {
            if pose.is_none_or(|p| p.translation.y < session.arena_state.ringout_y) {
                commentator.notice(Moment::FellOut);
            } else if !session.counted_out[slot] {
                commentator.notice(Moment::KnockedOut);
            }
        }
        if session.immobility_countdown[slot] > 0 && last.countdown[slot] == 0 {
            commentator.notice(Moment::Immobilized);
        }
        if let Some(p) = pose
            && postures[slot].flipped(p.up().y, crate::STEP as f32)
            && !out
        {
            commentator.notice(Moment::Flipped);
        }
        let lost = robot.damage.detached_roots.len();
        if lost > parts_lost[slot] && !out {
            commentator.notice(Moment::PartLost);
        }
        parts_lost[slot] = lost;
    }
    let line = if session.phase == Phase::Playing {
        commentator.advance(crate::STEP as f32)
    } else {
        commentator.last_word()
    };
    if let Some(line) = line {
        session.say(line);
    }
}

fn trapped(trap: Kind) -> Option<Moment> {
    match trap {
        Kind::Flame => Some(Moment::Burned),
        Kind::Electricity => Some(Moment::Shocked),
        Kind::Hammer => Some(Moment::Hammered),
        Kind::Smasher => Some(Moment::Crushed),
        Kind::Rotator => Some(Moment::ClawRide),
        Kind::TrapDoor => Some(Moment::FallingBlocks),
        Kind::Spikes | Kind::Saw | Kind::HellRaiser | Kind::PitSlider => None,
    }
}

#[cfg(test)]
mod tests;
