import bevy_pbr::render::{
    forward_io::{Vertex, VertexOutput, FragmentOutput, decompress_vertex},
    mesh_functions::{get_world_from_local, mesh_position_local_to_world, mesh_normal_local_to_world},
    view_transformations::position_world_to_clip,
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

struct Lighting {
    diffuse: vec3<f32>,
    highlight: vec3<f32>,
};

fn lamps_at(point: vec3<f32>, normal: vec3<f32>) -> Lighting {
    // The original turns off Direct3D's local viewer (58f39f): a highlight takes the camera's own
    // direction at every point.
    let to_viewer = view.world_from_view[2].xyz;
    var light = scene.finish.ambient;
    var highlight = vec3(0.0);
    for (var i = 0u; i < scene.count; i++) {
        let lamp = &scene.lamps[i];
        let to_lamp = (*lamp).position - point;
        let distance = max(length(to_lamp), 0.0001);
        let fade = dot((*lamp).fade, vec3(1.0, distance, distance * distance));
        let facing = min(dot(normal, to_lamp / distance), 1.0);
        if facing > 0.0 {
            light += scene.color * (*lamp).light * facing / fade;
            let halfway = clamp(dot(normal, normalize(to_lamp / distance + to_viewer)), 0.0, 1.0);
            highlight += (*lamp).glare * scene.finish.highlight
                * pow(halfway, scene.finish.power) / fade;
        }
    }

    return Lighting(min(light, vec3(1.0)), highlight);
}

@if(CORNER_LIGHT) {
// King B's hub has unit normals at the center and longer ones at the rim.
// Direct3D cuts the light off at white at each corner, before interpolation.
struct LitVertex {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(6) @interpolate(flat) instance_index: u32,
    @location(8) diffuse: vec4<f32>,
    @location(9) highlight: vec3<f32>,
};

@vertex
fn vertex(input: Vertex, @location(8) corner: vec2<f32>) -> LitVertex {
    let index = input.instance_index;
    let v = decompress_vertex(input, index);
    let point = mesh_position_local_to_world(get_world_from_local(index), vec4(v.position, 1.0));
    let normal = mesh_normal_local_to_world(v.normal, index);
    let lit = lamps_at(point.xyz, normal * corner.x);
    return LitVertex(position_world_to_clip(point.xyz), point, normal, v.uv, index,
                     vec4(lit.diffuse, corner.y), min(lit.highlight, vec3(1.0)));
}
}

@fragment
fn fragment(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
    @if(CORNER_LIGHT) @location(8) diffuse: vec4<f32>,
    @if(CORNER_LIGHT) @location(9) highlight: vec3<f32>,
) -> FragmentOutput {
    var pbr = pbr_input_from_standard_material(in, is_front);
    let color = alpha_discard(
        pbr.material.flags,
        pbr.material.alpha_cutoff,
        pbr.material.base_color,
    );

    @if(CORNER_LIGHT)
    var lit = Lighting(diffuse.rgb, highlight);
    @if(CORNER_LIGHT)
    if diffuse.a == 0.0 {
        lit = lamps_at(in.world_position.xyz, pbr.N);
    }
    @if(!CORNER_LIGHT)
    let lit = lamps_at(in.world_position.xyz, pbr.N);
    var surface = linear_to_srgb(color.rgb) * lit.diffuse + lit.highlight;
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
