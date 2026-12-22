//! Typed records of the original Events.txt catalogue.
use arena_core::match_rules::Mode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchType {
    BattleRoyal,
    Deathmatch,
    KingOfHill,
    TableTop,
}
impl MatchType {
    fn native(value: u32) -> Option<Self> {
        Some(match value {
            0 => Self::BattleRoyal,
            1 => Self::Deathmatch,
            2 => Self::KingOfHill,
            3 => Self::TableTop,
            _ => return None,
        })
    }
    /// A Battle Royal against a single opponent is a Deathmatch in the shared match rules.
    pub fn mode(self, bots: usize) -> Mode {
        match self {
            Self::BattleRoyal if bots <= 2 => Mode::Deathmatch,
            Self::BattleRoyal => Mode::BattleRoyal,
            Self::Deathmatch => Mode::Deathmatch,
            Self::KingOfHill => Mode::KingOfHill,
            Self::TableTop => Mode::TableTop,
        }
    }
}

/// The original files give Robo-Depot's astronaut photo no model, though the game ships one.
const ASTRONAUT_PHOTO: &str = "Arenas\\event_results\\prizes\\Astronaut_Photo\\astronaut_photo.gmf";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prize {
    /// The prize's `.gmf`; `None` where Events.txt names only a folder and the text tells no more.
    pub model: Option<String>,
    pub text: String,
}
impl Prize {
    fn new(model: &str, text: &str) -> Self {
        let model = model.trim();
        let model = if model.to_ascii_lowercase().ends_with(".gmf") {
            Some(model)
        } else {
            text.contains("photo of the famous astronaut")
                .then_some(ASTRONAUT_PHOTO)
        };
        Self {
            model: model.map(str::to_owned),
            text: text.into(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct EventSpec {
    pub id: usize,
    pub name: String,
    pub description: String,
    pub rounds: usize,
    /// One prize per number of rounds won, so `rounds + 1` entries; the last is for winning the event.
    pub prizes: Vec<Prize>,
    pub trophy: String,
    pub preview: String,
    pub arena: String,
    pub arena_preview: String,
    pub bots: usize,
    pub match_type: MatchType,
}
impl EventSpec {
    pub fn prize(&self, rounds_won: usize) -> &Prize {
        &self.prizes[rounds_won.min(self.rounds)]
    }
    pub fn mode(&self) -> Mode {
        self.match_type.mode(self.bots)
    }
}

pub fn parse(bytes: &[u8]) -> Result<Vec<EventSpec>, String> {
    let text = String::from_utf8_lossy(bytes);
    let lines: Vec<_> = text.lines().collect();
    let mut at = 0;
    let mut result = vec![];
    while at < lines.len() {
        if lines[at].is_empty() {
            at += 1;
            continue;
        }
        let id = lines[at]
            .parse::<usize>()
            .map_err(|_| "Invalid native event ID")?;
        if id != result.len() {
            return Err("Native event IDs must be consecutive".into());
        }
        at += 1;
        let rounds = lines
            .get(at + 2)
            .and_then(|l| l.parse::<usize>().ok())
            .filter(|&n| n <= 16)
            .ok_or("Invalid native event rounds")?;
        let prizes_at = at + 3;
        let fields = prizes_at + 2 * (rounds + 1);
        let end = fields + 7;
        if end > lines.len() {
            return Err("Truncated Events.txt record".into());
        }
        let number = |offset: usize| lines[fields + offset].trim().parse::<u32>().ok();
        let bots = number(4)
            .filter(|n| (2..=4).contains(n))
            .ok_or("Invalid native event bot count")? as usize;
        let match_type = number(6)
            .and_then(MatchType::native)
            .ok_or("Invalid native event match type")?;
        result.push(EventSpec {
            id,
            name: lines[at].into(),
            description: lines[at + 1].into(),
            rounds,
            prizes: (0..=rounds)
                .map(|n| Prize::new(lines[prizes_at + 2 * n], lines[prizes_at + 2 * n + 1]))
                .collect(),
            trophy: lines[fields].into(),
            preview: super::super::data::ui_path(lines[fields + 1]),
            arena: lines[fields + 2].into(),
            arena_preview: lines[fields + 3].into(),
            bots,
            match_type,
        });
        at = end;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: usize, rounds: usize, bots: usize, match_type: u32) -> String {
        let mut text =
            format!("{id}\r\nName {id}\r\n<text font fg_mcn14>About {id}</text>\r\n{rounds}\r\n");
        for n in 0..=rounds {
            text +=
                &format!("Arenas\\prizes\\p{n}.gmf\r\n<text font fg_mcn14>Prize {n}</text>\r\n");
        }
        text += &format!(
            "UI\\teamhq\\events\\trophies\\Cup.tga\r\nUI\\teamhq\\events\\ev_{id}.bmp\r\nThe Octagon\r\nArenas\\octagon\\oct_preview.bmp\r\n{bots}\r\n1\r\n{match_type}\r\n"
        );
        text
    }

    #[test]
    fn records_parse_into_typed_fields() {
        let text = record(0, 4, 2, 1) + &record(1, 2, 4, 0);
        let events = parse(text.as_bytes()).unwrap();
        assert_eq!(events.len(), 2);
        let first = &events[0];
        assert_eq!((first.rounds, first.bots), (4, 2));
        assert_eq!(first.prizes.len(), 5);
        assert_eq!(
            first.prize(4).model.as_deref(),
            Some("Arenas\\prizes\\p4.gmf")
        );
        assert_eq!(first.prize(9).text, "<text font fg_mcn14>Prize 4</text>");
        assert_eq!(first.trophy, "UI\\teamhq\\events\\trophies\\Cup.tga");
        assert_eq!(first.preview, "teamhq/events/ev_0.bmp");
        assert_eq!(first.arena, "The Octagon");
        assert_eq!(first.mode(), Mode::Deathmatch);
        assert_eq!(events[1].mode(), Mode::BattleRoyal);
    }

    #[test]
    fn a_prize_without_a_model_file_keeps_its_text() {
        for path in ["Arenas\\event_results\\prizes\\", "", "  "] {
            let text = record(0, 2, 4, 0).replace("Arenas\\prizes\\p1.gmf", path);
            let events = parse(text.as_bytes()).unwrap();
            assert_eq!(events[0].prize(1).model, None, "{path:?}");
            assert_eq!(
                events[0].prize(1).text,
                "<text font fg_mcn14>Prize 1</text>"
            );
            assert!(events[0].prize(2).model.is_some());
        }
    }

    #[test]
    fn the_astronaut_photo_is_filled_in_only_where_no_model_is_named() {
        let text = "You get an autographed photo of the famous astronaut, William Fogelberger.";
        let blank = Prize::new("Arenas\\event_results\\prizes\\", text);
        assert_eq!(blank.model.as_deref(), Some(ASTRONAUT_PHOTO));
        let named = Prize::new("Arenas\\prizes\\punch.gmf", text);
        assert_eq!(named.model.as_deref(), Some("Arenas\\prizes\\punch.gmf"));
    }

    #[test]
    fn match_types_map_onto_the_shared_rules() {
        assert_eq!(MatchType::native(0), Some(MatchType::BattleRoyal));
        assert_eq!(MatchType::native(4), None);
        assert_eq!(MatchType::BattleRoyal.mode(2), Mode::Deathmatch);
        assert_eq!(MatchType::BattleRoyal.mode(4), Mode::BattleRoyal);
        assert_eq!(MatchType::KingOfHill.mode(4), Mode::KingOfHill);
        assert_eq!(MatchType::TableTop.mode(4), Mode::TableTop);
        assert_eq!(MatchType::Deathmatch.mode(2), Mode::Deathmatch);
    }

    #[test]
    fn malformed_records_are_refused() {
        assert!(parse(record(1, 4, 2, 1).as_bytes()).is_err());
        assert!(parse(record(0, 4, 5, 1).as_bytes()).is_err());
        assert!(parse(record(0, 4, 2, 7).as_bytes()).is_err());
        let truncated = &record(0, 4, 2, 1)[..80];
        assert!(parse(truncated.as_bytes()).is_err());
    }

    #[test]
    #[ignore = "requires original native season assets"]
    fn the_original_catalogue_parses_with_consistent_prizes_and_brackets() {
        let root = crate::test_assets::game_dir();
        let events = parse(&std::fs::read(root.join("Events.txt")).unwrap()).unwrap();
        assert_eq!(events.len(), 25);
        let first = &events[0];
        assert_eq!(first.name, "F.O.R.C.E. Tournament");
        assert_eq!(
            (first.rounds, first.bots, first.match_type),
            (4, 2, MatchType::Deathmatch)
        );
        assert_eq!(first.arena, "Combat Arena");
        assert_eq!(
            first.trophy,
            "UI\\teamhq\\events\\trophies\\Gold Cup Trophy.tga"
        );
        let last = &events[24];
        assert_eq!(last.name, "Father-Daughter Brunch and Robotic Combat");
        assert_eq!(last.arena, "Electric Arena");
        assert_eq!(last.prizes.len(), last.rounds + 1);
        assert_eq!(events[2].match_type, MatchType::TableTop);
        assert_eq!(events[3].match_type, MatchType::KingOfHill);
        assert_eq!(events[8].match_type, MatchType::BattleRoyal);
        assert_eq!(events[8].mode(), Mode::Deathmatch);
        assert_eq!(events[3].prize(1).model.as_deref(), Some(ASTRONAUT_PHOTO));
        for prize in events.iter().flat_map(|event| &event.prizes) {
            let model = prize.model.as_deref().expect("every prize has a model");
            assert!(root.join(model.replace('\\', "/")).is_file(), "{model}");
        }
        for event in &events {
            assert_eq!(event.prizes.len(), event.rounds + 1, "{}", event.name);
            assert_eq!(event.bots.pow(event.rounds as u32), 16, "{}", event.name);
        }
    }
}
