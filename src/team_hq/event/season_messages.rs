//! The original's messages for the end of a season. They exist only inside its executable, so they
//! are read from the player's own copy and never shipped.
use ra2_formats::league::Finish;
use std::path::Path;

const START: &[u8] = b"<text font fg_mcn16>";
const END: &[u8] = b"</text>";
/// The original has 3 MB. This port's own program can stand beside it and is far larger.
const LARGEST: u64 = 16 << 20;

/// In the order of the executable, from the worst places to the best.
pub struct SeasonMessages([String; 4]);

impl SeasonMessages {
    pub fn load(root: &Path) -> Option<Self> {
        std::fs::read_dir(root)
            .ok()?
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
            })
            .filter(|path| std::fs::metadata(path).is_ok_and(|file| file.len() <= LARGEST))
            .find_map(|path| Self::find(&std::fs::read(path).ok()?))
    }
    /// The four texts are the only strings of the executable in this form (0x6fe1c0 to 0x6fe5ca).
    pub(super) fn find(executable: &[u8]) -> Option<Self> {
        let texts: Vec<_> = executable
            .windows(START.len())
            .enumerate()
            .filter(|(_, window)| *window == START)
            .filter_map(|(at, _)| executable[at..].split(|&byte| byte == 0).next())
            .filter(|text| text.ends_with(END))
            .map(|text| text.iter().map(|&byte| char::from(byte)).collect())
            .collect();
        texts.try_into().ok().map(Self)
    }
    pub fn of(&self, finish: Finish) -> &str {
        &self.0[match finish {
            Finish::Bottom => 0,
            Finish::Backmarker => 1,
            Finish::Midfield => 2,
            Finish::Contender => 3,
        }]
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Bytes laid out like the original's, with words of our own.
    pub fn executable() -> Vec<u8> {
        let mut file = b"MZ\x90<text font fg_mcn14>other</text>\0\0".to_vec();
        for words in ["bottom", "backmarker", "midfield", "contender"] {
            file.extend([START, words.as_bytes(), END, b"\0\0\0"].concat());
        }
        file
    }

    #[test]
    fn each_group_of_places_gets_its_message_from_the_players_executable() {
        let root = std::env::temp_dir().join(format!("ra2-messages-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        assert!(SeasonMessages::load(&root).is_none());
        std::fs::write(root.join("Setup.exe"), b"MZ something else").unwrap();
        assert!(SeasonMessages::load(&root).is_none());
        std::fs::write(root.join("Robot Arena 2.EXE"), executable()).unwrap();
        let messages = SeasonMessages::load(&root).unwrap();
        for (place, words) in [
            (2, "contender"),
            (4, "contender"),
            (5, "midfield"),
            (10, "backmarker"),
            (16, "bottom"),
        ] {
            let text = messages.of(Finish::of(place));
            assert_eq!(text, format!("<text font fg_mcn16>{words}</text>"));
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_executable_without_all_four_messages_is_passed_over() {
        let file = executable();
        assert!(SeasonMessages::find(&file[..file.len() - 40]).is_none());
        assert!(SeasonMessages::find(&[file.clone(), file].concat()).is_none());
    }

    #[test]
    #[ignore = "requires the original executable in RA2_GAME_DIR"]
    fn the_original_executable_holds_the_four_messages() {
        let messages = SeasonMessages::load(&crate::test_assets::game_dir()).unwrap();
        for (place, word) in [
            (1, "Sawblade"),
            (9, "dignity"),
            (13, "wimpy"),
            (16, "bottom"),
        ] {
            assert!(messages.of(Finish::of(place)).contains(word), "{place}");
        }
    }
}
