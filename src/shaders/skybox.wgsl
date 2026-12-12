struct VertexOutput {
    @builtin(position) pos: vec4f,
    @location(0) ndc: vec2f,
}

@group(0) @binding(0) var<uniform> world: World;
@group(0) @binding(2) var<uniform> atmos: Skybox;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    let pose = vec2f(f32(index / 2), f32(index % 2));

    var ret: VertexOutput;
    ret.pos = vec4f(pose * 4.0 - 1.0, 0.0, 1.0);
    ret.ndc = ret.pos.xy;
    return ret;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4f {
    let ray = camera_ray(in.ndc, world.ndc_to_local, world.local_to_world);
    return fs_sky(ray.origin, ray.dir, world.sun_dir);
}

// Rayleigh scatter
fn fs_sky(p_near: vec3f, dir_view: vec3f, dir_sun: vec3f) -> vec4f {
    let dist = spherical_intersect(p_near, dir_view, atmos.radius);
    let scatter = atmos_scatter(p_near, dir_view, dist, dir_sun, 8, 8, atmos);
    return clamp(vec4f(scatter.rgb, 1.0), vec4f(0), vec4f(1));
}
