//! The workshop reads its hints from the player's copy of Robot Arena 2. Data-only
//! installs (including mobile) get short instructions of our own instead.
use super::{Catalog, Editor, Mode};
use crate::legacy_ui::{
    State,
    assets::LegacyAssets,
    controls::{node, set},
};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    sync::OnceLock,
};

// Byte offsets in the English 1.12 executable. The address of the image path
// checks the layout before we interpret any of the surrounding strings.
const START: usize = 0x2f04f8;
const END: usize = 0x2f187c;
fn read_texts(mut file: File) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(START as u64)).ok()?;
    let mut data = vec![0; END - START];
    file.read_exact(&mut data).ok()?;
    data[0x2f1514 - START..]
        .starts_with(b"botlab\\tip.bmp\"")
        .then_some(data)
}

fn sentence(data: &[u8], offset: usize) -> Option<&str> {
    let bytes = data.get(offset - START..)?;
    let end = bytes.iter().position(|&b| b == 0)?;
    let text = std::str::from_utf8(&bytes[..end]).ok()?;
    (!text.is_empty() && !text.contains(char::is_control)).then_some(text)
}

#[derive(Default)]
pub(super) struct Tips {
    texts: OnceLock<Vec<u8>>,
    choice: usize,
}

impl Tips {
    pub(super) fn show(
        &mut self,
        editor: &Editor,
        catalog: &Catalog,
        assets: &LegacyAssets,
        ui: &mut State,
        entering: bool,
    ) {
        let texts = self.texts.get_or_init(|| {
            catalog
                .index
                .iter()
                .filter(|(name, _)| name.ends_with(".exe") && !name.contains('/'))
                .find_map(|(_, path)| read_texts(File::open(path).ok()?))
                .unwrap_or_default()
        });
        if entering {
            self.choice = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |time| time.subsec_nanos() as usize);
        }
        let (offset, fallback) = hint(editor, catalog, self.choice);
        let caption = sentence(texts, offset).unwrap_or(fallback);
        let mut icon = node("Image", "tip icon", [0., 1., 19., 17.], vec![]);
        set(&mut icon, "_Filename", "botlab/tip.bmp");
        let mut text = node("Text", "tip text", [21., 13., 0., 0.], vec![]);
        set(&mut text, "_Text", caption);
        set(&mut text, "_Font", "fg_mcn14");
        set(&mut text, "_ForeColor", ".5 .6 1 1");
        let width = 21.
            + assets
                .font("fg_mcn14")
                .map_or(0., |font| font.measure(caption));
        // botlabwin.gib reserves the bottom 49 pixels for the tip and navigation.
        let mut group = node(
            "Group",
            "workshop tip",
            [0., 0., width, 49.],
            vec![icon, text],
        );
        set(&mut group, "Position", "0.5 1 1 1");
        set(&mut group, "Alignment", 34);
        ui.attachments.push(("botlab win".into(), group.into()));
    }
}

// The page's build advice takes precedence over general hints (0x43e95f).
fn hint(editor: &Editor, catalog: &Catalog, choice: usize) -> (usize, &'static str) {
    use Mode::*;
    let robot = &editor.document.robot;
    let mode = editor.mode;
    if robot.chassis.model.is_none() {
        return match mode {
            Chassis => (0x2f17ac, "Open Structure Design to draw the baseplate."),
            Base if editor.closed => (0x2f1814, "Drag the corner points to reshape the baseplate."),
            Base => (0x2f17e4, "Mark the corner points on the grid."),
            _ => (0x2f1844, "Start in Chassis to give your robot a frame."),
        };
    }
    if mode == Top {
        return (0x2f1770, "Move the top corners to shape the sides.");
    }
    if mode == Components {
        if editor.pending.is_some() {
            return (
                0x2f04f8,
                "Position the part, then click to fasten it. Shift rotates it and Ctrl changes its height.",
            );
        }
        if editor.catalog_selection
            && let Some(part) = catalog.components.get(&editor.component)
        {
            return if part.model.attachments.len() > 1 {
                (
                    0x2f0828,
                    "Choose a green mounting point, then select Attach.",
                )
            } else {
                (0x2f07f4, "Select Attach to position this part.")
            };
        }
        if !robot.components.iter().any(|p| p.class == "ControlBoard") {
            return (
                0x2f1700,
                "Add a Control Board from Power before you wire the robot.",
            );
        }
    } else if robot.components.len() == 1 {
        return (0x2f1738, "Open Components to fit parts to the frame.");
    }
    if robot.controllers.is_empty() {
        return (0x2f16b0, "Set up your controls in Wiring.");
    }
    let suggestions = [
        (
            mode != Paint,
            (0x2f1668, "Give your robot a finish in Paint Shop."),
        ),
        (
            mode != Components,
            (0x2f1628, "Change your equipment in Components."),
        ),
        (
            !matches!(mode, Chassis | Armor),
            (0x2f15e8, "Fit armor in Chassis."),
        ),
        (mode != Test, (0x2f15b4, "Try the controls in Test Robot.")),
    ];
    let mut eligible = suggestions.iter().filter(|(show, _)| *show);
    eligible.nth(choice % eligible.clone().count()).unwrap().1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instructions_come_from_a_matching_executable_only() {
        let mut bytes = vec![0; END - START];
        let put = |bytes: &mut [u8], at: usize, text: &[u8]| {
            bytes[at - START..at - START + text.len()].copy_from_slice(text)
        };
        put(&mut bytes, 0x2f1844, b"Begin with a frame.");
        let path = std::env::temp_dir().join(format!("ra2-tips-{}.exe", std::process::id()));
        let write = |bytes: &[u8]| {
            use std::io::Write;
            let mut file = File::create(&path).unwrap();
            file.seek(SeekFrom::Start(START as u64)).unwrap();
            file.write_all(bytes).unwrap();
        };
        write(&bytes);
        assert!(read_texts(File::open(&path).unwrap()).is_none());
        put(&mut bytes, 0x2f1514, b"botlab\\tip.bmp\"");
        write(&bytes);
        let data = read_texts(File::open(&path).unwrap()).unwrap();
        std::fs::remove_file(path).unwrap();
        let (offset, _) = hint(&Editor::default(), &Catalog::default(), 0);
        assert_eq!(sentence(&data, offset), Some("Begin with a frame."));
        assert_eq!(sentence(&data, 0x2f17ac), None);
    }
}
