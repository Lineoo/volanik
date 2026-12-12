struct VertexInput {
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv: vec2f,
}

struct VertexOutput {
    @builtin(position) clip: vec4f,
    @location(0) normal: vec3f,
    @location(1) uv: vec2f,
    @location(2) world: vec3f,
}

@group(0) @binding(0) var<uniform> world: World;
@group(0) @binding(2) var<uniform> atmos: Skybox;
@group(1) @binding(0) var concrete: texture_2d<f32>;
@group(1) @binding(1) var concrete_sampler: sampler;

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.clip = world.local_to_ndc * world.world_to_local * vec4f(in.position, 1.0);
    out.normal = in.normal;
    out.uv = in.uv;
    out.world = in.position;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4f {
    let normal = normalize(in.normal);
    let albedo = textureSample(concrete, concrete_sampler, in.uv).rgb;

    let sun = world.sun_dir;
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
    var color = albedo * (ambient + sun_color * diffuse * 1.5);

    let delta = in.world - world.camera;
    let distance = length(delta);
    let dir_view = delta / max(distance, 1e-3);
    color = atmos_aerial(color, world.camera, dir_view, distance, world.sun_dir, atmos, 4, 2);

    return vec4f(color, 1.0);
}
