struct Atmos {
    @size(16) beta_ray: vec3f,
    @size(16) irradiation: vec3f,
    radius: f32,
    scale_height: f32,
}

@group(0) @binding(2) var<uniform> atmos: Atmos;

// Planet //

const PLANET_RADIUS = 6371e3;

// r^2 = a^2 + b^2 - 2abcos
// b^2 - (2acos) b + (a^2 - r^2) = 0
// delta = 4(acos)^2 - 4 (a^2 - r^2)
// t = (- 2acos +/- sqrt(delta)) / 2
// t = - acos +/- sqrt(delta / 4)
//
// precise loss: PLANET_RADIUS (big)
fn spherical_intersect(p: vec3f, d: vec3f, w: f32) -> f32 {
    let t = spherical_intersect_bi(p, d, w);
    return select(min(t.x, t.y), t.y, t.x < 0);
}

fn spherical_intersect_bi(p: vec3f, d: vec3f, w: f32) -> vec2f {
    let a_cos = fma(PLANET_RADIUS, d.z, dot(p, d));
    let c = fma(p.z - w, p.z + w + 2.0 * PLANET_RADIUS, dot(p.xy, p.xy));
    let frac_d4 = fma(a_cos, a_cos, -c);
    if (frac_d4 < 0) { return vec2f(); }
    let sq = sqrt(frac_d4);
    let t0 = -a_cos - sq;
    let t1 = -a_cos + sq;
    return vec2f(t0, t1);
}

fn spherical_height(p: vec3f) -> f32 {
    // height = length(p - C) - PLANET_RADIUS
    let q = vec3f(p.x, p.y, p.z + PLANET_RADIUS);
    let r = length(q);

    // h = r - R = (r^2 - R^2) / (r + R)
    let numerator = fma(p.z, p.z + 2.0 * PLANET_RADIUS, dot(p.xy, p.xy));
    return numerator / (r + PLANET_RADIUS);
}

// Atmosphere //

fn atmos_density(p: vec3f) -> f32 {
    return exp(-spherical_height(p) / atmos.scale_height);
}
