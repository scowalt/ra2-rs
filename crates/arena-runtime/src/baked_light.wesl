import bevy_pbr::render::{
    clustered_forward::{
        get_clusterable_object_id, unpack_clusterable_object_index_ranges,
        view_fragment_cluster_index,
    },
    forward_io::{VertexOutput, FragmentOutput},
    mesh_types::MESH_FLAGS_SHADOW_RECEIVER_BIT,
    mesh_view_bindings::{clustered_lights, view, view_transmission_texture},
    mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT,
    pbr_types::{STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS, STANDARD_MATERIAL_FLAGS_ALPHA_MODE_ADD},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, main_pass_post_lighting_processing},
    shadows::fetch_point_shadow,
};
import bevy_render::color_operations::{linear_to_srgb, srgb_to_linear};
import arena_runtime::displayed::blended;

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var light_map: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var light_map_sampler: sampler;

// The original blends 30% ambient grey over the floor in display space.
const AMBIENT: f32 = 38.0 / 255.0;
// The original draws no shadow where the light comes in flatter than this (4ee906).
const GRAZING: f32 = 0.3;

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var plain = in;
    @if(VERTEX_COLORS)
    plain.color = vec4(1.0);
    var pbr = pbr_input_from_standard_material(plain, is_front);
    let color = alpha_discard(
        pbr.material.flags,
        pbr.material.alpha_cutoff,
        pbr.material.base_color,
    );

    // The original multiplies colors as they are displayed.
    var shown = linear_to_srgb(color.rgb);
    @if(VERTEX_COLORS)
    shown *= in.color.rgb;
    @if(VERTEX_UVS_B)
    shown *= linear_to_srgb(textureSample(light_map, light_map_sampler, in.uv_b).rgb);

    let to_view_z = vec4(
        view.view_from_world[0].z,
        view.view_from_world[1].z,
        view.view_from_world[2].z,
        view.view_from_world[3].z,
    );
    let near = unpack_clusterable_object_index_ranges(view_fragment_cluster_index(
        in.position.xy,
        dot(to_view_z, in.world_position),
        pbr.is_orthographic,
    ));
    for (var i = near.first_point_light_index_offset; i < near.first_spot_light_index_offset; i++) {
        let id = get_clusterable_object_id(i);
        let light = &clustered_lights.data[id];
        let to_light = (*light).position_radius.xyz - in.world_position.xyz;
        // Only `robot_shadow` has no color. The shadow maps of other lights also hold the walls.
        if (pbr.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u
            && all((*light).color_inverse_square_range.rgb == vec3(0.0))
            && ((*light).flags & POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u
            && dot(pbr.world_normal, normalize(to_light)) > GRAZING {
            let lit = fetch_point_shadow(id, in.world_position, pbr.world_normal, in.position.xy);
            shown = mix(shown, vec3(AMBIENT), 0.3 * (1.0 - lit));
        }
    }

    pbr.material.base_color = blended(shown, color.a);
    @if(VIEW_TRANSMISSION_TEXTURE) {
        let mode = pbr.material.flags & STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS;
        if mode == STANDARD_MATERIAL_FLAGS_ALPHA_MODE_ADD {
            // Bevy adds linear light. Supply the difference that adds the displayed colors instead.
            let behind = textureLoad(view_transmission_texture, vec2<i32>(in.position.xy), 0).rgb;
            let sum = saturate(linear_to_srgb(behind) + shown * color.a);
            pbr.material.base_color = vec4(srgb_to_linear(sum) - behind, 1.0);
        }
    }
    var out: FragmentOutput;
    out.color = main_pass_post_lighting_processing(pbr, pbr.material.base_color);
    return out;
}
