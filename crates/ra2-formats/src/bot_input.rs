//! Input records of BOT controllers.
//!
//! The original executable writes `device joystick code flag` (0x4818f0 / 0x481860). BOT files
//! older than 1.11 have no joystick column. Device 0 is the keyboard and `code` is a DirectInput
//! key; device 1 is a joystick and `code` is one of the 64 inputs named at 0x5d9590, in the order
//! of the DIJOYSTATE fields read at 0x5d7330. The flag is 0 in every known file.

/// What one controller slot listens to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BotInput {
    /// DirectInput keyboard code.
    Key(i32),
    Joystick(JoystickInput),
}

/// One button or one direction of an axis or hat, on one joystick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JoystickInput {
    /// Index of the joystick in connection order.
    pub device: usize,
    code: u8,
}

/// Eight axes in both directions, 32 buttons and four hats in four directions.
pub const JOYSTICK_INPUTS: usize = 64;
const BUTTONS: usize = 16;
const HATS: usize = 48;
const AXES: [&str; 8] = ["X", "Y", "Z", "RX", "RY", "RZ", "Slider 0", "Slider 1"];

impl JoystickInput {
    pub fn new(device: usize, code: usize) -> Option<Self> {
        (code < JOYSTICK_INPUTS).then_some(Self {
            device,
            code: code as u8,
        })
    }

    pub fn code(self) -> usize {
        usize::from(self.code)
    }

    /// The name the original game shows, e.g. `-Y`, `Button 5` or `POV0 N`.
    pub fn native_name(self) -> String {
        let code = self.code();
        if code < BUTTONS {
            let sign = if code.is_multiple_of(2) { '+' } else { '-' };
            format!("{sign}{}", AXES[code / 2])
        } else if code < HATS {
            format!("Button {}", code - BUTTONS)
        } else {
            let hat = code - HATS;
            format!("POV{} {}", hat / 4, ["N", "E", "S", "W"][hat % 4])
        }
    }
}

impl BotInput {
    /// `None` for records of unknown devices or joystick inputs; they are kept but never fire.
    pub fn parse(record: &[i32]) -> Option<Self> {
        let (kind, device, code) = match *record {
            [kind, code, _] => (kind, 0, code),
            [kind, device, code, _] => (kind, device, code),
            _ => return None,
        };
        match kind {
            0 => Some(Self::Key(code)),
            1 => JoystickInput::new(device.try_into().ok()?, code.try_into().ok()?)
                .map(Self::Joystick),
            _ => None,
        }
    }

    /// The four-column record of BOT 1.11 and 1.12.
    pub fn record(self) -> Vec<i32> {
        match self {
            Self::Key(code) => vec![0, 0, code, 0],
            Self::Joystick(input) => vec![1, input.device as i32, i32::from(input.code), 0],
        }
    }
}

/// Adds the joystick column to a record of an old BOT, before the file is saved as 1.12.
pub fn upgrade(record: &mut Vec<i32>) {
    if record.len() == 3 {
        record.insert(1, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_of_every_joystick_input_survive_parsing() {
        for device in [0, 3] {
            for code in 0..JOYSTICK_INPUTS {
                let input = BotInput::Joystick(JoystickInput::new(device, code).unwrap());
                assert_eq!(input.record(), [1, device as i32, code as i32, 0]);
                assert_eq!(BotInput::parse(&input.record()), Some(input));
            }
        }
        assert_eq!(BotInput::parse(&[0, 0, 200, 0]), Some(BotInput::Key(200)));
        assert_eq!(BotInput::Key(200).record(), [0, 0, 200, 0]);
    }

    #[test]
    fn records_outside_the_native_ranges_are_not_inputs() {
        for record in [
            &[1, 0, 64, 0][..],
            &[1, 0, -1, 0],
            &[1, -1, 0, 0],
            &[2, 0, 0, 0],
            &[],
        ] {
            assert_eq!(BotInput::parse(record), None, "{record:?}");
        }
    }

    #[test]
    fn old_records_keep_their_device_when_upgraded() {
        for old in [vec![0, 57, 0], vec![1, 16, 0]] {
            let mut new = old.clone();
            upgrade(&mut new);
            assert_eq!(new.len(), 4);
            assert_eq!(BotInput::parse(&new), BotInput::parse(&old));
        }
    }

    #[test]
    fn names_match_the_table_of_the_original_executable() {
        let name = |code| JoystickInput::new(0, code).unwrap().native_name();
        for (code, native) in [
            (0, "+X"),
            (3, "-Y"),
            (5, "-Z"),
            (9, "-RY"),
            (12, "+Slider 0"),
            (15, "-Slider 1"),
            (16, "Button 0"),
            (47, "Button 31"),
            (48, "POV0 N"),
            (49, "POV0 E"),
            (50, "POV0 S"),
            (63, "POV3 W"),
        ] {
            assert_eq!(name(code), native);
        }
    }
}
