struct Terrain {
    view_projection: mat4x4f,
    camera_radius: vec4f,
    center: vec4f,
    sun_amplitude: vec4f,
}

@group(0) @binding(0) var<uniform> terrain: Terrain;
@group(0) @binding(2) var<uniform> atmos: Skybox;

struct VertexInput {
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
}

struct VertexOutput {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f,
    @location(1) normal: vec3f,
}

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.clip = terrain.view_projection * vec4f(in.position, 1.0);
    out.world = in.position;
    out.normal = in.normal;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4f {
    let center = terrain.center.xyz;
    let radius = terrain.camera_radius.w;
    let amplitude = max(terrain.sun_amplitude.w, 1.0);

    let dir = normalize(in.world - center);
    let normal = normalize(in.normal);
    let height = length(in.world - center) - radius;
    let relative = clamp((height + amplitude) / (2.0 * amplitude), 0.0, 1.0);
    let slope = 1.0 - dot(normal, dir);

    let detail = vnoise3(in.world * 0.025);
    let broad = vnoise3(in.world * 0.0017 + vec3f(31.0));
    let grass = mix(vec3f(0.035, 0.075, 0.030), vec3f(0.11, 0.18, 0.06), detail);
    let rock = mix(vec3f(0.12, 0.11, 0.10), vec3f(0.28, 0.25, 0.22), detail);
    let snow = vec3f(0.82, 0.87, 0.92);
    let sand = vec3f(0.33, 0.31, 0.22);

    var albedo = mix(grass, rock, smoothstep(0.10, 0.40, slope));
    albedo = mix(albedo, sand, (1.0 - smoothstep(0.34, 0.46, relative)) * 0.5);

    let snow_line = 0.72 + broad * 0.10;
    let snow_mask = smoothstep(snow_line, snow_line + 0.16, relative)
        * (1.0 - smoothstep(0.16, 0.48, slope));
    albedo = mix(albedo, snow, snow_mask);

    let sun = normalize(terrain.sun_amplitude.xyz + vec3f(0.0, 0.10, 0.55));
    let sun_color = mix(
        vec3f(1.0, 0.52, 0.24),
        vec3f(1.0, 0.94, 0.84),
        smoothstep(0.0, 0.45, sun.z)
    );
    let diffuse = max(dot(normal, sun), 0.0);
    let ambient = mix(
        vec3f(0.07, 0.10, 0.14),
        vec3f(0.27, 0.38, 0.52),
        normal.z * 0.5 + 0.5
    );

    var color = albedo * (ambient + sun_color * diffuse * 1.7);
    color += albedo * 0.06;

    let distance = length(in.world - terrain.camera_radius.xyz);
    let altitude = max(length(terrain.camera_radius.xyz - center) - radius, 0.0);
    let fog_density = 0.0000025 * exp(-altitude / 20000.0) + 0.00000002;
    let fog = (1.0 - exp(-distance * fog_density))
        * (0.75 + 0.25 * smoothstep(-0.2, 0.6, dir.z));
    let fog_color = mix(vec3f(0.42, 0.49, 0.58), vec3f(0.66, 0.76, 0.86), sun.z);
    color = mix(color, fog_color, clamp(fog, 0.0, 1.0));

    return vec4f(clamp(color, vec3f(0.0), vec3f(1.0)), 1.0);
}
