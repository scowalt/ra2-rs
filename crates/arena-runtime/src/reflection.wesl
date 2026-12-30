import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, apply_pbr_lighting, main_pass_post_lighting_processing},
    pbr_types::STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT,
};
import bevy_render::color_operations::{linear_to_srgb, srgb_to_linear};

@group(constants::MATERIAL_BIND_GROUP) @binding(101) var reflection: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var reflection_sampler: sampler;

fn shine(normal: vec3<f32>, flags: u32) -> vec3<f32> {
    // Direct3D generates coordinates at the vertices (5b27de). The original sets the
    // centering matrix on stage zero only (5b27a9), so after diffuse the map repeats
    // twice across a round drum. Keep the interpolated normal's length.
    let xy = (view.view_from_world * vec4(normal, 0.0)).xy;
    let first = (flags & STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT) == 0u;
    let uv = select(xy, vec2(0.5) + xy * vec2(0.5, -0.5), first);
    return linear_to_srgb(textureSample(reflection, reflection_sampler, uv).rgb);
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr = pbr_input_from_standard_material(in, is_front);
    pbr.material.base_color = alpha_discard(
        pbr.material.flags,
        pbr.material.alpha_cutoff,
        pbr.material.base_color,
    );
    let lit = apply_pbr_lighting(pbr);
    let shown = linear_to_srgb(lit.rgb) + shine(in.world_normal, pbr.material.flags);
    var out: FragmentOutput;
    out.color = main_pass_post_lighting_processing(pbr, vec4(srgb_to_linear(saturate(shown)), lit.a));
    return out;
}
