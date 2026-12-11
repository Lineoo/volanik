struct VertexInput {
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv: vec2f,
}

struct VertexOutput {
    @builtin(position) clip: vec4f,
    @location(0) normal: vec3f,
    @location(1) uv: vec2f,
}

@group(0) @binding(0) var<uniform> world: World;
@group(1) @binding(0) var concrete: texture_2d<f32>;
@group(1) @binding(1) var concrete_sampler: sampler;

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.clip = world.local_to_ndc * world.world_to_local * vec4f(in.position, 1.0);
    out.normal = in.normal;
    out.uv = in.uv;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4f {
    const DAY_CYCLE = 24 * 60 * 60;

    let normal = normalize(in.normal);
    let albedo = textureSample(concrete, concrete_sampler, in.uv).rgb;

    let rad_sun = world.time / DAY_CYCLE * TAU;
    let sun = vec3f(cos(rad_sun), 0, sin(rad_sun));
    let sun_color = mix(
        vec3f(1.0, 0.55, 0.30),
        vec3f(1.0, 0.95, 0.85),
        smoothstep(0.0, 0.5, sun.z)
    );
    let ambient = mix(
        vec3f(0.16, 0.18, 0.21),
        vec3f(0.38, 0.44, 0.53),
        normal.z * 0.5 + 0.5
    );

    let diffuse = max(dot(normal, sun), 0.0);
    let color = albedo * (ambient + sun_color * diffuse * 1.5);

    return vec4f(color, 1.0);
}
