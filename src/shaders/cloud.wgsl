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
    frame: f32,
}

@group(0) @binding(0) var<uniform> world: World;
@group(0) @binding(1) var<uniform> clouds: Clouds;
@group(0) @binding(2) var<uniform> atmos: Skybox;
@group(1) @binding(0) var<uniform> runtime: Runtime;
@group(2) @binding(0) var noise_texture: texture_3d<f32>;
@group(2) @binding(1) var noise_sampler: sampler;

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

    let ray = camera_ray(in.ndc + runtime.jitter, world.ndc_to_local, world.local_to_world);
    return fs_clouds(ray.origin, ray.dir, world.sun_dir, in.pos.xy);
}

fn hash2d(p: vec2f) -> f32 {
    return hash12(p);
}

// A ray segment inside the cloud shell, clamped to `clouds.dist`.
fn cloud_interval(p: vec3f, dir: vec3f) -> vec2f {
    let height = spherical_height(p);
    let top_hit = spherical_intersect_bi(p, dir, clouds.top);
    if top_hit.y <= 0.0 {
        return vec2f(0.0);
    }

    var near = 0.0;
    var far = min(top_hit.y, clouds.dist);
    if height < clouds.base {
        let base_hit = spherical_intersect_bi(p, dir, clouds.base);
        if base_hit.y <= 0.0 {
            return vec2f(0.0);
        }
        near = base_hit.y;
    } else {
        if height > clouds.top {
            if top_hit.x <= 0.0 {
                return vec2f(0.0);
            }
            near = top_hit.x;
        }
        // A ray starting inside the layer can leave through the cloud base.
        let base_hit = spherical_intersect_bi(p, dir, clouds.base);
        if base_hit.x > near {
            far = min(far, base_hit.x);
        }
    }

    if far <= near {
        return vec2f(0.0);
    }
    return vec2f(near, far);
}

fn height_gradient(p: vec3f) -> f32 {
    let h = (spherical_height(p) - clouds.base) / (clouds.top - clouds.base);
    if h <= 0.0 || h >= 1.0 {
        return 0.0;
    }
    let bottom = smoothstep(0.0, 0.08, h);
    let top = 1.0 - smoothstep(0.70, 1.0, h);
    return bottom * top;
}

fn base_shape(p: vec3f, gradient: f32) -> f32 {
    let q = (p + clouds.noise_offset) * clouds.noise_scale;
    let shape = textureSampleLevel(noise_texture, noise_sampler, q, 0.0).r;
    return shape * gradient;
}

fn coverage_at(p: vec3f) -> f32 {
    let q = vec3f(
        (p.x + clouds.noise_offset.x) * clouds.noise_scale.x * 0.25,
        (p.y + clouds.noise_offset.y) * clouds.noise_scale.y * 0.25,
        0.37,
    );
    let weather = textureSampleLevel(noise_texture, noise_sampler, q, 0.0).a;
    return clouds.coverage * smoothstep(0.32, 0.68, weather);
}

fn cloud_density(p: vec3f, coverage: f32) -> f32 {
    let gradient = height_gradient(p);
    if gradient <= 0.0 {
        return 0.0;
    }
    let shape = base_shape(p, gradient);
    let gate = 1.0 - coverage;
    if shape <= gate {
        return 0.0;
    }

    var density = smoothstep(gate, gate + clouds.edge, shape);
    let q = (p + clouds.noise_offset) * clouds.noise_scale;
    let fine = textureSampleLevel(noise_texture, noise_sampler, q * 4.0, 0.0).g * 0.6
        + textureSampleLevel(noise_texture, noise_sampler, q * 8.0, 0.0).b * 0.4;
    let erode = clouds.detail * (1.0 - fine);
    density = saturate((density - erode) / max(1.0 - erode, 1e-3));
    return density;
}

fn light_density(p: vec3f, coverage: f32) -> f32 {
    let gradient = height_gradient(p);
    if gradient <= 0.0 {
        return 0.0;
    }
    let shape = base_shape(p, gradient);
    let gate = 1.0 - coverage;
    return smoothstep(gate, gate + clouds.edge, shape);
}

fn sun_optical_depth(p: vec3f, coverage: f32) -> f32 {
    let steps = clouds.light_step;
    let ds = clouds.light_dist / f32(steps);
    let offset = hash13(p * 0.001 + vec3f(runtime.frame * 1.618)) * ds;
    var depth = 0.0;
    for (var i = 0; i < steps; i++) {
        let q = p + world.sun_dir * (offset + ds * f32(i));
        depth += light_density(q, coverage) * ds;
    }
    return depth;
}

fn henyey_greenstein(c: f32, g: f32) -> f32 {
    let r = fma(-2.0 * g, c, fma(g, g, 1.0));
    return (1.0 - g * g) / (4.0 * PI * r * sqrt(r));
}

fn cloud_phase(c: f32, f: f32) -> f32 {
    let forward = henyey_greenstein(c, clouds.ior * f);
    let back = henyey_greenstein(c, clouds.dual * f);
    return mix(forward, back, clouds.lobe);
}

// Multiple scattering approximation: higher orders see less extinction, a
// flatter phase lobe, and contribute less energy.
fn cloud_light_phase(c: f32, optical_depth: f32) -> f32 {
    var sum = 0.0;
    var weight = 1.0;
    var attenuation = 1.0;
    for (var k = 0; k < 4; k++) {
        sum += weight * cloud_phase(c, exp2(-f32(k))) * exp(-optical_depth * attenuation);
        weight *= clouds.atten;
        attenuation *= clouds.atten;
        if (k + 1 >= clouds.octave) {
            break;
        }
    }
    return sum;
}

fn sun_color(p: vec3f) -> vec3f {
    // Clouds high above the ground can still see the sun below the horizon.
    let height = max(spherical_height(p), 0.0);
    let elevation = world.sun_dir.z + sqrt(2.0 * height / PLANET_RADIUS);
    if elevation <= 0.0 {
        return vec3f();
    }
    let od = atmos_density(p, atmos) * atmos.scale_height / max(elevation, 0.02);
    return atmos.irradiation * exp(-atmos.beta_ray * od);
}

fn sky_light(p: vec3f, sun_od: f32) -> vec3f {
    let height = spherical_height(p);
    let elevation = world.sun_dir.z + sqrt(2.0 * max(height, 0.0) / PLANET_RADIUS);
    let day = smoothstep(-0.15, 0.25, elevation);
    let column = 0.5 + 0.5 * exp(-height / atmos.scale_height);
    let sky = atmos.irradiation * atmos.beta_ray * (atmos.scale_height * 0.35);
    return sky * column * (0.02 + 0.98 * day) * exp(-sun_od * 0.25);
}

fn sample_light(p: vec3f, coverage: f32, cos_sun: f32) -> vec3f {
    let sun_od = sun_optical_depth(p, coverage) * clouds.density;
    let direct = sun_color(p) * cloud_light_phase(cos_sun, sun_od);
    return direct + sky_light(p, sun_od);
}

fn fs_clouds(p: vec3f, dir: vec3f, dir_sun: vec3f, pixel: vec2f) -> Fragment {
    let interval = cloud_interval(p, dir);
    if interval.y <= interval.x {
        return Fragment(vec4f(0.0), 1.0);
    }

    let steps = clouds.step;
    let dt = (interval.y - interval.x) / f32(steps);
    let cos_sun = dot(dir, dir_sun);
    let jitter = mix(0.5, hash2d(pixel + vec2f(runtime.frame * 0.618, runtime.frame * 0.382)), clouds.random);
    var t = interval.x + dt * jitter;
    var transmittance = 1.0;
    var color = vec3f();
    var hit = 1e9;

    for (var i = 0; i < steps; i++) {
        let q = p + dir * t;
        let coverage = coverage_at(q);
        if coverage > 0.0 {
            let density = cloud_density(q, coverage);
            if density > 0.0 {
                if hit > 1e8 {
                    hit = t;
                }
                let optical_depth = clouds.density * density * dt;
                let step_transmittance = exp(-optical_depth);
                color += transmittance * (1.0 - step_transmittance) * clouds.albedo
                    * sample_light(q, coverage, cos_sun);
                transmittance *= step_transmittance;
                if transmittance < 0.01 {
                    break;
                }
            }
        }
        t += dt;
    }

    let alpha = 1.0 - transmittance;
    color = color / (1.0 + color);
    var dist = 1.0;
    if alpha > 0.001 {
        let hit_point = p + dir * hit;
        let clip = world.local_to_ndc * world.world_to_local * vec4f(hit_point, 1.0);
        dist = clamp(clip.z / clip.w, 0.0, 1.0);

        let air = atmos_scatter(p, dir, hit, dir_sun, 2, 2, atmos);
        let view_transmittance = exp(-atmos.beta_ray * air.a * atmos.fog);
        color = color * view_transmittance + air.rgb * atmos.fog * alpha;
    }

    return Fragment(vec4f(color, alpha), dist);
}
