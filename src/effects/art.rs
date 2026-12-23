//! One atlas built at run time from the player's own `Arenas/particles` and `Arenas/decals`.
use crate::editor::catalog::Catalog;
use bevy::{
    asset::RenderAssetUsages,
    math::Rect,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sprite {
    Spark,
    Metal,
    NutBolt,
    MetalPlate,
    MetalSlice,
    Rubber,
    RubberSlice,
    Smoke,
    Smoke2,
    Smoke3,
    Batter1,
    Batter2,
    SingleSlash,
    DoubleSlash,
    Pierce1,
    Pierce2,
    Fire,
}
/// In enum order, so a sprite's discriminant is its atlas cell.
const FILES: [&str; 17] = [
    "particles/spark",
    "particles/metal",
    "particles/metal_nutbolt",
    "particles/metalplate",
    "particles/metalslice",
    "particles/rubber",
    "particles/rubberslice",
    "particles/smoke",
    "particles/smoke2",
    "particles/smoke3",
    "decals/batter01",
    "decals/batter02",
    "decals/single_slash",
    "decals/double_slash",
    "decals/pierce01",
    "decals/pierce02",
    "decals/fire",
];
const CELL: usize = 32;
const COLUMNS: usize = 5;
const ROWS: usize = FILES.len().div_ceil(COLUMNS);

impl Sprite {
    /// UV rectangle, inset half a texel so filtering never reaches a neighbour.
    pub fn uv(self) -> Rect {
        let cell = self as usize;
        let min = Vec2::new((cell % COLUMNS) as f32, (cell / COLUMNS) as f32) * CELL as f32;
        let size = Vec2::new((COLUMNS * CELL) as f32, (ROWS * CELL) as f32);
        Rect {
            min: (min + 0.5) / size,
            max: (min + CELL as f32 - 0.5) / size,
        }
    }
}

/// Stands in for a file the installed game lacks.
fn dot(x: usize, y: usize) -> [u8; 4] {
    let centre = (CELL as f32 - 1.) * 0.5;
    let d = Vec2::new(x as f32 - centre, y as f32 - centre).length() / centre;
    [170, 170, 170, ((1. - d).clamp(0., 1.) * 255.) as u8]
}

pub(super) fn atlas(catalog: &Catalog) -> Image {
    let width = COLUMNS * CELL;
    let mut data = vec![0; width * ROWS * CELL * 4];
    for (cell, file) in FILES.iter().enumerate() {
        let key = format!("arenas/{file}.tga");
        let pixels = catalog
            .index
            .get(&key)
            .ok_or_else(|| "not installed".to_string())
            .and_then(|path| std::fs::read(path).map_err(|e| e.to_string()))
            .and_then(|bytes| crate::legacy_ui::assets::decode_image(&bytes, "tga"))
            .inspect_err(|error| warn!("Effect art {key}: {error}"))
            .ok();
        for y in 0..CELL {
            for x in 0..CELL {
                let texel = pixels.as_ref().map_or_else(
                    || dot(x, y),
                    |p| {
                        let at = 4 * (y * p.height / CELL * p.width + x * p.width / CELL);
                        [p.rgba[at], p.rgba[at + 1], p.rgba[at + 2], p.rgba[at + 3]]
                    },
                );
                let at = 4 * ((cell / COLUMNS * CELL + y) * width + cell % COLUMNS * CELL + x);
                data[at..at + 4].copy_from_slice(&texel);
            }
        }
    }
    Image::new(
        Extent3d {
            width: width as u32,
            height: (ROWS * CELL) as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_sprite_has_its_own_cell_and_a_missing_file_draws_a_dot() {
        let image = atlas(&Catalog::default());
        let data = image.data.unwrap();
        let size = Vec2::new(
            image.texture_descriptor.size.width as f32,
            image.texture_descriptor.size.height as f32,
        );
        let last = Sprite::Fire.uv();
        assert!(last.max.x <= 1. && last.max.y <= 1.);
        assert_eq!(Sprite::Fire as usize, FILES.len() - 1);
        assert!(Sprite::Spark.uv().max.x < Sprite::Metal.uv().min.x);
        let centre = (last.center() * size).as_uvec2();
        let at = 4 * (centre.y * size.x as u32 + centre.x) as usize;
        assert!(data[at + 3] > 200, "fallback dot is opaque in the middle");
        let corner = (last.min * size).as_uvec2();
        assert_eq!(
            data[4 * (corner.y * size.x as u32 + corner.x) as usize + 3],
            0
        );
    }
}
