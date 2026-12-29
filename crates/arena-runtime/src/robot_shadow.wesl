import bevy_pbr::render::{
    clustered_forward::{
        get_clusterable_object_id, unpack_clusterable_object_index_ranges,
        view_fragment_cluster_index,
    },
    mesh_types::MESH_FLAGS_SHADOW_RECEIVER_BIT,
    mesh_view_bindings::{clustered_lights, view},
    mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT,
    pbr_types::PbrInput,
    shadows::fetch_point_shadow,
};

// Fit to floor colors with GraphicDetail at 1 and 2 in Bridge of Doom.
const SHADOW_GREY: f32 = 38.0 / 255.0;
const SHADOW_OPACITY: f32 = 0.3;
// The original draws no shadow where the light comes in flatter than this (4ee906).
const GRAZING: f32 = 0.3;

fn shaded(pbr: PbrInput, shown: vec3<f32>) -> vec3<f32> {
    if (pbr.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) == 0u {
        return shown;
    }
    let position = pbr.world_position;
    let xy = pbr.frag_coord.xy;
    let near = unpack_clusterable_object_index_ranges(view_fragment_cluster_index(
        xy, (view.view_from_world * position).z, pbr.is_orthographic,
    ));
    for (var i = near.first_point_light_index_offset; i < near.first_spot_light_index_offset; i++) {
        let id = get_clusterable_object_id(i);
        let light = &clustered_lights.data[id];
        let to_light = (*light).position_radius.xyz - position.xyz;
        if ((*light).flags & POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u
            && dot(pbr.world_normal, normalize(to_light)) > GRAZING {
            let lit = fetch_point_shadow(id, position, pbr.world_normal, xy);
            // The original projects solid triangles (4eec50).
            let opacity = select(0.0, SHADOW_OPACITY, lit <= 0.5);
            return mix(shown, vec3(SHADOW_GREY), opacity);
        }
    }
    return shown;
}
