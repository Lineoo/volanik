struct Runtime {
    ndc_to_local: mat4x4f,
    local_to_world: mat4x4f,
    prev_world_to_ndc: mat4x4f,
    jitter: vec2f,
    prev_jitter: vec2f,
    taa: f32,
    history_valid: f32,
    frame: f32,
}

@group(0) @binding(0) var<uniform> runtime: Runtime;
@group(0) @binding(1) var current_color: texture_2d<f32>;
@group(0) @binding(2) var current_dist: texture_2d<f32>;
@group(0) @binding(3) var history_color: texture_2d<f32>;

@vertex
fn vs_full(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let uv = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
}

fn fetch_color(tex: texture_2d<f32>, coord: vec2i) -> vec4f {
    let dims = vec2i(textureDimensions(tex));
    return textureLoad(tex, clamp(coord, vec2i(0), dims - 1), 0);
}

fn fetch_dist(tex: texture_2d<f32>, coord: vec2i) -> f32 {
    let dims = vec2i(textureDimensions(tex));
    return textureLoad(tex, clamp(coord, vec2i(0), dims - 1), 0).x;
}

fn bilinear_color(tex: texture_2d<f32>, p: vec2f) -> vec4f {
    let base = vec2i(floor(p - vec2f(0.5)));
    let f = fract(p - vec2f(0.5));
    return mix(
        mix(fetch_color(tex, base), fetch_color(tex, base + vec2i(1, 0)), f.x),
        mix(fetch_color(tex, base + vec2i(0, 1)), fetch_color(tex, base + vec2i(1, 1)), f.x),
        f.y,
    );
}

fn bilinear_dist(tex: texture_2d<f32>, p: vec2f) -> f32 {
    let base = vec2i(floor(p - vec2f(0.5)));
    let f = fract(p - vec2f(0.5));
    return mix(
        mix(fetch_dist(tex, base), fetch_dist(tex, base + vec2i(1, 0)), f.x),
        mix(fetch_dist(tex, base + vec2i(0, 1)), fetch_dist(tex, base + vec2i(1, 1)), f.x),
        f.y,
    );
}

@fragment
fn fs_taa(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let dims = vec2i(textureDimensions(current_color));
    let coord = vec2i(pos.xy);
    let cur = textureLoad(current_color, coord, 0);
    let cdist = textureLoad(current_dist, coord, 0).x;
    if runtime.taa <= 0.0 || runtime.history_valid < 0.5 {
        return cur;
    }

    let ndc = (pos.xy / vec2f(dims)) * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0);
    let wp = runtime.local_to_world * runtime.ndc_to_local
        * vec4f(ndc + runtime.jitter, cdist, 1.0);
    let clip = runtime.prev_world_to_ndc * wp;
    if clip.w <= 0.0 {
        return cur;
    }

    let ndc_prev = clip.xy / clip.w - runtime.prev_jitter;
    let uv_prev = vec2f(ndc_prev.x * 0.5 + 0.5, 0.5 - ndc_prev.y * 0.5);
    if any(uv_prev < vec2f(0.0)) || any(uv_prev > vec2f(1.0)) {
        return cur;
    }

    var low = cur;
    var high = cur;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let sample = fetch_color(current_color, coord + vec2i(x, y));
            low = min(low, sample);
            high = max(high, sample);
        }
    }
    let history = clamp(bilinear_color(history_color, uv_prev * vec2f(dims)), low, high);
    return mix(cur, history, runtime.taa);
}

// Composite //

@group(0) @binding(0) var<uniform> world: World;
@group(1) @binding(0) var cloud_color: texture_2d<f32>;
@group(1) @binding(1) var cloud_dist: texture_2d<f32>;
@group(1) @binding(2) var scene_depth: texture_depth_2d;

@fragment
fn fs_composite(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let scene_size = vec2f(textureDimensions(scene_depth));
    let cloud_size = vec2f(textureDimensions(cloud_color));
    let uv = pos.xy / scene_size;

    let cloud = bilinear_color(cloud_color, uv * cloud_size);
    let dist = bilinear_dist(cloud_dist, uv * cloud_size);
    let scene = textureLoad(scene_depth, vec2i(pos.xy), 0);
    if scene < 1.0 && dist > 0.9 && dist > scene {
        return vec4f(0.0);
    }

    return cloud;
}
