//! Synthetic fixtures: no proprietary game assets needed for the default test suite.
use arena_core::{CollisionGeometry, Vec3};
use ra2_formats::{GmfDecoder, ModelDecoder};

fn int(out: &mut Vec<u8>, n: u32) {
    out.extend(n.to_le_bytes());
}
fn float(out: &mut Vec<u8>, n: f32) {
    out.extend(n.to_le_bytes());
}
fn string(out: &mut Vec<u8>, s: &str) {
    int(out, s.len() as u32 + 1);
    out.extend(s.bytes());
    out.push(0);
}
fn chunk(id: u32, flags: u32, data: Vec<u8>) -> Vec<u8> {
    let mut out = vec![];
    int(&mut out, id);
    int(&mut out, flags);
    int(&mut out, data.len() as u32);
    out.extend(data);
    out
}
fn tm(name: &str) -> Vec<u8> {
    let mut out = vec![];
    string(&mut out, name);
    for f in [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 2.0, 0.0, 3.0] {
        float(&mut out, f);
    }
    chunk(17, 2, out)
}
fn texture(file: &str, kind: u32, channel: u32) -> Vec<u8> {
    let mut out = vec![];
    for s in ["map", "Bitmap", file] {
        string(&mut out, s);
    }
    float(&mut out, 1.0);
    int(&mut out, kind);
    int(&mut out, 4);
    for f in [0.0, 0.0, 2.0, 3.0, 0.5, 0.0, 0.0, 0.0, 0.0] {
        float(&mut out, f);
    }
    int(&mut out, 1);
    float(&mut out, 0.0);
    for n in [0, 0, 0, channel, 0] {
        int(&mut out, n);
    }
    chunk(15, 4, out)
}
fn fixture() -> Vec<u8> {
    fixture_with(&[texture("fixture.bmp", 1, 1)], false, 1)
}
fn fixture_with(maps: &[Vec<u8>], colors: bool, transparency_type: u32) -> Vec<u8> {
    let mut out = b"GMI".to_vec();
    for n in [3, 1, 0, 15] {
        int(&mut out, n);
    }
    let mut scene = vec![];
    string(&mut scene, "fixture.max");
    for _ in 0..6 {
        int(&mut scene, 0);
    }
    out.extend(chunk(1, 2, scene));

    let mut textures = vec![];
    int(&mut textures, maps.len() as u32);
    textures.extend(maps.concat());
    let mut material = vec![];
    int(&mut material, 0);
    string(&mut material, "test");
    string(&mut material, "Standard");
    for n in [0x00969696, 0x00ffffff, 0x00e5e5e5] {
        int(&mut material, n);
    }
    // Shine, its strength, transparency and wire size.
    for f in [0.1, 0.65, 0.0, 0.0] {
        float(&mut material, f);
    }
    int(&mut material, 12);
    float(&mut material, 0.0);
    float(&mut material, 0.0);
    int(&mut material, 0);
    int(&mut material, transparency_type);
    int(&mut material, maps.len() as u32);
    material.extend(chunk(14, 2, textures));
    int(&mut material, 0);
    let mut materials = vec![];
    int(&mut materials, 1);
    materials.extend(chunk(8, 2, material));
    out.extend(chunk(7, 2, materials));

    let mut mesh = vec![];
    for n in [0, 3, 1, 3, if colors { 2 } else { 0 }, 0] {
        int(&mut mesh, n);
    }
    for f in [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0] {
        float(&mut mesh, f);
    }
    for n in [0, 1, 2, 0] {
        int(&mut mesh, n);
    }
    // A non-finite, unused W coordinate is present in shipped GMI files as well.
    for f in [0.0, 0.0, f32::NAN, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        float(&mut mesh, f);
    }
    for n in [0, 1, 2, 0] {
        int(&mut mesh, n);
    } // UV face + no additional channels
    if colors {
        for f in [1.0, 0.5, 0.0, 0.0, 0.0, 1.0] {
            float(&mut mesh, f);
        }
        for n in [1, 0, 0] {
            int(&mut mesh, n);
        }
    }
    for _ in 0..4 {
        for f in [0.0, 1.0, 0.0] {
            float(&mut mesh, f);
        }
    }
    int(&mut mesh, 1);
    let mut object = vec![];
    string(&mut object, "triangle");
    string(&mut object, "");
    object.push(0);
    object.extend(tm("triangle"));
    let mut mesh = chunk(16, 4, mesh);
    // Known exporter bug: declared record length is too short. Schema still ends exactly.
    let length = u32::from_le_bytes(mesh[8..12].try_into().unwrap());
    mesh[8..12].copy_from_slice(&(length - 7).to_le_bytes());
    object.extend(mesh);

    let mut attach = vec![];
    string(&mut attach, "Point01");
    attach.extend(tm("Point01"));
    string(&mut attach, "Type = Attach\nID = 1\nAttach = Axle_F\n");
    let mut body = vec![];
    string(&mut body, "triangle");
    for f in [2.0, 0.1, 0.8, 0.5] {
        float(&mut body, f);
    }
    int(&mut body, 0);
    int(&mut body, 1);
    string(&mut body, "(null)");
    body.extend([0, 0, 1]);
    string(&mut body, "(null)");
    body.extend(tm("triangle"));
    int(&mut body, 0);
    int(&mut body, 0);
    let mut bodies = vec![];
    int(&mut bodies, 1);
    bodies.extend(chunk(32, 4, body));
    let mut collection = vec![];
    string(&mut collection, "bodies");
    int(&mut collection, 0);
    int(&mut collection, 0);
    collection.extend(chunk(33, 2, bodies));
    let mut objects = vec![];
    int(&mut objects, 3);
    objects.extend(chunk(2, 4, object));
    objects.extend(chunk(21, 2, attach));
    objects.extend(chunk(31, 4, collection));
    out.extend(chunk(18, 2, objects));
    out
}

#[test]
fn binary_geometry_transforms_uv_materials_physics_and_attachments() {
    let imported = GmfDecoder.decode(&fixture()).unwrap();
    let model = imported.model;
    let object = &model.objects[0];
    assert!(!object.double_sided);
    assert_eq!(object.vertices[2], Vec3::new(0.0, 0.0, -1.0));
    assert_eq!(
        object.positions().next().unwrap(),
        Vec3::new(2.0, 0.0, -3.0)
    );
    assert_eq!(object.faces[0].uv, [[0.0, 1.0], [1.0, 1.0], [0.0, 0.0]]);
    assert_eq!(
        model.materials[&0]
            .texture
            .as_ref()
            .unwrap()
            .scale
            .to_array(),
        [2.0, 3.0]
    );
    assert_eq!(model.bodies[0].mass, 2.0);
    assert_eq!(model.bodies[0].geometry, CollisionGeometry::Convex);
    assert_eq!(model.attachments[0].properties["attach"], "Axle_F");
    assert!(
        imported
            .report
            .warnings
            .iter()
            .any(|w| w.contains("consumed"))
    );
}

#[test]
fn the_drum_has_a_reflection_beside_its_paint() {
    for (file, expected) in [
        ("drumshine.bmp", Some("drumshine.bmp")),
        ("(null)", None),
        ("", None),
    ] {
        let bytes = fixture_with(&[texture("ally.bmp", 1, 1), texture(file, 9, 1)], false, 1);
        let model = GmfDecoder.decode(&bytes).unwrap().model;
        let drum = &model.materials[&0];
        assert_eq!(drum.texture.as_ref().unwrap().file, "ally.bmp");
        assert_eq!(
            drum.reflection_texture.as_ref().map(|t| t.file.as_str()),
            expected
        );
        assert!(drum.self_illumination_texture.is_none());
    }
}

#[test]
fn a_self_illumination_map_is_kept_beside_the_diffuse_and_opacity_maps() {
    // The kinds, order, files and channels of "glass" in the original
    // Arenas/box/boxarena.gmf. Its ASCII twin names kind 5 MAP_SELFILLUM.
    let bytes = fixture_with(
        &[
            texture("glassgrid_darker.tga", 1, 1),
            texture("box_glassLM.bmp", 5, 2),
            texture("glassgrid_darker.tga", 6, 1),
        ],
        false,
        1,
    );
    let model = GmfDecoder.decode(&bytes).unwrap().model;
    let glass = &model.materials[&0];
    assert_eq!(glass.texture.as_ref().unwrap().file, "glassgrid_darker.tga");
    assert_eq!(
        glass.opacity_texture.as_ref().unwrap().file,
        "glassgrid_darker.tga"
    );
    let light = glass.self_illumination_texture.as_ref().unwrap();
    assert_eq!((light.file.as_str(), light.channel), ("box_glassLM.bmp", 2));
}

#[test]
fn a_mesh_can_turn_back_face_culling_off() {
    let mut bytes = fixture();
    let signature = [16u32.to_le_bytes(), 4u32.to_le_bytes()].concat();
    let mesh = bytes.windows(8).position(|w| w == signature).unwrap();
    // The flag closes the mesh record: 6 header words, 3 vertices, a face, 3 UVs, a UV face,
    // no extra channels, and 4 normals.
    let flag = mesh + 12 + 4 * (6 + 9 + 4 + 9 + 3 + 1 + 12);
    assert_eq!(bytes[flag..flag + 4], 1u32.to_le_bytes());
    bytes[flag] = 0;
    let model = GmfDecoder.decode(&bytes).unwrap().model;
    assert!(model.objects[0].double_sided);
}

#[test]
fn every_truncated_prefix_fails_without_panicking() {
    let bytes = fixture_with(&[texture("light.bmp", 5, 2)], true, 1);
    for end in 0..bytes.len() {
        assert!(
            GmfDecoder.decode(&bytes[..end]).is_err(),
            "Accepted prefix {end}"
        );
    }
}

/// The numbers that the original passed to Direct3D for the hazard covers of the Combat Arena.
fn assert_hazard_cover(material: &arena_core::Material) {
    let grey = 150.0 / 255.0;
    assert_eq!(material.ambient, [grey; 3]);
    let spot = material.highlight.unwrap();
    assert!((spot.color[0] - 0.5837).abs() < 0.0001, "{spot:?}");
    assert!((spot.power - 10.0).abs() < 0.0001, "{spot:?}");
}

#[test]
fn binary_transparency_type_distinguishes_beams_from_glass() {
    for kind in [1, 3] {
        let bytes = fixture_with(&[texture("fixture.bmp", 1, 1)], true, kind);
        let model = GmfDecoder.decode(&bytes).unwrap().model;
        assert_eq!(model.materials[&0].additive, kind == 3);
    }
}

#[test]
fn binary_light_maps_and_vertex_colors() {
    let decode = |map, colors| {
        let bytes = fixture_with(&[map], colors, 1);
        GmfDecoder.decode(&bytes).unwrap().model
    };
    let model = decode(texture("light.bmp", 5, 2), true);
    let map = model.materials[&0]
        .self_illumination_texture
        .as_ref()
        .unwrap();
    assert_eq!((map.file.as_str(), map.channel), ("light.bmp", 2));
    assert_eq!(map.scale.to_array(), [2.0, 3.0]);
    assert_hazard_cover(&model.materials[&0]);
    let colors = model.objects[0].colors.as_ref().unwrap();
    assert_eq!(colors.vertices, [[1.0, 0.5, 0.0], [0.0, 0.0, 1.0]]);
    assert_eq!(colors.faces, [[1, 0, 0]]);

    // The Octagon's crowd has the slot, but no file in it.
    for empty in ["", "(null)"] {
        let model = decode(texture(empty, 5, 1), false);
        assert!(model.materials[&0].self_illumination_texture.is_none());
        assert!(model.objects[0].colors.is_none());
    }
}

#[test]
fn ascii_light_maps_and_vertex_colors() {
    let decode = |file: &str| {
        let text = format!(
            "GMA
*GABRIEL_ASCIIEXPORT 3
*MATERIAL_LIST
{{
*MATERIAL
{{
*MATERIAL_REF_NO 0
*MATERIAL_AMBIENT 0x969696
*MATERIAL_SPECULAR 0xe5e5e5
*MATERIAL_SHINE 0.1
*MATERIAL_SHINESTRENGTH 0.65
*MATERIAL_XP_TYPE Additive
*TEXTURE_LIST
{{
*TEXTURE
{{
*BITMAP {file}
*MAP_SELFILLUM
*UVW_U_OFFSET 0.25
*UVW_V_OFFSET 0.5
*UVW_U_TILING 2.0
*UVW_V_TILING 3.0
*BITMAP_MAP_CHANNEL 2
}}
}}
}}
}}
*OBJECT_LIST
{{
*GEOMOBJECT
{{
*NODE_NAME floor
*MESH
{{
*MESH_NUMVERTEX 3
*MESH_VERTEX_LIST
{{
*MESH_VERTEX 0 0 0 0
*MESH_VERTEX 1 1 0 0
*MESH_VERTEX 2 0 0 1
}}
*MESH_FACE_LIST
{{
*MESH_FACE 0 A: 0 B: 1 C: 2 *MESH_MTLID 0
}}
*MESH_NORMALS
{{
*MESH_FACENORMAL 0 0 1 0
*MESH_VERTEXNORMAL 0 0 2.72271 0
*MESH_VERTEXNORMAL 1 0 0 -0.5
}}
*MESH_CVERTLIST
{{
*MESH_VERTCOL 0 1.0 0.5 0.0
*MESH_VERTCOL 1 0.0 0.0 1.0
}}
*MESH_CFACELIST
{{
*MESH_CFACE 0 1 0 0
}}
}}
}}
}}
"
        );
        GmfDecoder.decode(text.as_bytes()).unwrap().model
    };
    let model = decode("Floor Light Map.bmp");
    assert!(model.materials[&0].additive);
    let map = model.materials[&0]
        .self_illumination_texture
        .as_ref()
        .unwrap();
    assert_eq!((map.file.as_str(), map.channel), ("Floor Light Map.bmp", 2));
    assert_eq!(map.offset.to_array(), [0.25, 0.5]);
    assert_eq!(map.scale.to_array(), [2.0, 3.0]);
    assert_hazard_cover(&model.materials[&0]);
    assert_eq!(
        model.objects[0].faces[0].normals,
        [Vec3::Y * 2.72271, Vec3::Z * 0.5, Vec3::Y]
    );
    let colors = model.objects[0].colors.as_ref().unwrap();
    assert_eq!(colors.vertices, [[1.0, 0.5, 0.0], [0.0, 0.0, 1.0]]);
    assert_eq!(colors.faces, [[1, 0, 0]]);
    assert!(
        decode("(null)").materials[&0]
            .self_illumination_texture
            .is_none()
    );
}

#[test]
fn rejects_oversized_counts_and_nonfinite_positions() {
    let mut bytes = fixture();
    let signature = [16u32.to_le_bytes(), 4u32.to_le_bytes()].concat();
    let mesh = bytes.windows(8).position(|w| w == signature).unwrap();
    bytes[mesh + 16..mesh + 20].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(GmfDecoder.decode(&bytes).unwrap_err().contains("count"));
    let mut bytes = fixture();
    bytes[mesh + 36..mesh + 40].copy_from_slice(&f32::NAN.to_le_bytes());
    assert!(
        GmfDecoder
            .decode(&bytes)
            .unwrap_err()
            .contains("Non-finite")
    );
}

#[test]
fn rejects_unknown_record_and_unsupported_version() {
    let mut bytes = fixture();
    bytes[3..7].copy_from_slice(&4u32.to_le_bytes());
    assert!(GmfDecoder.decode(&bytes).is_err());
    let mut bytes = fixture();
    let marker = [18u32.to_le_bytes(), 2u32.to_le_bytes()].concat();
    let list = bytes.windows(8).position(|w| w == marker).unwrap();
    bytes[list + 16..list + 20].copy_from_slice(&999u32.to_le_bytes());
    assert!(
        GmfDecoder
            .decode(&bytes)
            .unwrap_err()
            .contains("Unsupported object record 999")
    );
}

#[test]
fn community_mesh_without_material_gets_a_plain_material() {
    let mut bytes = fixture();
    let signature = [16u32.to_le_bytes(), 4u32.to_le_bytes()].concat();
    let mesh = bytes.windows(8).position(|w| w == signature).unwrap();
    bytes[mesh + 32..mesh + 36].copy_from_slice(&0x00ff_ffffu32.to_le_bytes());
    let imported = GmfDecoder.decode(&bytes).unwrap();
    let object = &imported.model.objects[0];
    assert_eq!(object.material, 0x00ff_ffff);
    assert_eq!(imported.model.materials[&object.material].color, [0.5; 3]);
    assert!(imported.model.materials[&0].texture.is_some());
}

#[test]
fn community_body_collection_with_minus_one_disabled_pairs_decodes() {
    let mut bytes = fixture();
    let name = bytes.windows(7).position(|w| w == b"bodies\0").unwrap() + 7;
    for minus_one in [u32::MAX, 0x00ff_ffff] {
        bytes[name..name + 4].copy_from_slice(&minus_one.to_le_bytes());
        let imported = GmfDecoder.decode(&bytes).unwrap();
        assert_eq!(imported.model.bodies[0].mass, 2.0);
    }
}

#[test]
fn community_simulation_record_with_nan_settings_decodes() {
    let mut bytes = fixture();
    let marker = [18u32.to_le_bytes(), 2u32.to_le_bytes()].concat();
    let list = bytes.windows(8).position(|w| w == marker).unwrap();
    let mut simulation = vec![];
    string(&mut simulation, "Generic_M");
    simulation.extend([0xff; 20]);
    int(&mut simulation, 0);
    simulation.push(1);
    simulation.extend([0xff; 8]);
    simulation.push(1);
    simulation.extend([0xff; 8]);
    simulation.push(1);
    simulation.extend([0xff; 4]);
    int(&mut simulation, 0);
    let record = chunk(30, 2, simulation);
    let length = u32::from_le_bytes(bytes[list + 8..list + 12].try_into().unwrap());
    bytes[list + 8..list + 12].copy_from_slice(&(length + record.len() as u32).to_le_bytes());
    bytes[list + 12..list + 16].copy_from_slice(&4u32.to_le_bytes());
    bytes.extend(record);
    let imported = GmfDecoder.decode(&bytes).unwrap();
    assert!(imported.report.extensions.iter().any(|e| e.node_type == 30));
}

#[test]
fn community_materials_are_numbered_by_position_whatever_their_identifiers_say() {
    let bytes = fixture();
    let marker = [7u32.to_le_bytes(), 2u32.to_le_bytes()].concat();
    let list = bytes.windows(8).position(|w| w == marker).unwrap();
    let length = u32::from_le_bytes(bytes[list + 8..list + 12].try_into().unwrap()) as usize;
    let material = bytes[list + 16..list + 12 + length].to_vec();
    let mut unnamed = material.clone();
    let id = 12; // after the record header
    assert_eq!(unnamed[id..id + 4], 0u32.to_le_bytes());
    unnamed[id..id + 4].copy_from_slice(&7u32.to_le_bytes());
    let mut payload = vec![];
    int(&mut payload, 2);
    payload.extend(&unnamed);
    payload.extend(&material);
    let mut edited = bytes[..list].to_vec();
    edited.extend(chunk(7, 2, payload));
    edited.extend(&bytes[list + 12 + length..]);
    let materials = GmfDecoder.decode(&edited).unwrap().model.materials;
    assert_eq!(materials.keys().copied().collect::<Vec<_>>(), [0, 1]);
    assert!(materials.values().all(|m| m.texture.is_some()));
}

#[test]
fn community_body_collection_declaring_pairs_without_a_pair_record_decodes() {
    let mut bytes = fixture();
    let name = bytes.windows(7).position(|w| w == b"bodies\0").unwrap() + 7;
    bytes[name..name + 4].copy_from_slice(&1u32.to_le_bytes());
    let imported = GmfDecoder.decode(&bytes).unwrap();
    assert_eq!(imported.model.bodies[0].mass, 2.0);
    assert!(
        imported
            .report
            .warnings
            .iter()
            .any(|w| w.contains("no pair record"))
    );
}
