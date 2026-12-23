struct VertexOutput {
    @builtin(position) pos: vec4f,
    @location(0) ndc: vec2f,
}

struct Fragment {
    @location(0) color: vec4f,
    @location(1) dist: f32,
}

struct Runtime {
    ndc_to_local: mat4x4f,
    local_to_world: mat4x4f,
    prev_world_to_ndc: mat4x4f,
    jitter: vec2f,
    prev_jitter: vec2f,
    taa: f32,
    history_valid: f32,
}

@group(0) @binding(0) var<uniform> world: World;
@group(0) @binding(1) var<uniform> clouds: Clouds;
@group(0) @binding(2) var<uniform> atmos: Skybox;
@group(1) @binding(0) var<uniform> runtime: Runtime;
@group(2) @binding(0) var noise_texture: texture_3d<f32>;
@group(2) @binding(1) var noise_sampler: sampler;

// Noise texture coordinate scale.
const NOISE_PERIOD: f32 = 8.0;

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
        return Fragment(vec4f(0), 0.0);
    }

    let ray = camera_ray(in.ndc + runtime.jitter, world.ndc_to_local, world.local_to_world);
    return fs_clouds(ray.origin, ray.dir, world.sun_dir);
}

// Clouds //

fn fs_clouds(p: vec3f, dir: vec3f, dir_sun: vec3f) -> Fragment {
    let cos_sun = dot(dir, dir_sun);

    var color = vec3f();
    var dens = 0.0;
    var hit_dist = 1e9;
    let s_low = spherical_intersect_bi(p, dir, 3e3);
    let s_high = spherical_intersect_bi(p, dir, 80e3);
    let s_nearest = max(select(s_high.x, s_low.y, s_low.x < 0.0), 0.0);
    let s_farthest = max(select(s_high.y, s_low.x, s_low.x > 0.0), 0.0);
    var s = s_nearest;
    let st = min(s_farthest, clouds.dist);
    if s > 300e3 { return Fragment(vec4f(0), 0.0); }
    let noum = f32(clouds.step * (clouds.step + 1) * (2 * clouds.step + 1)) / 6.0;
    let interval = mix(0.5, hash13(dir * 213.7 + fract(world.time * 62.1)), clouds.random);

    var phases: array<f32, 4>;
    for (var k = 0; k < 4; k++) {
        phases[k] = cloud_phase(cos_sun, exp2(-f32(k)));
    }

    for (var i = 0; i < clouds.step; i++) {
        let ds = st * f32((i + 1) * (i + 1)) / noum;
        let p_cloud = p + dir * (s + ds * interval);
        let density = cloud_density(p_cloud);
        if density <= 0.0 {
            s += ds;
            continue;
        }

        var dens_sun = 0.0;
        var s_sun = clouds.light_dist / f32(clouds.light_step) * hash13(dir * 632.2 + fract(world.time * 41.7));
        for (var j = 0; j < clouds.light_step; j++) {
            let p_sun = p_cloud + dir_sun * s_sun;
            let ds_sun = clouds.light_dist / f32(clouds.light_step);
            dens_sun += cloud_density(p_sun) * ds_sun;
            s_sun += ds_sun;
        }

        var dens_atmos = 0.0;
        let ds_atmos = spherical_intersect(p_cloud, dir_sun, atmos.radius) / f32(clouds.atmos_step);
        for (var j = 0; j < clouds.atmos_step; j++) {
            let p_atmos = p_cloud + dir_sun * ds_atmos * f32(j);
            dens_atmos += atmos_density(p_atmos, atmos) * ds_atmos;
        }

        let sun = atmos.irradiation * exp(-atmos.beta_ray * dens_atmos);
        let occl = fma(-clouds.sigma, dens, -clouds.sigma * dens_sun);

        // Sub-octave scattering orders: each order sees a fraction of the
        // extinction, a flatter phase lobe and a reduced light optical depth.
        var weight = 1.0;
        var a = 1.0;
        for (var k = 0; k < 4; k++) {
            let tram = exp(-clouds.sigma * a * density * ds);
            let trans = exp(occl * a);
            let lamp = (1.0 - tram) * trans * clouds.albedo * weight;
            color += sun * phases[k] * lamp;
            weight *= a;
            a *= clouds.atten;
            if (k + 1 >= clouds.octave) { break; }
        }

        dens += density * ds;
        s += ds;

        // TODO use scene depth texture for real depth
        hit_dist = s;
    }

    // return Fragment(vec4f(dens * 1e-3, 0.5, 0.5, 1.0), 0.0);
    // return Fragment(vec4f(color, 1.0), 0.0);

    let transmission = exp(-clouds.sigma * dens);
    let a = 1 - transmission;

    // let air = atmos_scatter(p, dir, s, dir_sun, 4, 2, atmos);
    // let transmittance = exp(-atmos.beta_ray * air.a * atmos.fog);
    // color = mix(air.rgb * atmos.fog, color, transmittance);

    // let air = atmos_scatter(p, dir, s, dir_sun, 4, 2, atmos);
    // let transmittance = exp(-atmos.beta_ray * air.a * atmos.fog);
    // color = color * transmittance + air.rgb * atmos.fog * a;

    let hit = world.local_to_ndc * world.world_to_local * vec4f(p + dir * hit_dist, 1.0);
    return Fragment(vec4f(color, a), hit.z / hit.w);
}

fn henyey_greenstein(c: f32, g: f32) -> f32 {
    let r = fma(-2.0 * g, c, fma(g, g, 1.0));
    return (1.0 - g * g) / (4.0 * PI * r * sqrt(r));
}

// Two Henyey-Greenstein lobes: forward at `clouds.ior`, back at `clouds.dual`,
// blended by `clouds.lobe`. `f` < 1 flattens the lobes for higher orders.
fn cloud_phase(c: f32, f: f32) -> f32 {
    let forward = henyey_greenstein(c, clouds.ior * f);
    let back = henyey_greenstein(c, clouds.dual * f);
    return mix(forward, back, clouds.lobe);
}

fn cloud_density(p: vec3f) -> f32 {
    let height = spherical_height(p);
    let mask = smoothstep(3e3, 10e3, height) * (1 - smoothstep(20e3, 80e3, height));
    if mask < 1e-3 { return 0.0; }
    let q = (p + clouds.noise_offset) * clouds.noise_scale / NOISE_PERIOD;
    let base = textureSampleLevel(noise_texture, noise_sampler, q, 0.0);
    let gate = 1 - clouds.density * (0.5 + base.a);
    let density = smoothstep(gate - clouds.edge, gate + clouds.edge, base.r * mask);
    if density <= 0.0 { return 0.0; }
    let detail = textureSampleLevel(noise_texture, noise_sampler, q * 8.0, 0.0);
    let fine = detail.g * 0.6 + detail.b * 0.4;
    let erode = clouds.detail * (1.0 - fine);
    return saturate((density - erode) / max(1.0 - erode, 1e-3));
}
