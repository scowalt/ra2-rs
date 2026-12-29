import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::{lights, view, view_transmission_texture},
    pbr_types::{STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS, STANDARD_MATERIAL_FLAGS_ALPHA_MODE_ADD},
    mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, main_pass_post_lighting_processing},
    shadows::fetch_directional_shadow,
};
import bevy_render::color_operations::{linear_to_srgb, srgb_to_linear};
import arena_runtime::displayed::blended;

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var light_map: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var light_map_sampler: sampler;

// What a robot's shadow leaves of the brightness in the original.
const SHADOW: f32 = 0.85;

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
    for (var i = 0u; i < lights.n_directional_lights; i++) {
        let light = &lights.directional_lights[i];
        // Only `robot_shadow` has no color. The sun's shadow map also holds the walls.
        if all((*light).color.rgb == vec3(0.0))
            && ((*light).flags & DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u
            && dot(pbr.world_normal, (*light).direction_to_light) > 0.0 {
            let lit = fetch_directional_shadow(
                i,
                in.world_position,
                pbr.world_normal,
                dot(to_view_z, in.world_position),
                in.position.xy,
            );
            shown *= mix(SHADOW, 1.0, lit);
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
