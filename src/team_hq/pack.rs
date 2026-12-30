use ra2_formats::bot;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

#[derive(Debug, Default, PartialEq)]
pub struct Installed {
    pub robots: Vec<String>,
    pub parts: usize,
    pub kept: usize,
}

impl Installed {
    pub fn summary(&self) -> String {
        let robots = match self.robots.as_slice() {
            [] => "No robots".to_string(),
            [one] => one.clone(),
            many => format!("{} robots", many.len()),
        };
        let mut text = format!("{robots} added");
        if self.parts > 0 {
            text += &format!(" with {} new part files", self.parts);
        }
        if self.kept > 0 {
            text += &format!(
                ". {} part files you already had were kept as they were",
                self.kept
            );
        }
        text + "."
    }
}

pub const CAN_PICK: bool = cfg!(any(target_os = "ios", target_os = "macos"));

pub static PICKED: Mutex<Option<Result<Installed, String>>> = Mutex::new(None);

pub fn deliver(result: Result<Installed, String>) {
    if let Ok(mut picked) = PICKED.lock() {
        *picked = Some(result);
    }
}

pub fn take() -> Option<Result<Installed, String>> {
    PICKED.lock().ok()?.take()
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn install_file(source: &Path, game: &Path) -> Result<Installed, String> {
    if source
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("bot"))
    {
        return install(source, game);
    }
    let file = fs::File::open(source).map_err(|e| format!("Cannot open that file: {e}."))?;
    let stamp = std::time::UNIX_EPOCH
        .elapsed()
        .map_err(|e| e.to_string())?
        .as_nanos();
    let staging =
        std::env::temp_dir().join(format!("ra2-robot-import-{}-{stamp}", std::process::id()));
    fs::create_dir(&staging).map_err(|e| e.to_string())?;
    let result = crate::unzip::unpack(std::io::BufReader::with_capacity(1 << 20, file), &staging)
        .map_err(|_| "That ZIP file can't be read.".to_string())
        .and_then(|()| install(&staging, game));
    let _ = fs::remove_dir_all(&staging);
    result
}

pub fn install(source: &Path, game: &Path) -> Result<Installed, String> {
    let mut installed = Installed::default();
    let mut files = vec![];
    if source.is_dir() {
        crate::content::scan(source, &mut files)?;
        files.sort();
    } else {
        files.push(source.to_path_buf());
    }
    let robots: Vec<_> = files
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("bot")))
        .filter_map(|path| {
            let bytes = fs::read(path).ok()?;
            let robot = bot::decode(&bytes).ok()?;
            Some((path, robot.name, bytes))
        })
        .collect();
    if robots.is_empty() {
        return Err("No Robot Arena 2 robot (.bot file) was found in what you picked.".into());
    }
    for path in &files {
        let Ok(relative) = path.strip_prefix(source) else {
            continue;
        };
        if let Some(inside) = under_components(relative) {
            let target = existing_case(game, &Path::new("Components").join(inside));
            if target.exists() {
                installed.kept += 1;
            } else {
                copy(path, &target)?;
                installed.parts += 1;
            }
        }
    }
    for (path, name, bytes) in robots {
        let name = file_name(&name)
            .or_else(|| {
                path.file_stem()
                    .and_then(|s| file_name(&s.to_string_lossy()))
            })
            .unwrap_or_else(|| "Imported robot".into());
        let designs = game.join("Robot Designs");
        let mut target = designs.join(format!("{name}.bot"));
        let mut n = 2;
        while target.exists() && fs::read(&target).ok().as_deref() != Some(&bytes[..]) {
            target = designs.join(format!("{name} {n}.bot"));
            n += 1;
        }
        if !target.exists() {
            super::write_atomic(&target, &bytes)?;
        }
        let stem: String = target.file_stem().unwrap().to_string_lossy().into();
        if !installed.robots.contains(&stem) {
            installed.robots.push(stem);
        }
    }
    Ok(installed)
}

fn under_components(relative: &Path) -> Option<PathBuf> {
    let parts: Vec<_> = relative.components().collect();
    let at = parts
        .iter()
        .position(|c| c.as_os_str().eq_ignore_ascii_case("components"))?;
    let rest: PathBuf = parts[at + 1..].iter().collect();
    (rest.components().count() > 0).then_some(rest)
}

fn existing_case(root: &Path, relative: &Path) -> PathBuf {
    let mut path = root.to_path_buf();
    for part in relative.components() {
        let part = part.as_os_str();
        let matched = fs::read_dir(&path).ok().and_then(|entries| {
            entries
                .flatten()
                .map(|e| e.file_name())
                .find(|n| n.eq_ignore_ascii_case(part))
        });
        path.push(matched.as_deref().unwrap_or(part));
    }
    path
}

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::copy(from, to)
        .map(|_| ())
        .map_err(|e| format!("{}: {e}", to.display()))
}

fn file_name(name: &str) -> Option<String> {
    let clean: String = name
        .trim()
        .chars()
        .filter(|c| !matches!(c, '/' | '\\' | ':' | '\0') && !c.is_control())
        .collect();
    let mut clean = clean.trim_matches(['.', ' ']).to_string();
    while clean.len() > 4 && clean[clean.len() - 4..].eq_ignore_ascii_case(".bot") {
        clean.truncate(clean.len() - 4);
        clean = clean.trim_end_matches(['.', ' ']).to_string();
    }
    (!clean.is_empty()).then_some(clean)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn game() -> (tempfile_dir::Dir, PathBuf) {
        let dir = tempfile_dir::Dir::new("pack-game");
        let root = dir.0.clone();
        fs::create_dir_all(root.join("Components/Styles")).unwrap();
        fs::create_dir_all(root.join("Robot Designs")).unwrap();
        fs::write(root.join("Components/Styles/anchor1.txt"), "stock").unwrap();
        (dir, root)
    }

    pub fn sample_bot() -> Vec<u8> {
        concat!(
            "1.12\nName: Fixture\nClass: 0\n1\nfalse\n2\n-1\n0\n0\n0 0 0\n0 0 0 1\n0 0\nChassis\n\n",
            "3\n0 0\n1000 0\n0 1000\n0\n0.5 1\ntrue\n274 3 3 1\n1\n3 1 3 0\nRAW\n0 1 0\n0 1 0\n0 1 0\n",
            "0 0\n1 0\n0 1\n0 0 0\n1 0 0\n0 0 1\n0\n1\n2\nfalse\nfalse\n0\n0\n0\n0\n0 8 0 80 0\n",
            "0.2 0.2 0.2 0.85 20\n0\n0\n0\n1\n0 0 0\n0 0 0 1\n0 0\nWheel\nComponents\\wheel.txt\n",
            "false\n0\n1\nName: Drive\n0 0 1\n1\n0 0 10 0\n1\n1\nF\n0 0 0\n",
        )
        .as_bytes()
        .to_vec()
    }

    #[test]
    fn a_robot_pack_adds_its_robot_and_new_parts_and_keeps_existing_parts() {
        let (_dir, game) = game();
        let pack = tempfile_dir::Dir::new("pack-source");
        let bytes = sample_bot();
        let name = bot::decode(&bytes).unwrap().name;
        fs::create_dir_all(pack.0.join("Hypno/Robot Designs")).unwrap();
        fs::write(pack.0.join("Hypno/Robot Designs/whatever.bot"), &bytes).unwrap();
        fs::create_dir_all(pack.0.join("Hypno/components/styles/disc")).unwrap();
        fs::write(pack.0.join("Hypno/components/styles/anchor1.txt"), "mod").unwrap();
        fs::write(pack.0.join("Hypno/components/styles/disc/disc.txt"), "new").unwrap();

        let installed = install(&pack.0, &game).unwrap();

        assert_eq!(installed.robots, vec![name.clone()]);
        assert_eq!((installed.parts, installed.kept), (1, 1));
        assert_eq!(
            fs::read(game.join(format!("Robot Designs/{name}.bot"))).unwrap(),
            bytes
        );
        assert_eq!(
            fs::read_to_string(game.join("Components/Styles/anchor1.txt")).unwrap(),
            "stock"
        );
        assert_eq!(
            fs::read_to_string(game.join("Components/Styles/disc/disc.txt")).unwrap(),
            "new"
        );
        let folders: Vec<_> = fs::read_dir(game.join("Components"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(folders, ["Styles"]);
    }

    fn add_archived_wheel(game: &Path) {
        const WHEEL_ARCHIVE: &[u8] = b"CFL3\x35\0\0\0\x22\0\0\0\x25\0\0\0\x1a\0\0\0\
                        \x78\x01\x01\x1a\0\xe5\xffdir=wheel\nmodel=wheel.gmf\n\
                        \0\0\0\0\x22\0\0\0\x1a\0\0\0\x0c\0\0\0\x01\0\0\0\x14\0Components\\Wheel.txt";
        fs::write(game.join("Components.cfz"), WHEEL_ARCHIVE).unwrap();
        fs::create_dir(game.join("Components/wheel")).unwrap();
        fs::write(
            game.join("Components/wheel/wheel.gmf"),
            "GMA\n*GABRIEL_ASCIIEXPORT 3\n*GMID_ATTACHMENTPT\n{\n*NODE_NAME mount\n}\n\
             *GMID_HAVOK_RBCOLLECTION\n{\n*GMID_HAVOK_RIGIDBODY_LIST\n{\n\
             *GMID_HAVOK_RIGIDBODY\n{\n*MASS 17\n}\n}\n}\n",
        )
        .unwrap();
    }

    #[test]
    fn damage_lab_uses_loose_parts_only_when_missing_from_the_archive() {
        use crate::destruction::content::Content;

        let (_dir, game) = game();
        add_archived_wheel(&game);
        fs::create_dir_all(game.join("AI/Team0")).unwrap();
        fs::write(game.join("AI/Team0/Bot0.bot"), sample_bot()).unwrap();
        fs::create_dir_all(game.join("Arenas/Practice Arena")).unwrap();
        fs::write(
            game.join("Arenas/Practice Arena/practice_arena.gmf"),
            "GMA\n*GABRIEL_ASCIIEXPORT 3\n*GEOMOBJECT\n{\n*NODE_NAME h_box\n*MESH\n{\n\
             *MESH_NUMVERTEX 1\n*MESH_VERTEX_LIST\n{\n*MESH_VERTEX 0 0 0 0\n}\n}\n}\n",
        )
        .unwrap();
        let loose = "dir=Wheel\nmodel=Wheel.gmf\nmass=12.5\nhitpoints=325\n";
        fs::write(game.join("Components/wheel.txt"), loose).unwrap();
        let stock = Content::load(&game).unwrap();
        assert_eq!(stock.assembly.parts[1].mass, 17.0);

        let path = game.join("Robot Designs/Custom.bot");
        let mut robot = bot::decode(&sample_bot()).unwrap();
        robot.components[1].definition = r"Components\STYLES\Custom.txt".into();
        fs::write(&path, bot::encode(&robot).unwrap()).unwrap();
        assert!(Content::load_file(&game, Some(&path)).is_err());
        fs::write(game.join("Components/Styles/custom.TXT"), loose).unwrap();
        let custom = Content::load_file(&game, Some(&path)).unwrap();
        assert_eq!(custom.assembly.parts[1].mass, 12.5);
        assert_eq!(custom.health.parts[1].maximum, 325.0);
    }

    #[test]
    fn a_pack_can_add_an_alias_but_not_replace_an_archived_wheel() {
        let (_dir, game) = game();
        add_archived_wheel(&game);
        let pack = tempfile_dir::Dir::new("pack-wheel");
        fs::write(pack.0.join("robot.bot"), sample_bot()).unwrap();
        fs::create_dir(pack.0.join("components")).unwrap();
        let loose = "dir=wheel\nmodel=wheel.gmf\nmass=12.5\n";
        fs::write(pack.0.join("components/wheel.txt"), loose).unwrap();
        fs::write(pack.0.join("components/custom.txt"), loose).unwrap();

        let first = install(&pack.0, &game).unwrap();
        let again = install(&pack.0, &game).unwrap();
        assert_eq!(again.robots, first.robots);
        assert_eq!(again.parts, 0);
        let catalog =
            crate::editor::catalog::Catalog::load(&game, &mut Default::default()).unwrap();
        let wheel = &catalog.components["components/wheel.txt"];
        let alias = &catalog.components["components/custom.txt"];
        assert_eq!(wheel.reference, r"Components\Wheel.txt");
        assert_eq!(alias.model.bodies[0].mass, 12.5);
        assert_eq!(wheel.model.bodies[0].mass, 17.0);
    }

    #[test]
    fn a_single_bot_file_installs_and_a_different_robot_with_the_same_name_is_kept_apart() {
        let (_dir, game) = game();
        let pack = tempfile_dir::Dir::new("pack-file");
        let bytes = sample_bot();
        let name = bot::decode(&bytes).unwrap().name;
        let file = pack.0.join("robot.BOT");
        fs::write(&file, &bytes).unwrap();
        assert_eq!(
            install_file(&file, &game).unwrap().robots,
            vec![name.clone()]
        );
        assert_eq!(install(&file, &game).unwrap().robots, vec![name.clone()]);
        fs::write(game.join(format!("Robot Designs/{name}.bot")), b"older").unwrap();
        assert_eq!(
            install(&file, &game).unwrap().robots,
            vec![format!("{name} 2")]
        );
    }

    #[test]
    fn a_chosen_zip_installs_the_robot_and_its_parts() {
        use std::io::Write;
        let (_dir, game) = game();
        let pack = tempfile_dir::Dir::new("pack-chosen");
        let bytes = sample_bot();
        let name = bot::decode(&bytes).unwrap().name;
        let archive = pack.0.join("Hypno.ZIP");
        let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
        for (path, content) in [
            ("Hypno/robot.bot", &bytes[..]),
            ("Hypno/Components/disc/disc.txt", &b"new"[..]),
        ] {
            zip.start_file(path, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(content).unwrap();
        }
        zip.finish().unwrap();
        let installed = install_file(&archive, &game).unwrap();
        assert_eq!(installed.robots, vec![name.clone()]);
        assert_eq!(
            fs::read(game.join(format!("Robot Designs/{name}.bot"))).unwrap(),
            bytes
        );
        assert_eq!((installed.parts, installed.kept), (1, 0));
        assert_eq!(
            fs::read_to_string(game.join("Components/disc/disc.txt")).unwrap(),
            "new"
        );

        let broken = pack.0.join("broken.zip");
        fs::write(&broken, "not a ZIP").unwrap();
        assert!(install_file(&broken, &game).is_err());
    }

    #[test]
    fn a_pick_without_a_readable_robot_is_refused_before_anything_is_copied() {
        let (_dir, game) = game();
        let pack = tempfile_dir::Dir::new("pack-empty");
        fs::create_dir_all(pack.0.join("Components/disc")).unwrap();
        fs::write(pack.0.join("Components/disc/disc.txt"), "new").unwrap();
        fs::write(pack.0.join("broken.bot"), "not a robot").unwrap();
        assert!(install(&pack.0, &game).is_err());
        assert!(!game.join("Components/disc").exists());
    }

    #[test]
    fn the_same_robot_twice_in_a_pack_is_one_robot() {
        let (_dir, game) = game();
        let pack = tempfile_dir::Dir::new("pack-twice");
        fs::write(pack.0.join("a.bot"), sample_bot()).unwrap();
        fs::write(pack.0.join("b.bot"), sample_bot()).unwrap();
        assert_eq!(install(&pack.0, &game).unwrap().robots.len(), 1);
    }

    #[test]
    fn robot_names_become_safe_design_names() {
        assert_eq!(file_name("Spinner.bot").as_deref(), Some("Spinner"));
        assert_eq!(file_name("Spinner.BOT.bot ").as_deref(), Some("Spinner"));
        assert_eq!(file_name("..\\../x").as_deref(), Some("x"));
        assert_eq!(file_name("../"), None);
    }

    #[test]
    #[ignore = "needs RA2_PACK (an unpacked robot pack) and a scratch RA2_GAME_DIR"]
    fn a_community_pack_installs_into_a_game_folder() {
        let pack = PathBuf::from(std::env::var("RA2_PACK").unwrap());
        let game = PathBuf::from(std::env::var("RA2_GAME_DIR").unwrap());
        let installed = install(&pack, &game).unwrap();
        println!("{installed:?}\n{}", installed.summary());
        let catalog =
            crate::editor::catalog::Catalog::load(&game, &mut Default::default()).unwrap();
        for robot in &installed.robots {
            let path = game.join(format!("Robot Designs/{robot}.bot"));
            let mut editor = crate::editor::Editor::default();
            crate::editor::controls::load(&mut editor, &path).unwrap();
            println!("{robot}: {} parts", editor.document.robot.components.len());
            for c in &editor.document.robot.components[1..] {
                assert!(
                    catalog
                        .components
                        .contains_key(&ra2_formats::components::normalize(&c.definition)),
                    "{robot} is missing {}",
                    c.definition
                );
            }
        }
    }

    mod tempfile_dir {
        pub struct Dir(pub std::path::PathBuf);
        impl Dir {
            pub fn new(tag: &str) -> Self {
                let path = std::env::temp_dir().join(format!(
                    "ra2-{tag}-{}-{:?}",
                    std::process::id(),
                    std::thread::current().id()
                ));
                let _ = std::fs::remove_dir_all(&path);
                std::fs::create_dir_all(&path).unwrap();
                Self(path)
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }
}
