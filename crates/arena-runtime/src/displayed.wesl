import bevy_render::color_operations::srgb_to_linear;

/// The original blends colors as they are displayed, but the screen blends linear light, where pale
/// glass before a dark crowd covers far too much. This is right over black and over white, and
/// close to it between them.
fn blended(shown: vec3<f32>, alpha: f32) -> vec4<f32> {
    let over_black = srgb_to_linear(shown * alpha);
    let over_white = srgb_to_linear(shown * alpha + 1.0 - alpha);
    let covered = 1.0 - dot(over_white - over_black, vec3(1.0 / 3.0));
    return vec4(over_black / max(covered, 0.0001), covered);
}
