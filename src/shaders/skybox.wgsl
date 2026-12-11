struct VertexOutput {
    @builtin(position) pos: vec4f,
    @location(0) ndc: vec2f,
}

@group(0) @binding(0) var<uniform> world: World;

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
    const DAY_CYCLE = 24 * 60 * 60;

    let rot_world = mat3x3f(
        world.local_to_world[0].xyz,
        world.local_to_world[1].xyz,
        world.local_to_world[2].xyz
    );

    let pv_far = world.ndc_to_local * vec4f(in.ndc, 1.0, 1.0);
    let pv_near = world.ndc_to_local * vec4f(in.ndc, 0.0, 1.0);
    let pw_far = pv_far / pv_far.w;
    let pw_near = pv_near / pv_near.w;
    let p_near = (world.local_to_world * pw_near).xyz;
    let dir = normalize((rot_world * (pw_far - pw_near).xyz));

    let rad_sun = world.time / DAY_CYCLE * TAU;
    let dir_sun = vec3f(cos(rad_sun), 0, sin(rad_sun));

    return fs_sky(p_near, dir, dir_sun);
}

// Rayleigh scatter
fn fs_sky(p_near: vec3f, dir_view: vec3f, dir_sun: vec3f) -> vec4f {
    const MARCHING_STEPS = 8;
    const LIGHT_STEPS = 8;

    var total_rayleigh = vec3f();
    let dir_cos = dot(dir_view, dir_sun);
    let phase_r = 3.0 / (16.0 * PI) * (1 + dir_cos * dir_cos);

    var od_view = 0.0;
    let ds_view = spherical_intersect(p_near, dir_view, atmos.radius) / MARCHING_STEPS;
    for (var i = 0; i < MARCHING_STEPS; i++) {
        let p_view = p_near + dir_view * ds_view * f32(i);
        od_view += atmos_density(p_view) * ds_view;

        var od_sun = 0.0;
        let ds_sun = spherical_intersect(p_view, dir_sun, atmos.radius) / LIGHT_STEPS;
        for (var j = 0; j < LIGHT_STEPS; j++) {
            let p_sun = p_view + dir_sun * ds_sun * f32(j);
            od_sun += atmos_density(p_sun) * ds_sun;
        }

        let scatter = atmos.beta_ray * phase_r * atmos_density(p_view);
        let transmission = exp(-atmos.beta_ray * (od_view + od_sun));
        total_rayleigh += transmission * atmos.irradiation * scatter * ds_view;
    }

    return clamp(vec4f(total_rayleigh, 1.0), vec4f(0), vec4f(1));
}
