//! Component images of other players' robots. The ones that differ from this machine's files
//! are kept in memory only: nothing is ever written to a game folder.
use crate::editor::catalog::Catalog;
use arena_net::{
    lobby::Digest,
    textures::{Paint, TextureRef, validate},
};
use arena_runtime::content::{
    RobotTextures, TextureOverrides, TextureSource, texture_extension, texture_name,
};
use bevy::{
    asset::RenderAssetUsages,
    image::{CompressedImageFormats, ImageSampler, ImageType},
    prelude::*,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// Every GPU this game runs on can draw an image of this width and height.
const MAX_SIDE: u32 = 4096;
/// Downloads kept after a lobby closes, so that the next one with the same friends is quick.
const CACHE_BYTES: usize = 64 * 1024 * 1024;

struct RobotPaint {
    images: Vec<TextureRef>,
    local: BTreeMap<Digest, Arc<[u8]>>,
}

#[derive(Default)]
pub(super) struct Textures {
    robots: BTreeMap<u8, RobotPaint>,
    downloads: Vec<(Digest, Arc<[u8]>)>,
}
impl Textures {
    /// Records the images of a robot and returns those that need no download.
    pub fn declare(
        &mut self,
        slot: u8,
        textures: Vec<TextureRef>,
        catalog: &Catalog,
    ) -> Vec<(Digest, Arc<[u8]>)> {
        let mut found = BTreeMap::new();
        let announced_models = RobotTextures::new(textures.iter().map(|t| {
            catalog
                .components
                .get(&t.component)
                .map(|a| a.source.as_path())
        }));
        for (i, t) in textures.iter().enumerate() {
            if found.contains_key(&t.digest) {
                continue;
            }
            let own_file = || {
                let model = &catalog.components.get(&t.component)?.source;
                let bytes = announced_models
                    .for_model(i, model)
                    .read(&t.file)
                    .ok()?
                    .bytes;
                (blake3::hash(&bytes) == t.digest).then(|| bytes.into())
            };
            if let Some(bytes) = self.download(&t.digest).or_else(own_file) {
                found.insert(t.digest, bytes);
            }
        }
        let available = found
            .iter()
            .map(|(&digest, bytes)| (digest, bytes.clone()))
            .collect();
        self.robots.insert(
            slot,
            RobotPaint {
                images: textures,
                local: found,
            },
        );
        available
    }
    pub fn store(&mut self, digest: Digest, bytes: Arc<[u8]>) {
        self.downloads.retain(|(d, _)| *d != digest);
        self.downloads.push((digest, bytes));
        let used = self
            .robots
            .values()
            .flat_map(|p| &p.images)
            .map(|t| t.digest);
        let used = used.collect::<BTreeSet<_>>();
        let mut total = self.downloads.iter().map(|(_, b)| b.len()).sum::<usize>();
        self.downloads.retain(|(d, bytes)| {
            let keep = total <= CACHE_BYTES || used.contains(d);
            if !keep {
                total -= bytes.len();
            }
            keep
        });
    }
    pub fn retain_slots(&mut self, keep: impl Fn(u8) -> bool) {
        self.robots.retain(|slot, _| keep(*slot));
    }
    pub fn for_match(&self, slot: u8) -> TextureOverrides {
        let Some(paint) = self.robots.get(&slot) else {
            return TextureOverrides::new();
        };
        paint
            .images
            .iter()
            .filter_map(|t| {
                let bytes = paint
                    .local
                    .get(&t.digest)
                    .cloned()
                    .or_else(|| self.download(&t.digest))?;
                if let Err(e) = check(&t.file, &bytes) {
                    warn!("Ignored a received texture {}: {e}", t.file);
                    return None;
                }
                Some(((t.component.clone(), t.file.clone()), bytes))
            })
            .collect()
    }
    fn download(&self, digest: &Digest) -> Option<Arc<[u8]>> {
        self.downloads
            .iter()
            .find(|(d, _)| d == digest)
            .map(|(_, bytes)| bytes.clone())
    }
}

/// The images this machine draws a robot's components with, and the names of those that are
/// too large to send. The chassis paint is not among them: it is part of the BOT.
pub(super) fn collect(
    robot: &arena_core::robot::RobotDefinition,
    catalog: &Catalog,
) -> (Paint, Vec<String>) {
    let mut seen = BTreeSet::new();
    let mut textures: Vec<TextureRef> = vec![];
    let mut content = vec![];
    let mut too_large = vec![];
    let sources = crate::content::robots::textures(robot, catalog);
    for (i, component) in robot.components.iter().enumerate() {
        if component.class == "SmartZone" {
            continue;
        }
        let key = ra2_formats::components::normalize(&component.definition);
        let Some(asset) = catalog.components.get(&key) else {
            continue;
        };
        let files = sources.for_model(i, &asset.source);
        let materials = asset
            .model
            .materials
            .values()
            .flat_map(|m| std::iter::once(m).chain(m.submaterials.values()));
        for texture in materials.flat_map(|m| m.texture.iter().chain(&m.reflection_texture)) {
            let file = texture_name(&texture.file);
            if !seen.insert((key.clone(), file.clone())) {
                continue;
            }
            let Ok(image) = files.read(&file) else {
                continue;
            };
            if check(&file, &image.bytes).is_err() {
                continue;
            }
            textures.push(TextureRef {
                component: key.clone(),
                file: file.clone(),
                digest: *blake3::hash(&image.bytes).as_bytes(),
                size: image.bytes.len() as u32,
            });
            if validate(&textures).is_ok() {
                content.push(image.bytes.into());
            } else {
                textures.pop();
                too_large.push(file);
            }
        }
    }
    (textures.into_iter().zip(content).collect(), too_large)
}

/// Reads the size before decoding: a small file can claim an enormous image.
fn check(file: &str, bytes: &[u8]) -> Result<(), String> {
    let extension = texture_extension(file);
    let read = |at: usize, len: usize| bytes.get(at..at + len);
    let sides = match extension.as_str() {
        "bmp" => read(18, 8).map(|b| {
            let side = |i: usize| i32::from_le_bytes(b[i..i + 4].try_into().unwrap());
            [side(0).unsigned_abs(), side(4).unsigned_abs()]
        }),
        "tga" => read(12, 4).map(|b| {
            [
                u32::from(u16::from_le_bytes([b[0], b[1]])),
                u32::from(u16::from_le_bytes([b[2], b[3]])),
            ]
        }),
        "png" => read(16, 8).map(|b| {
            let side = |i: usize| u32::from_be_bytes(b[i..i + 4].try_into().unwrap());
            [side(0), side(4)]
        }),
        _ => return Err(format!("unsupported format {extension}")),
    }
    .ok_or("truncated header")?;
    if sides.iter().any(|s| !(1..=MAX_SIDE).contains(s)) {
        return Err(format!("{} x {} pixels", sides[0], sides[1]));
    }
    Image::from_buffer(
        bytes,
        ImageType::Extension(&extension),
        CompressedImageFormats::NONE,
        true,
        ImageSampler::Default,
        RenderAssetUsages::default(),
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bmp(side: usize, [r, g, b]: [u8; 3]) -> Vec<u8> {
        arena_core::editor::paint::bmp(side, side, &[r, g, b, 255].repeat(side * side)).unwrap()
    }

    fn reference(file: &str, bytes: &[u8]) -> TextureRef {
        TextureRef {
            component: "components/axe.txt".into(),
            file: file.into(),
            digest: *blake3::hash(bytes).as_bytes(),
            size: bytes.len() as u32,
        }
    }

    #[test]
    fn received_images_are_checked_before_they_are_drawn() {
        assert_eq!(check("a.bmp", &bmp(8, [255, 0, 0])), Ok(()));
        let mut bomb = bmp(8, [0; 3]);
        bomb[18..22].copy_from_slice(&60_000u32.to_le_bytes());
        assert!(check("a.bmp", &bomb).unwrap_err().contains("60000"));
        assert!(check("a.bmp", b"BM").is_err());
        assert!(check("a.exe", &bmp(8, [0; 3])).is_err());
        let mut tga = vec![0; 18];
        tga[2] = 2;
        tga[12..16].copy_from_slice(&[255, 255, 255, 255]);
        assert!(check("a.tga", &tga).is_err());
    }

    #[test]
    fn an_extra_local_map_does_not_hide_the_verified_owners_paint() {
        use crate::content::robots;
        use arena_runtime::content::ComponentTextures;
        let (robot, catalog) = robots::texture_tests::robot("peer-maps");
        let extra = catalog.root.join("bar/maps/steel.bmp");
        std::fs::remove_file(&extra).unwrap();
        let (paint, _) = collect(&robot, &catalog);
        assert_eq!(paint.len(), 1);
        let (arm, expected) = paint.into_iter().next().unwrap();
        std::fs::write(extra, bmp(1, [0, 255, 0])).unwrap();
        let mut peer = Textures::default();
        let found = peer.declare(1, vec![arm.clone()], &catalog);
        assert_eq!(found.len(), 1, "an identical copy is available locally");
        let source = ComponentTextures {
            files: robots::textures(&robot, &catalog)
                .for_model(2, &catalog.components[&arm.component].source),
            component: &arm.component,
            overrides: &peer.for_match(1),
        };
        let shown = source.read(&arm.file).unwrap();
        std::fs::remove_dir_all(catalog.root).unwrap();
        assert_eq!(shown.bytes, &*expected);
    }

    fn check_shared_image(name: &str, component: &str, folder: &str, file: &str) {
        let root = crate::test_assets::game_dir();
        let catalog = Catalog::load(&root, &mut Default::default()).unwrap();
        let robot = crate::test_assets::robot(&format!("Robot Designs/{name}.bot"));
        let (paint, _) = collect(&robot, &catalog);
        let expected =
            std::fs::read(root.join(format!("Components/{folder}/maps/{file}"))).unwrap();
        let (image, bytes) = paint
            .iter()
            .find(|(t, _)| t.component == component && t.file == file)
            .unwrap_or_else(|| panic!("{name} did not share {file}"));
        assert_eq!(
            blake3::hash(bytes),
            blake3::hash(&expected),
            "{name} {file}"
        );
        let mut peer = Textures::default();
        let list = paint.iter().map(|(t, _)| t.clone()).collect();
        let found = peer.declare(1, list, &catalog);
        assert!(
            found.iter().any(|(d, _)| *d == image.digest),
            "unneeded download of {file}"
        );
    }

    #[test]
    #[ignore = "requires community Tip Top in RA2_GAME_DIR"]
    fn community_tip_top_shares_the_drum_reflection() {
        check_shared_image(
            "Tip Top",
            "components/lt_hdrum1.txt",
            "lt_hdrum",
            "drumshine.bmp",
        );
    }

    #[test]
    #[ignore = "requires community Elysium in RA2_GAME_DIR"]
    fn community_elysium_shares_the_steel_shown_on_its_arms() {
        check_shared_image(
            "Elysium",
            "components/flippermaker.txt",
            "extenders",
            "steel.bmp",
        );
    }

    #[test]
    #[ignore = "requires the original robot files"]
    fn every_installed_robot_is_drawn_from_equal_files_without_a_transfer() {
        let root = crate::test_assets::game_dir();
        let catalog = Catalog::load(&root, &mut Default::default()).unwrap();
        let mut t = Textures::default();
        let mut images = 0;
        for entry in crate::content::robots::load(&root).unwrap() {
            let (paint, too_large) = collect(&entry.robot, &catalog);
            assert_eq!(too_large, Vec::<String>::new(), "{}", entry.robot.name);
            let content = paint.iter().map(|(t, _)| t.digest).collect::<BTreeSet<_>>();
            images += content.len();
            let list = paint.iter().map(|(t, _)| t.clone()).collect();
            let found = t.declare(1, list, &catalog);
            assert_eq!(found.len(), content.len(), "{}", entry.robot.name);
            assert!(t.downloads.is_empty());
            let shown = t.for_match(1);
            for (image, bytes) in paint {
                assert_eq!(shown[&(image.component, image.file)], bytes);
            }
        }
        assert!(images > 50, "only {images} component images");
    }

    #[test]
    #[ignore = "requires the original robot files"]
    fn chassis_paint_from_custom_textures_travels_inside_the_bot() {
        let root = crate::test_assets::game_dir();
        let mut robot = (*crate::content::robots::load(&root).unwrap()[0].robot).clone();
        let pixels = (0..256 * 256)
            .flat_map(|i| [i as u8, (i / 256) as u8, 77, 255])
            .collect::<Vec<_>>();
        let paint = arena_core::editor::paint::from_rgba(256, 256, &pixels).unwrap();
        robot.chassis.texture = Some(paint);
        let sent = ra2_formats::bot::encode(&robot).unwrap();
        let received = ra2_formats::bot::decode(&sent).unwrap();
        assert_eq!(received.chassis.texture, robot.chassis.texture);
    }

    #[test]
    fn a_robot_uses_only_downloads_made_for_it_and_the_cache_stays_bounded() {
        let (red, blue) = (bmp(8, [255, 0, 0]), bmp(8, [0, 0, 255]));
        let catalog = Catalog::default();
        let mut t = Textures::default();
        assert!(
            t.declare(1, vec![reference("a.bmp", &red)], &catalog)
                .is_empty()
        );
        assert!(
            t.declare(2, vec![reference("a.bmp", &blue)], &catalog)
                .is_empty()
        );
        for bytes in [&red, &blue] {
            t.store(*blake3::hash(bytes).as_bytes(), bytes.clone().into());
        }
        let key = ("components/axe.txt".to_string(), "a.bmp".to_string());
        assert_eq!(&*t.for_match(1)[&key], &red[..]);
        assert_eq!(&*t.for_match(2)[&key], &blue[..]);
        assert!(t.for_match(3).is_empty());

        // A new lobby with the same robot finds the image without a download.
        t.retain_slots(|_| false);
        let found = t.declare(1, vec![reference("a.bmp", &red)], &catalog);
        assert_eq!(found.len(), 1);
        for i in 0..20u8 {
            t.store([i; 32], vec![i; 4 * 1024 * 1024].into());
        }
        let total = t.downloads.iter().map(|(_, b)| b.len()).sum::<usize>();
        assert!(total <= CACHE_BYTES);
        assert!(
            t.download(blake3::hash(&red).as_bytes()).is_some(),
            "an image in use was dropped"
        );
        assert_eq!(&*t.for_match(1)[&key], &red[..]);
    }
}
