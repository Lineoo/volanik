#![allow(unused)]

use glam::{IVec2, IVec3, Mat3, Vec2, Vec3};

pub fn hash12s(x: i32, y: i32, seed: u32) -> f32 {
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

fn hash13u(x: i32, y: i32, z: i32, seed: u32) -> u32 {
    let mut h = (x as u32)
        .wrapping_mul(0x8da6b343)
        .wrapping_add((y as u32).wrapping_mul(0xd8163841))
        .wrapping_add((z as u32).wrapping_mul(0xcb1ab31f))
        .wrapping_add(seed);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846ca68b);
    h ^= h >> 16;
    h
}

pub fn hash13s(x: i32, y: i32, z: i32, seed: u32) -> f32 {
    (hash13u(x, y, z, seed) & 0x00ff_ffff) as f32 / 0x00ff_ffff as f32
}

/// Tileable Worley F1 distance in cell units.
pub fn worley2c(p: Vec2, cells: u32, seed: u32) -> f32 {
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
                hash12s(wrapped.x, wrapped.y, seed),
                hash12s(wrapped.x, wrapped.y, seed ^ 0x9e37_79b9),
            );
            closest = closest.min(local.distance_squared(offset.as_vec2() + jitter));
        }
    }
    closest.sqrt()
}

/// Tileable fractal value noise. `cells` is the base lattice size.
pub fn fbm_vnoise2c(p: Vec2, cells: u32, octaves: u32, seed: u32) -> f32 {
    let mut amplitude = 0.5;
    let mut frequency = 1.0;
    let mut sum = 0.0;
    let mut norm = 0.0;
    for octave in 0..octaves {
        let period = (cells as f32 * frequency) as u32;
        sum += vnoise2c(p, period, seed.wrapping_add(octave)) * amplitude;
        norm += amplitude;
        amplitude *= 0.5;
        frequency *= 2.0;
    }
    sum / norm
}

/// Gradient for the classic 3D Perlin noise.
fn grad3(h: u32, x: f32, y: f32, z: f32) -> f32 {
    let h = h & 15;
    let u = if h < 8 { x } else { y };
    let v = if h < 4 {
        y
    } else if h == 12 || h == 14 {
        x
    } else {
        z
    };
    (if h & 1 == 0 { u } else { -u }) + (if h & 2 == 0 { v } else { -v })
}

/// Tileable 3D Perlin noise, roughly in [-1, 1]. `p` is normalized to the unit cube.
fn pnoise3c(p: Vec3, cells: u32, seed: u32) -> f32 {
    let scaled = p * cells as f32;
    let cell = scaled.floor().as_ivec3();
    let f = scaled - scaled.floor();
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let period = IVec3::splat(cells as i32);
    let sample = |offset: IVec3| {
        let v = (cell + offset).rem_euclid(period);
        let d = f - offset.as_vec3();
        grad3(hash13u(v.x, v.y, v.z, seed), d.x, d.y, d.z)
    };

    let n000 = sample(IVec3::new(0, 0, 0));
    let n100 = sample(IVec3::new(1, 0, 0));
    let n010 = sample(IVec3::new(0, 1, 0));
    let n110 = sample(IVec3::new(1, 1, 0));
    let n001 = sample(IVec3::new(0, 0, 1));
    let n101 = sample(IVec3::new(1, 0, 1));
    let n011 = sample(IVec3::new(0, 1, 1));
    let n111 = sample(IVec3::new(1, 1, 1));
    let x00 = n000 + (n100 - n000) * u.x;
    let x10 = n010 + (n110 - n010) * u.x;
    let x01 = n001 + (n101 - n001) * u.x;
    let x11 = n011 + (n111 - n011) * u.x;
    let y0 = x00 + (x10 - x00) * u.y;
    let y1 = x01 + (x11 - x01) * u.y;
    y0 + (y1 - y0) * u.z
}

/// Tileable 3D fractal Perlin noise. `p` is normalized to the unit cube.
pub fn fbm_pnoise3c(p: Vec3, cells: u32, octaves: u32, seed: u32) -> f32 {
    let mut amplitude = 0.5;
    let mut frequency = 1.0;
    let mut sum = 0.0;
    let mut norm = 0.0;
    for octave in 0..octaves {
        let period = (cells as f32 * frequency) as u32;
        sum += pnoise3c(p, period, seed.wrapping_add(octave)) * amplitude;
        norm += amplitude;
        amplitude *= 0.5;
        frequency *= 2.0;
    }
    sum / norm
}

/// Tileable 3D Worley F1 distance in cell units. `p` is normalized to the unit cube.
pub fn worley3c(p: Vec3, cells: u32, seed: u32) -> f32 {
    let scaled = p * cells as f32;
    let base = scaled.floor();
    let local = scaled - base;
    let cell = base.as_ivec3();
    let period = IVec3::splat(cells as i32);
    let mut closest = f32::MAX;
    for dz in -1..=1 {
        for dy in -1..=1 {
            for dx in -1..=1 {
                let offset = IVec3::new(dx, dy, dz);
                let wrapped = (cell + offset).rem_euclid(period);
                let jitter = Vec3::new(
                    hash13s(wrapped.x, wrapped.y, wrapped.z, seed),
                    hash13s(wrapped.x, wrapped.y, wrapped.z, seed ^ 0x9e37_79b9),
                    hash13s(wrapped.x, wrapped.y, wrapped.z, seed ^ 0x85eb_ca6b),
                );
                let d = offset.as_vec3() + jitter - local;
                closest = closest.min(d.length_squared());
            }
        }
    }
    closest.sqrt()
}

/// Tileable 3D fractal Worley noise. `p` is normalized to the unit cube.
pub fn fbm_worley3c(p: Vec3, cells: u32, octaves: u32, seed: u32) -> f32 {
    let mut amplitude = 0.625;
    let mut period = cells;
    let mut sum = 0.0;
    let mut norm = 0.0;
    for octave in 0..octaves {
        let distance = 1.0 - worley3c(p, period, seed.wrapping_add(octave));
        sum += distance.clamp(0.0, 1.0) * amplitude;
        norm += amplitude;
        amplitude *= 0.5;
        period *= 2;
    }
    sum / norm
}

/// Tileable 3D value noise. `p` is normalized to the unit cube.
pub fn vnoise3c(p: Vec3, cells: u32, seed: u32) -> f32 {
    let scaled = p * cells as f32;
    let base = scaled.floor();
    let local = scaled - base;
    let u = local * local * (3.0 - 2.0 * local);
    let cell = base.as_ivec3();
    let period = IVec3::splat(cells as i32);
    let sample = |offset: IVec3| {
        let v = (cell + offset).rem_euclid(period);
        hash13s(v.x, v.y, v.z, seed)
    };
    let n000 = sample(IVec3::new(0, 0, 0));
    let n100 = sample(IVec3::new(1, 0, 0));
    let n010 = sample(IVec3::new(0, 1, 0));
    let n110 = sample(IVec3::new(1, 1, 0));
    let n001 = sample(IVec3::new(0, 0, 1));
    let n101 = sample(IVec3::new(1, 0, 1));
    let n011 = sample(IVec3::new(0, 1, 1));
    let n111 = sample(IVec3::new(1, 1, 1));

    let x00 = n000 + (n100 - n000) * u.x;
    let x10 = n010 + (n110 - n010) * u.x;
    let x01 = n001 + (n101 - n001) * u.x;
    let x11 = n011 + (n111 - n011) * u.x;
    let y0 = x00 + (x10 - x00) * u.y;
    let y1 = x01 + (x11 - x01) * u.y;
    y0 + (y1 - y0) * u.z
}

/// Tileable 3D fractal value noise. `p` is normalized to the unit cube.
pub fn fbm_vnoise3c(p: Vec3, cells: u32, octaves: u32, seed: u32) -> f32 {
    let mut amplitude = 0.5;
    let mut frequency = 1.0;
    let mut sum = 0.0;
    let mut norm = 0.0;
    for octave in 0..octaves {
        let period = (cells as f32 * frequency) as u32;
        sum += vnoise3c(p, period, seed.wrapping_add(octave)) * amplitude;
        norm += amplitude;
        amplitude *= 0.5;
        frequency *= 2.0;
    }
    sum / norm
}

pub fn fbm_voise3(mut p: Vec3, octaves: u32, seed: u32) -> f32 {
    const ROT: Mat3 = Mat3::from_cols(
        Vec3::new(0.00, 0.80, 0.60),
        Vec3::new(-0.80, 0.36, -0.48),
        Vec3::new(-0.60, -0.48, 0.64),
    );

    let mut sum = 0.0;
    let mut amp = 0.5;
    let mut norm = 0.0;
    for octave in 0..octaves {
        sum += vnoise3(p, seed ^ octave.wrapping_mul(0x85ebca6b)) * amp;
        norm += amp;
        p = ROT * p * 2.03 + Vec3::splat(17.17 + octave as f32 * 3.71);
        amp *= 0.5;
    }
    sum / norm
}

/// Tileable 2D value noise. `p` is normalized to the unit square.
pub fn vnoise2c(p: Vec2, cells: u32, seed: u32) -> f32 {
    let scaled = p * cells as f32;
    let base = scaled.floor();
    let local = scaled - base;
    let u = local * local * (3.0 - 2.0 * local);
    let cell = base.as_ivec2();
    let period = IVec2::splat(cells as i32);
    let sample = |offset: IVec2| {
        let v = (cell + offset).rem_euclid(period);
        hash12s(v.x, v.y, seed)
    };
    let n00 = sample(IVec2::ZERO);
    let n10 = sample(IVec2::X);
    let n01 = sample(IVec2::Y);
    let n11 = sample(IVec2::X + IVec2::Y);
    let x0 = n00 + (n10 - n00) * u.x;
    let x1 = n01 + (n11 - n01) * u.x;
    x0 + (x1 - x0) * u.y
}

pub fn vnoise3(p: Vec3, seed: u32) -> f32 {
    let cell = p.floor();
    let f = p - cell;
    let u = f * f * (3.0 - 2.0 * f);
    let x = cell.x as i32;
    let y = cell.y as i32;
    let z = cell.z as i32;

    let n000 = hash13s(x, y, z, seed);
    let n100 = hash13s(x + 1, y, z, seed);
    let n010 = hash13s(x, y + 1, z, seed);
    let n110 = hash13s(x + 1, y + 1, z, seed);
    let n001 = hash13s(x, y, z + 1, seed);
    let n101 = hash13s(x + 1, y, z + 1, seed);
    let n011 = hash13s(x, y + 1, z + 1, seed);
    let n111 = hash13s(x + 1, y + 1, z + 1, seed);

    let x00 = n000 + (n100 - n000) * u.x;
    let x10 = n010 + (n110 - n010) * u.x;
    let x01 = n001 + (n101 - n001) * u.x;
    let x11 = n011 + (n111 - n011) * u.x;
    let y0 = x00 + (x10 - x00) * u.y;
    let y1 = x01 + (x11 - x01) * u.y;
    y0 + (y1 - y0) * u.z
}

// stated noise, usually for audio

pub struct WhiteNoise(u32);

impl WhiteNoise {
    pub fn new(seed: u32) -> Self {
        Self(seed.max(1))
    }

    pub fn next(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

#[derive(Default)]
pub struct PinkNoise {
    b0: f32,
    b1: f32,
    b2: f32,
}

impl PinkNoise {
    pub fn next(&mut self, white: f32) -> f32 {
        self.b0 = 0.99765 * self.b0 + white * 0.099046;
        self.b1 = 0.96300 * self.b1 + white * 0.296516;
        self.b2 = 0.57000 * self.b2 + white * 1.052691;
        (self.b0 + self.b1 + self.b2 + white * 0.1848) * 0.25
    }
}
