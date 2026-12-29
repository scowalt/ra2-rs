import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view_transmission_texture,
    pbr_types::{STANDARD_MATERIAL_FLAGS_ALPHA_MODE_RESERVED_BITS, STANDARD_MATERIAL_FLAGS_ALPHA_MODE_ADD},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, main_pass_post_lighting_processing},
};
import arena_runtime::robot_shadow::shaded;
import bevy_render::color_operations::{linear_to_srgb, srgb_to_linear};
import arena_runtime::displayed::blended;

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var light_map: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var light_map_sampler: sampler;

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

    pbr.material.base_color = blended(shaded(pbr, shown), color.a);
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
