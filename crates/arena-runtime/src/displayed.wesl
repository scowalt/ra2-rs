import bevy_render::color_operations::srgb_to_linear;

// How bright the background is, as displayed, where the blend is right.
const BACKGROUND: f32 = 0.7;

/// The original blends colors as they are displayed. The screen adds up linear light, where pale
/// glass before a dark crowd covers far too much. For greys, this is right over black and over
/// `BACKGROUND`, and a tenth off at most elsewhere. The result is premultiplied: glass adds its own
/// light apart from what it covers.
fn blended(shown: vec3<f32>, alpha: f32) -> vec4<f32> {
    let glass = srgb_to_linear(shown * alpha);
    let both = srgb_to_linear(shown * alpha + BACKGROUND * (1.0 - alpha));
    let through = (both - glass) / srgb_to_linear(vec3(BACKGROUND));
    return vec4(glass, saturate(1.0 - dot(through, vec3(1.0 / 3.0))));
}
