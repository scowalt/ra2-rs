//! What the ringside announcer says about a battle, and when he keeps quiet.
//! The caller reports what happened; this decides which original line it deserves, if any.
//! The original ships these recordings but plays none of them in battle, so the rules are ours.
use std::collections::BTreeMap;

/// Applied HP of one hit from an opponent that earns the critical-hit sound and a remark.
pub const HEAVY_HIT: f32 = 35.;
/// Seconds left when the announcer first mentions the clock.
pub const LOW_TIME: f32 = 30.;
/// No `Misc_*` recording is longer, so lines this far apart cannot overlap.
pub const LONGEST_LINE: f32 = 6.;

/// "And we're off!" gets a moment to itself.
const OPENING: f32 = 6.;
const ORDINARY_GAP: f32 = 15.;
const TOPIC_GAP: f32 = 30.;
/// A recording is not repeated within this many lines while the topic has another one.
const MEMORY: usize = 6;

/// Something worth a remark, least to most newsworthy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Moment {
    HeavyHit,
    Burned,
    Shocked,
    Hammered,
    Crushed,
    ClawRide,
    FallingBlocks,
    Flipped,
    PartLost,
    LowTime,
    Immobilized,
    KnockedOut,
    FellOut,
}
impl Moment {
    pub const ALL: [Self; 13] = [
        Self::HeavyHit,
        Self::Burned,
        Self::Shocked,
        Self::Hammered,
        Self::Crushed,
        Self::ClawRide,
        Self::FallingBlocks,
        Self::Flipped,
        Self::PartLost,
        Self::LowTime,
        Self::Immobilized,
        Self::KnockedOut,
        Self::FellOut,
    ];
    /// Matched to what each recording says. `Shocked` is the set `Arenas/Hazards.py` lists.
    pub fn lines(self) -> &'static [&'static str] {
        match self {
            Self::HeavyHit => &[
                "Misc_BotIsTakingBeating",
                "Misc_RobotTakingAPounding",
                "Misc_GettingBeatUnrecognizable",
                "Misc_LookAtTheSparksFly",
            ],
            Self::Burned => &[
                "Misc_BotFlambaeuMyFavorite",
                "Misc_MarshmallowsForThisCookout",
                "Misc_CircuitboardCookin",
            ],
            Self::Shocked => &[
                "Misc_NowThatsAnEnergizer",
                "Misc_ShockingDisplayOfPower",
                "Misc_ThereGoesTheElectricBill",
                "Misc_UpTheVoltage",
                "Misc_JumpStart",
            ],
            Self::Hammered => &["Misc_BotsGettingHammered", "Misc_BotSmashedLikePumpkin"],
            Self::Crushed => &["Misc_ABitTooMuchLove", "Misc_CanYouSayBotSandwich"],
            Self::ClawRide => &["Misc_Clawtop_FreeRideOnClawExpress"],
            Self::FallingBlocks => &["Misc_TheSkyIsFalling", "Misc_BotWasChickenLittled"],
            Self::Flipped => &["Misc_BotPancakesAnyone", "Misc_SinisterLaugh2"],
            Self::PartLost => &["Misc_HopeBodyShopIsOpen", "Misc_EarlyForForthOfJuly"],
            Self::LowTime => &["Misc_CrowdOnEdge"],
            Self::Immobilized => &[
                "Misc_SinisterLaugh1",
                "Misc_SinisterLaugh5",
                "Misc_SinisterLaugh6",
            ],
            Self::KnockedOut => &[
                "Misc_BotSmashedLikePumpkin",
                "Misc_SinisterLaugh3",
                "Misc_SinisterLaugh4",
            ],
            Self::FellOut => &["Misc_DontLookDown"],
        }
    }
    /// Allowed as soon as the previous line has ended, not after the ordinary silence.
    fn urgent(self) -> bool {
        self >= Self::LowTime
    }
    fn topic_gap(self) -> f32 {
        if self.eliminates() { 0. } else { TOPIC_GAP }
    }
    /// How long the remark stays apt while another line is being spoken.
    fn patience(self) -> f32 {
        if self.urgent() { LONGEST_LINE } else { 0. }
    }
    fn eliminates(self) -> bool {
        matches!(self, Self::KnockedOut | Self::FellOut)
    }
}

/// One match's announcer.
pub struct Commentator {
    seed: u64,
    clock: f32,
    spoke: Option<f32>,
    noticed: Vec<(Moment, f32)>,
    topics: BTreeMap<Moment, f32>,
    history: Vec<&'static str>,
}
impl Default for Commentator {
    fn default() -> Self {
        Self::new(0)
    }
}
impl Commentator {
    pub fn new(seed: u64) -> Self {
        Self {
            seed,
            clock: 0.,
            spoke: None,
            noticed: vec![],
            topics: BTreeMap::new(),
            history: vec![],
        }
    }
    pub fn notice(&mut self, moment: Moment) {
        self.noticed.retain(|(m, _)| *m != moment);
        self.noticed.push((moment, self.clock));
    }
    /// Call once per step of play, after its moments. Returns the recording to start now.
    pub fn advance(&mut self, dt: f32) -> Option<&'static str> {
        let clock = self.clock;
        let since = |at: &f32| clock - at;
        let best = self
            .noticed
            .iter()
            .map(|(m, _)| *m)
            .filter(|m| {
                let gap = if m.urgent() {
                    LONGEST_LINE
                } else {
                    ORDINARY_GAP
                };
                clock >= OPENING
                    && self.spoke.as_ref().is_none_or(|at| since(at) >= gap)
                    && self
                        .topics
                        .get(m)
                        .is_none_or(|at| since(at) >= m.topic_gap())
            })
            .max();
        let line = best.map(|m| self.speak(m));
        self.clock += dt;
        let clock = self.clock;
        self.noticed.retain(|(m, at)| clock - at <= m.patience());
        line
    }
    /// The match just ended. A knockout still gets its remark, however recent the last line:
    /// the closing announcement has already cut that one off.
    pub fn last_word(&mut self) -> Option<&'static str> {
        let moment = self
            .noticed
            .iter()
            .filter(|(m, at)| m.eliminates() && *at == self.clock)
            .map(|(m, _)| *m)
            .max()?;
        Some(self.speak(moment))
    }
    fn speak(&mut self, moment: Moment) -> &'static str {
        let lines = moment.lines();
        let recent = &self.history[self.history.len().saturating_sub(MEMORY)..];
        let mut fresh: Vec<_> = lines
            .iter()
            .copied()
            .filter(|l| !recent.contains(l))
            .collect();
        if fresh.is_empty() {
            fresh.extend(
                lines
                    .iter()
                    .copied()
                    .min_by_key(|l| self.history.iter().rposition(|h| h == l)),
            );
        }
        self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let line = fresh[(self.seed >> 32) as usize % fresh.len()];
        self.history.push(line);
        self.spoke = Some(self.clock);
        self.topics.insert(moment, self.clock);
        self.noticed.retain(|(m, _)| *m != moment);
        line
    }
}

/// Notices a robot that ends up on its back, once per flip.
#[derive(Clone, Copy, Debug, Default)]
pub struct Posture {
    inverted: f32,
    called: bool,
}
impl Posture {
    /// `up` is the vertical component of the chassis' own up axis.
    pub fn flipped(&mut self, up: f32, dt: f32) -> bool {
        if up > 0.5 {
            *self = Self::default();
        } else if up < -0.5 {
            self.inverted += dt;
        } else {
            self.inverted = 0.;
        }
        let flipped = self.inverted >= 0.5 && !self.called;
        self.called |= flipped;
        flipped
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const DT: f32 = 1. / 120.;

    /// Runs `seconds` of play, reporting `moments(second)` on every step.
    fn play(
        commentator: &mut Commentator,
        seconds: f32,
        moments: impl Fn(f32) -> Vec<Moment>,
    ) -> Vec<(f32, &'static str)> {
        let mut lines = vec![];
        for step in 0..(seconds / DT) as usize {
            let at = step as f32 * DT;
            for moment in moments(at) {
                commentator.notice(moment);
            }
            lines.extend(commentator.advance(DT).map(|line| (at, line)));
        }
        lines
    }
    fn at(second: f32, moment: Moment) -> impl Fn(f32) -> Vec<Moment> {
        move |t| {
            if (t - second).abs() < DT / 2. {
                vec![moment]
            } else {
                vec![]
            }
        }
    }

    #[test]
    fn every_moment_speaks_its_own_lines_and_every_line_can_be_heard() {
        let mut heard = std::collections::BTreeSet::new();
        for moment in Moment::ALL {
            for seed in 0..64 {
                let lines = play(&mut Commentator::new(seed), 12., at(10., moment));
                assert_eq!(lines.len(), 1, "{moment:?}");
                assert!(moment.lines().contains(&lines[0].1), "{moment:?}");
                heard.insert(lines[0].1);
            }
        }
        assert_eq!(heard.len(), 30);
    }

    #[test]
    fn a_nonstop_brawl_is_never_talked_over() {
        for seed in 0..20 {
            let lines = play(&mut Commentator::new(seed), 300., |_| Moment::ALL.to_vec());
            assert!(lines[0].0 >= OPENING);
            assert!(
                lines
                    .windows(2)
                    .all(|w| w[1].0 - w[0].0 >= LONGEST_LINE - DT)
            );
        }
        let hits = |_| vec![Moment::HeavyHit, Moment::PartLost, Moment::Flipped];
        let lines = play(&mut Commentator::new(3), 300., hits);
        assert!((10..=20).contains(&lines.len()), "{}", lines.len());
        assert!(
            lines
                .windows(2)
                .all(|w| w[1].0 - w[0].0 >= ORDINARY_GAP - DT)
        );
        assert!(lines.windows(2).all(|w| w[0].1 != w[1].1));
        for topic in [Moment::HeavyHit, Moment::PartLost, Moment::Flipped] {
            let times: Vec<_> = lines
                .iter()
                .filter(|(_, line)| topic.lines().contains(line))
                .map(|(t, _)| t)
                .collect();
            assert!(times.windows(2).all(|w| w[1] - w[0] >= TOPIC_GAP - DT));
        }
    }

    #[test]
    fn hits_during_the_opening_or_another_line_are_forgotten() {
        let quiet = play(
            &mut Commentator::new(1),
            60.,
            at(OPENING - 1., Moment::HeavyHit),
        );
        assert!(quiet.is_empty());
        let lines = play(&mut Commentator::new(1), 60., |t| {
            [at(10., Moment::PartLost)(t), at(12., Moment::HeavyHit)(t)].concat()
        });
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn a_knockout_waits_for_the_current_line_and_outranks_everything_else() {
        let lines = play(&mut Commentator::new(1), 60., |t| {
            let brawl = if t >= 10. {
                vec![Moment::HeavyHit]
            } else {
                vec![]
            };
            [
                brawl,
                at(12., Moment::KnockedOut)(t),
                at(12., Moment::LowTime)(t),
            ]
            .concat()
        });
        assert!((lines[0].0 - 10.).abs() < 0.1);
        assert!((lines[1].0 - 10. - LONGEST_LINE).abs() < 0.1);
        assert!(Moment::KnockedOut.lines().contains(&lines[1].1));
    }

    #[test]
    fn two_knockouts_in_a_row_are_both_called() {
        let lines = play(&mut Commentator::new(1), 60., |t| {
            [
                at(10., Moment::KnockedOut)(t),
                at(17., Moment::KnockedOut)(t),
            ]
            .concat()
        });
        assert_eq!(lines.len(), 2);
        assert_ne!(lines[0].1, lines[1].1);
    }

    #[test]
    fn only_a_knockout_that_ends_the_match_gets_a_last_word() {
        let mut commentator = Commentator::new(1);
        play(&mut commentator, 10., at(9., Moment::HeavyHit));
        commentator.notice(Moment::HeavyHit);
        assert_eq!(commentator.last_word(), None);
        commentator.notice(Moment::FellOut);
        assert_eq!(commentator.last_word(), Some("Misc_DontLookDown"));

        let mut earlier = Commentator::new(1);
        play(&mut earlier, 10., |t| {
            [at(6., Moment::PartLost)(t), at(8., Moment::KnockedOut)(t)].concat()
        });
        assert_eq!(earlier.last_word(), None);

        // The first knockout still waits for the opening to pass when the second ends the match.
        let mut pending = Commentator::new(1);
        assert!(play(&mut pending, 5., at(3., Moment::KnockedOut)).is_empty());
        pending.notice(Moment::KnockedOut);
        assert!(pending.last_word().is_some());
    }

    #[test]
    fn a_robot_is_flipped_once_until_it_is_righted() {
        let mut posture = Posture::default();
        let mut hold = |up: f32, seconds: f32| {
            (0..(seconds / DT) as usize)
                .filter(|_| posture.flipped(up, DT))
                .count()
        };
        assert_eq!(hold(1., 1.), 0);
        assert_eq!(hold(-1., 0.3), 0);
        assert_eq!(hold(0., 0.1), 0);
        assert_eq!(hold(-1., 0.3), 0);
        assert_eq!(hold(-1., 5.), 1);
        assert_eq!(hold(0., 1.), 0);
        assert_eq!(hold(-1., 5.), 0);
        assert_eq!(hold(1., 0.1), 0);
        assert_eq!(hold(-1., 5.), 1);
    }
}
