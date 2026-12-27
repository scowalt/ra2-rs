use arena_net::{
    codec::{self, Message},
    session::*,
    *,
};
fn frame() -> Frame {
    Frame {
        input_generation: 0,
        epoch: 1,
        tick: 120,
        phase: 2,
        phase_time: 0.,
        paused: false,
        remaining: 300.,
        scores: [0.; 4],
        eliminated: [false; 4],
        immobility_countdown: [0; 4],
        counted_out: [false; 4],
        winners: [false; 4],
        bodies: vec![Pose {
            id: 65536,
            position: [0., 1., 0.],
            rotation: [0., 0., 0., 1.],
            linear: [0.; 3],
            angular: [0.; 3],
        }],
        robots: vec![],
        traps: vec![Trap {
            index: 0,
            clock: 1.,
            active: true,
            occupied: false,
            zapping: vec![1],
        }],
    }
}
#[test]
fn native_frames_allow_signed_chassis_hp_and_up_to_three_critical_hits() {
    let mut f = frame();
    f.robots.push(Robot {
        slot: 0,
        hp: vec![-655., 400.],
        critical_hits: 2,
        internal: vec![0.; 2],
        energy: 0.,
        air: 0.,
        motors: vec![],
        commands: vec![],
        detached: vec![],
        numbers: vec![],
        shell_revision: 0,
        controls: Default::default(),
        acknowledged: 0,
        edges: vec![],
    });
    let mut decoded: Frame = decode(&encode(&f).unwrap()).unwrap();
    decoded.validate().unwrap();
    assert_eq!(decoded.robots[0].hp, [-655., 400.]);
    assert_eq!(decoded.robots[0].critical_hits, 2);
    decoded.robots[0].critical_hits = 3;
    decoded.validate().unwrap();
    decoded.robots[0].critical_hits = 4;
    assert_eq!(decoded.validate(), Err(Error::Limit));
    for (part, hp) in [(0, f32::NAN), (0, f32::NEG_INFINITY), (1, -1.)] {
        let mut invalid = f.clone();
        invalid.robots[0].hp[part] = hp;
        assert_eq!(invalid.validate(), Err(Error::Limit));
    }
    f.robots[0].internal[0] = -1.;
    assert_eq!(f.validate(), Err(Error::Limit));
}

#[test]
fn native_state_codec_bounds_truncation_role_checks_and_non_finite_values() {
    let f = frame();
    f.validate().unwrap();
    let bytes = encode(&f).unwrap();
    let decoded: Frame = decode(&bytes).unwrap();
    assert_eq!(decoded.tick, 120);
    assert!(decoded.traps[0].active);
    for n in 0..bytes.len() {
        assert!(decode::<Frame>(&bytes[..n]).is_err());
    }
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert!(decode::<Frame>(&trailing).is_err());
    let mut invalid = f.clone();
    invalid.bodies[0].position[0] = f32::NAN;
    assert_eq!(invalid.validate(), Err(Error::Malformed));
    let mut invalid = f;
    invalid.bodies.push(invalid.bodies[0].clone());
    assert_eq!(invalid.validate(), Err(Error::Conflict));
    for m in [
        Message::Control(encode(&Control::Ready(true)).unwrap()),
        Message::GameState(bytes),
        Message::Wiring(
            encode(&Wiring {
                generation: 0,
                redundant: vec![],
                epoch: 1,
                sequence: 1,
                levels: vec![255],
                edges: vec![1],
            })
            .unwrap(),
        ),
    ] {
        assert_eq!(codec::decode(&codec::encode(&m).unwrap()).unwrap(), m);
    }
    assert_eq!(
        Message::GameState(vec![]).validate_direction(PeerId(1), HOST),
        Err(Error::Unauthorized)
    );
    assert_eq!(
        Message::Wiring(vec![]).validate_direction(HOST, PeerId(1)),
        Err(Error::Unauthorized)
    );
    assert!(
        Wiring {
            generation: 0,
            redundant: vec![],
            epoch: 1,
            sequence: 1,
            levels: vec![255; 129],
            edges: vec![1; 129]
        }
        .validate()
        .is_err()
    );
}
fn driver(slot: u8, computer: bool) -> Player {
    Player {
        slot,
        alias: format!("P{slot}"),
        computer,
        team: String::new(),
        bot_name: String::new(),
        digest: [0; 32],
        size: 0,
        ready: false,
    }
}
#[test]
fn roster_seats_match_the_robots_people_drive_and_survive_the_codec() {
    let watch = |alias: &str| Seat::Spectator {
        alias: alias.into(),
    };
    let roster = |seats: &[(u64, Seat)]| Control::Roster {
        settings: Settings {
            name: "Lobby".into(),
            arena: "box".into(),
            mode: 0,
            minutes: 5,
            hazards: false,
            weight: None,
        },
        rules: HostRules::default(),
        players: vec![driver(0, false), driver(1, true)],
        seats: seats.iter().cloned().map(|(p, s)| (PeerId(p), s)).collect(),
        epoch: 3,
    };
    // The host watches a guest drive slot 0 against a computer.
    let valid = roster(&[(0, watch("Хост")), (1, Seat::Robot(0)), (7, watch("Ann"))]);
    valid.validate().unwrap();
    let bytes = encode(&valid).unwrap();
    assert_eq!(decode::<Control>(&bytes).unwrap(), valid);
    for n in 0..bytes.len() {
        assert!(decode::<Control>(&bytes[..n]).is_err());
    }
    for (seats, error) in [
        // Nobody drives the human robot.
        (vec![(0, watch("A"))], Error::Conflict),
        // A computer, or an empty slot, has a driver.
        (
            vec![(0, Seat::Robot(0)), (1, Seat::Robot(1))],
            Error::Conflict,
        ),
        (
            vec![(0, Seat::Robot(0)), (1, Seat::Robot(3))],
            Error::Conflict,
        ),
        // Two people share one robot.
        (
            vec![(0, Seat::Robot(0)), (1, Seat::Robot(0))],
            Error::Conflict,
        ),
        (
            vec![(0, Seat::Robot(0)), (MAX_PEERS as u64, watch("A"))],
            Error::Limit,
        ),
        (
            vec![(0, Seat::Robot(0)), (1, watch(&"x".repeat(65)))],
            Error::Limit,
        ),
    ] {
        assert_eq!(roster(&seats).validate(), Err(error), "{seats:?}");
    }
}
#[test]
fn seat_requests_and_admission_are_bounded() {
    for (control, valid) in [
        (Control::Sit(None), true),
        (Control::Sit(Some(3)), true),
        (Control::Sit(Some(4)), false),
        (welcome(0), false),
        (welcome(1), true),
        (welcome(MAX_PEERS as u8 - 1), true),
        (welcome(MAX_PEERS as u8), false),
        (chat(256), true),
        (chat(257), false),
    ] {
        assert_eq!(control.validate().is_ok(), valid, "{control:?}");
        assert_eq!(
            decode::<Control>(&encode(&control).unwrap()).unwrap(),
            control
        );
    }
    fn welcome(peer: u8) -> Control {
        Control::Welcome {
            nonce: 1,
            peer,
            session: 2,
        }
    }
    fn chat(bytes: usize) -> Control {
        Control::Chat {
            alias: "A".into(),
            text: "x".repeat(bytes),
        }
    }
}
#[test]
fn native_commands_recover_redundant_steps_but_never_replay_a_consumed_edge() {
    use arena_net::native_input::CommandBuffer;
    let mut b = CommandBuffer::default();
    let packet = Wiring {
        epoch: 1,
        generation: 0,
        sequence: 3,
        levels: vec![0],
        edges: vec![1],
        redundant: vec![
            InputCommand {
                sequence: 1,
                levels: vec![255],
                edges: vec![1],
            },
            InputCommand {
                sequence: 2,
                levels: vec![0],
                edges: vec![1],
            },
        ],
    };
    b.receive(&packet).unwrap();
    assert_eq!(b.len(), 3);
    for sequence in 1..=3 {
        assert_eq!(b.advance(true).sequence, sequence);
    }
    b.receive(&packet).unwrap();
    assert!(b.is_empty());
    assert_eq!(b.advance(false).levels, vec![0]);
    assert_eq!(b.acknowledged, 4);
    let future = Wiring {
        sequence: 10000,
        ..packet
    };
    assert!(b.receive(&future).is_err());
    assert!(b.is_empty());
}

#[test]
fn native_command_runs_are_lossless_bounded_and_rejected_atomically() {
    use arena_net::native_input::CommandBuffer;
    let run = Wiring {
        epoch: 1,
        generation: 0,
        sequence: 33,
        levels: vec![0; 128],
        edges: vec![1; 128],
        redundant: vec![InputCommand {
            sequence: 1,
            levels: vec![255; 128],
            edges: vec![1; 128],
        }],
    };
    let commands = run.commands().unwrap();
    assert_eq!(commands.len(), 33);
    assert!(commands[..32].iter().all(|c| c.levels == vec![255; 128]));
    assert_eq!(commands[32].levels, vec![0; 128]);
    let mut b = CommandBuffer::default();
    b.receive(&run).unwrap();
    let mut conflict = run.clone();
    conflict.redundant[0].levels[0] = 0;
    assert_eq!(b.receive(&conflict), Err(Error::Conflict));
    assert_eq!(b.len(), 33);
    assert_eq!(b.advance(true).levels[0], 255);
    let mut too_long = run.clone();
    too_long.sequence = 34;
    assert!(too_long.validate().is_err());
    let mut unsorted = run.clone();
    unsorted.redundant.push(unsorted.redundant[0].clone());
    assert!(unsorted.validate().is_err());
    // Stale input releases continuous drive, retaining monotonic edge counters.
    let stale = b.advance(false);
    assert_eq!(stale.levels, vec![0; 128]);
    assert_eq!(stale.edges, vec![1; 128]);
    assert!(
        encode(&run).unwrap().len() < 1200,
        "held-input run no longer fits a single datagram payload"
    );
}

#[test]
fn native_history_gap_resync_skips_sequences_without_simulating_extra_steps() {
    use arena_net::native_input::CommandBuffer;
    let mut b = CommandBuffer::default();
    let mut w = Wiring {
        epoch: 1,
        generation: 0,
        sequence: 1,
        levels: vec![0],
        edges: vec![0],
        redundant: vec![],
    };
    b.receive(&w).unwrap();
    b.advance(true);
    w.sequence = 400;
    w.levels[0] = 255;
    w.edges[0] = 1;
    b.receive(&w).unwrap();
    assert_eq!(b.resyncs, 1);
    assert_eq!(b.acknowledged, 399);
    let c = b.advance(true);
    assert_eq!(c.sequence, 400);
    assert_eq!(c.edges, vec![1]);
    assert_eq!(b.advance(true).sequence, 401);
    assert!(b.len() <= HISTORY);
}

#[test]
fn departure_notices_name_a_guest_slot_and_survive_the_codec() {
    for how in [Departure::Left, Departure::Lost, Departure::Kicked] {
        for (slot, computer) in (0..=4).flat_map(|slot| [(slot, false), (slot, true)]) {
            let notice = Control::Departed {
                slot,
                how,
                computer,
            };
            // The host never departs this way: losing it ends the session.
            assert_eq!(notice.validate().is_ok(), slot < 4);
            let bytes = encode(&notice).unwrap();
            assert_eq!(decode::<Control>(&bytes).unwrap(), notice);
            for n in 0..bytes.len() {
                assert!(decode::<Control>(&bytes[..n]).is_err());
            }
        }
    }
}
