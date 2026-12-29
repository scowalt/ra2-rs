import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::{view, view_transmission_texture},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, main_pass_post_lighting_processing},
};
import bevy_render::color_operations::linear_to_srgb;
import arena_runtime::displayed::{blended, blended_over};
import arena_runtime::reflection::shine;
import arena_runtime::robot_shadow::shaded;

struct Lamp {
    position: vec3<f32>,
    light: vec3<f32>,
    glare: vec3<f32>,
    fade: vec3<f32>,
};

struct Finish {
    ambient: vec3<f32>,
    highlight: vec3<f32>,
    power: f32,
};

struct Lamps {
    lamps: array<Lamp, 8>,
    finish: Finish,
    color: vec3<f32>,
    count: u32,
    has_reflection: u32,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> scene: Lamps;

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr = pbr_input_from_standard_material(in, is_front);
    let color = alpha_discard(
        pbr.material.flags,
        pbr.material.alpha_cutoff,
        pbr.material.base_color,
    );

    // The original turns off Direct3D's local viewer (58f39f): a highlight takes the camera's own
    // direction at every point.
    let to_viewer = view.world_from_view[2].xyz;
    var light = scene.finish.ambient;
    var highlight = vec3(0.0);
    for (var i = 0u; i < scene.count; i++) {
        let lamp = &scene.lamps[i];
        let to_lamp = (*lamp).position - in.world_position.xyz;
        let distance = max(length(to_lamp), 0.0001);
        let fade = dot((*lamp).fade, vec3(1.0, distance, distance * distance));
        let facing = dot(pbr.N, to_lamp / distance);
        if facing > 0.0 {
            light += scene.color * (*lamp).light * facing / fade;
            let halfway = max(dot(pbr.N, normalize(to_lamp / distance + to_viewer)), 0.0);
            highlight += (*lamp).glare * scene.finish.highlight
                * pow(halfway, scene.finish.power) / fade;
        }
    }

    var surface = linear_to_srgb(color.rgb) * min(light, vec3(1.0)) + highlight;
    if scene.has_reflection != 0u {
        surface += shine(in.world_normal, pbr.material.flags);
    }
    let shown = shaded(pbr, min(surface, vec3(1.0)));
    pbr.material.base_color = blended(shown, color.a);
    @if(VIEW_TRANSMISSION_TEXTURE)
    if pbr.material.specular_transmission > 0.0 {
        let behind = textureLoad(view_transmission_texture, vec2<i32>(in.position.xy), 0).rgb;
        pbr.material.base_color = blended_over(shown, color.a, behind);
    }
    var out: FragmentOutput;
    out.color = main_pass_post_lighting_processing(pbr, pbr.material.base_color);
    return out;
}
