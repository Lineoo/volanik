use glam::{IVec2, Vec2};

pub fn hash2(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ seed.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    (h & 0x00ff_ffff) as f32 / 16_777_215.0
}

/// Tileable 2D value noise. `p` is normalized to the unit square.
pub fn value(p: Vec2, cells: u32, seed: u32) -> f32 {
    let scaled = p * cells as f32;
    let base = scaled.floor();
    let local = scaled - base;
    let u = local * local * (3.0 - 2.0 * local);
    let cell = base.as_ivec2();
    let period = IVec2::splat(cells as i32);
    let sample = |offset: IVec2| {
        let v = (cell + offset).rem_euclid(period);
        hash2(v.x, v.y, seed)
    };
    let n00 = sample(IVec2::ZERO);
    let n10 = sample(IVec2::X);
    let n01 = sample(IVec2::Y);
    let n11 = sample(IVec2::X + IVec2::Y);
    let x0 = n00 + (n10 - n00) * u.x;
    let x1 = n01 + (n11 - n01) * u.x;
    x0 + (x1 - x0) * u.y
}

/// Tileable fractal value noise. `cells` is the base lattice size.
pub fn fbm(p: Vec2, cells: u32, octaves: u32, seed: u32) -> f32 {
    let mut amplitude = 0.5;
    let mut frequency = 1.0;
    let mut sum = 0.0;
    let mut norm = 0.0;
    for octave in 0..octaves {
        let period = (cells as f32 * frequency) as u32;
        sum += value(p, period, seed.wrapping_add(octave)) * amplitude;
        norm += amplitude;
        amplitude *= 0.5;
        frequency *= 2.0;
    }
    sum / norm
}

/// Tileable Worley F1 distance in cell units.
pub fn worley(p: Vec2, cells: u32, seed: u32) -> f32 {
    let scaled = p * cells as f32;
    let base = scaled.floor();
    let local = scaled - base;
    let cell = base.as_ivec2();
    let mut closest = f32::MAX;
    for dy in -1..=1 {
        for dx in -1..=1 {
            let offset = IVec2::new(dx, dy);
            let point = cell + offset;
            let wrapped = point.rem_euclid(IVec2::splat(cells as i32));
            let jitter = Vec2::new(
                hash2(wrapped.x, wrapped.y, seed),
                hash2(wrapped.x, wrapped.y, seed ^ 0x9e37_79b9),
            );
            closest = closest.min(local.distance_squared(offset.as_vec2() + jitter));
        }
    }
    closest.sqrt()
}
