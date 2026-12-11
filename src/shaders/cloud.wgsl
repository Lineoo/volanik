struct VertexOutput {
    @builtin(position) pos: vec4f,
    @location(0) ndc: vec2f,
}

struct Fragment {
    @location(0) color: vec4f,
    @builtin(frag_depth) depth: f32,
}

struct Clouds {
    @size(16) noise_scale: vec3f,
    @size(16) noise_offset: vec3f,
    density: f32,
    step: i32,
    dist: f32,
    scatter: f32,
    absorb: f32,
    ior: f32,
    light_step: i32,
    light_dist: f32,
    atmos_step: i32,
    edge: f32,
    random: f32,
    enabled: f32,
}

@group(0) @binding(0) var<uniform> world: World;
@group(0) @binding(1) var<uniform> clouds: Clouds;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    let pose = vec2f(f32(index / 2), f32(index % 2));

    var ret: VertexOutput;
    ret.pos = vec4f(pose * 4.0 - 1.0, 0.0, 1.0);
    ret.ndc = ret.pos.xy;
    return ret;
}

@fragment
fn fs_main(in: VertexOutput) -> Fragment {
    if clouds.enabled < 0.5 {
        return Fragment(vec4f(0), 1.0);
    }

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

    return fs_clouds(p_near, dir, dir_sun);
}

// Clouds //

fn fs_clouds(p: vec3f, dir: vec3f, dir_sun: vec3f) -> Fragment {
    let sun_phase = henyey_greenstein(dot(dir, dir_sun), clouds.ior);

    var color = vec3f();
    var dens = 0.0;
    var depth = 1.0;
    var hit = false;
    let s_low = spherical_intersect_bi(p, dir, 4000);
    let s_high = spherical_intersect_bi(p, dir, 10000);
    var s = max(select(s_high.x, s_low.y, s_low.x < 0.0), 0.0);
    if s > 300e3 { return Fragment(vec4f(0), 1.0); }
    let noum = f32(clouds.step * (clouds.step + 1) * (2 * clouds.step + 1)) / 6.0;
    let interval = mix(0.5, hash13(dir * 21.3 + fract(world.time * 10.0)), clouds.random);
    for (var i = 0; i < clouds.step; i++) {
        let ds = clouds.dist * f32((i + 1) * (i + 1)) / noum;
        let p_cloud = p + dir * (s + ds * interval);
        let density = cloud_density(p_cloud);
        if !hit && density > 0.0 {
            depth = clip_depth(p_cloud);
            hit = true;
        }

        var dens_sun = 0.0;
        var s_sun = clouds.light_dist / f32(clouds.light_step) * hash13(dir * 63.22);
        for (var j = 0; j < clouds.light_step; j++) {
            let p_sun = p_cloud + dir_sun * s_sun;
            let ds_sun = clouds.light_dist / f32(clouds.light_step);
            dens_sun += cloud_density(p_sun) * ds_sun;
            s_sun += ds_sun;
        }

        var dens_atmos = 0.0;
        let ds_atmos = spherical_intersect(p_cloud, dir_sun, atmos.radius) / f32(clouds.atmos_step);
        for (var j = 0; j < clouds.light_step; j++) {
            let p_atmos = p_cloud + dir_sun * ds_atmos * f32(j);
            dens_atmos += atmos_density(p_atmos) * ds_atmos;
        }

        let transmission = exp(-(clouds.absorb + clouds.scatter) * (dens + dens_sun));
        let trans_atmos = exp(-atmos.beta_ray * dens_atmos);

        let this_color = atmos.irradiation * trans_atmos * transmission * sun_phase
            * (clouds.scatter / (clouds.scatter + clouds.absorb))
            * (1.0 - exp(-(clouds.scatter + clouds.absorb) * density * ds));

        color += this_color;
        dens += density * ds;
        s += ds;
    }

    let transmission = exp(-(clouds.absorb + clouds.scatter) * dens);
    let a = 1 - transmission;
    return Fragment(vec4f(color, a), depth);
}

fn clip_depth(p: vec3f) -> f32 {
    let clip = world.local_to_ndc * world.world_to_local * vec4f(p, 1.0);
    return clamp(clip.z / clip.w, 0.0, 1.0);
}

// c: cos(t), g: IOR
fn henyey_greenstein(c: f32, g: f32) -> f32 {
    let g2 = g * g;
    return (1 - g2) / pow(1 + g2 - 2 * g * c, 1.5) / 4 / PI;
}

fn cloud_density(p: vec3f) -> f32 {
    let height = spherical_height(p);
    let mask = smoothstep(5000, 6000, height) * (1 - smoothstep(9000, 10000, height));
    if mask < 1e-3 { return 0.0; }
    let gate = 1 - clouds.density;
    let value = (fbm4_vnoise3((p + clouds.noise_offset) * clouds.noise_scale) * 0.5 + 0.5) * mask;
    // return step(gate, value);
    return smoothstep(gate - clouds.edge, gate + clouds.edge, value);
}
