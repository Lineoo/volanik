use std::{
    f32::consts::TAU,
    sync::{Arc, Mutex},
    time::Duration,
};

use glam::{Quat, Vec3};

use crate::{
    camera::Camera,
    cloud::CloudsUniform,
    control::Cycle,
    sound::{
        Frame, FrameInfo, SoundKit, SoundPass,
        dsp::{Noise, PinkNoise, Svf, block_coeff, sample_coeff, smoothstep},
    },
};

const DAY_SECONDS: f32 = 86_400.0;
const MAX_SPEED: f32 = 1.0e5;
const MIN_DT: f32 = 1.0e-3;
const SPEED_SMOOTHING: f32 = 0.25;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct WindSettings {
    pub listener: Vec3,
    pub gain: f32,
    pub gust: f32,
    pub tone: f32,
    pub altitude: f32,
    pub daylight: f32,
    pub speed: f32,
    pub cloud: f32,
    pub yaw: f32,
}

impl Default for WindSettings {
    fn default() -> Self {
        Self {
            listener: Vec3::ZERO,
            gain: 1.0,
            gust: 1.0,
            tone: 1.0,
            altitude: 0.0,
            daylight: 0.0,
            speed: 0.0,
            cloud: 0.0,
            yaw: 0.0,
        }
    }
}

impl WindSettings {
    pub fn update(
        &mut self,
        cycle: &Cycle,
        camera: &Camera,
        clouds: &CloudsUniform,
        vel: Vec3,
        dt: Duration,
    ) {
        let dt = dt.as_secs_f32().max(MIN_DT);
        let daylight = (cycle.time.as_secs_f32() / DAY_SECONDS * TAU).sin();

        self.listener = camera.translation;
        self.speed +=
            (vel.length().min(MAX_SPEED) - self.speed) * (1.0 - (-dt / SPEED_SMOOTHING).exp());
        self.altitude = camera.translation.z;
        self.daylight = daylight;
        self.cloud = if clouds.enabled > 0.5 {
            clouds.density
        } else {
            0.0
        };
        self.yaw = camera.rot.angle_between(Quat::IDENTITY);
    }
}

pub struct Wind {
    inner: Arc<Mutex<Inner>>,
}

impl Wind {
    pub fn new(kit: SoundKit, seed: u32) -> Self {
        Wind {
            inner: Arc::new(Mutex::new(Inner::new(kit, seed))),
        }
    }

    pub fn write(&self, settings: &WindSettings, dt: Duration) {
        self.inner.lock().unwrap().block(settings, dt.as_secs_f32());
    }

    pub fn emit(&self, spass: &mut SoundPass) {
        let inner = self.inner.clone();
        spass.ops.push(Box::new(move |frame, info| {
            let mut inner = inner.lock().unwrap();
            inner.emit(frame, info);
        }));
    }
}

struct Inner {
    left: Voice,
    right: Voice,
    gust_signal: Gust,
    altitude: f32,
    daylight: f32,
    speed: f32,
    cloud: f32,
    pan: f32,
    direction: f32,
    gain: f32,
    gust: f32,
    tone: f32,
}

impl Inner {
    fn new(kit: SoundKit, seed: u32) -> Self {
        Self {
            left: Voice::new(seed),
            right: Voice::new(seed ^ 0x9e37_79b9),
            gust_signal: Gust::new(seed ^ 0x85eb_ca6b, kit.config.sample_rate as f32),
            altitude: 0.0,
            daylight: 0.0,
            speed: 0.0,
            cloud: 0.0,
            pan: 0.0,
            direction: 0.0,
            gain: 1.0,
            gust: 1.0,
            tone: 1.0,
        }
    }

    fn block(&mut self, params: &WindSettings, dt: f32) {
        let altitude = (params.altitude.max(0.0) / 8_000.0).min(2.0) * 0.5;
        let daylight = smoothstep(-0.15, 0.3, params.daylight);
        let speed = (params.speed / 400.0).clamp(0.0, 1.0).sqrt();
        let cloud = params.cloud.clamp(0.0, 1.0);

        self.altitude += (altitude - self.altitude) * block_coeff(dt, 1.5);
        self.daylight += (daylight - self.daylight) * block_coeff(dt, 2.0);
        self.speed += (speed - self.speed) * block_coeff(dt, 0.35);
        self.cloud += (cloud - self.cloud) * block_coeff(dt, 2.0);
        self.gain += (params.gain.clamp(0.0, 2.0) - self.gain) * block_coeff(dt, 0.3);
        self.gust += (params.gust.clamp(0.0, 2.0) - self.gust) * block_coeff(dt, 0.3);
        self.tone += (params.tone.clamp(0.25, 2.0) - self.tone) * block_coeff(dt, 0.5);

        self.direction += dt * 0.015;
        let pan = 0.25 * (params.yaw - self.direction).sin();
        self.pan += (pan - self.pan) * block_coeff(dt, 0.8);

        self.gust_signal.block(dt);
    }

    fn amp(&self) -> f32 {
        (1.0 + 0.35 * self.altitude)
            * (0.82 + 0.22 * self.daylight)
            * (1.0 + 0.25 * self.speed)
            * (0.90 + 0.12 * self.cloud)
            * self.gain
    }

    fn emit(&mut self, frame: &mut Frame, info: &FrameInfo) {
        let gust = (self.gust_signal.frame() * self.gust).clamp(-1.5, 1.5);
        let sweep = gust.max(0.0);
        let brightness = self.tone;
        let cutoff = |value: f32| value * brightness;

        let tone = Tone {
            rumble_cutoff: cutoff(55.0 + 80.0 * self.altitude + 25.0 * sweep),
            body_cutoff: cutoff(320.0 + 520.0 * self.altitude + 320.0 * sweep + 380.0 * self.speed),
            whistle_cutoff: cutoff(1_300.0 + 900.0 * self.altitude + 600.0 * sweep),
            hiss_cutoff: cutoff(2_600.0 + 4_200.0 * self.speed),
            rumble: 0.55 + 0.30 * gust,
            body: 0.80 + 0.22 * gust,
            whistle: 0.20 * sweep * sweep * (0.3 + self.speed),
            hiss: 0.05 + 0.24 * self.speed.powf(1.5),
        };

        let mut left = self.left.frame(&tone, info.sample_rate);
        let mut right = self.right.frame(&tone, info.sample_rate);
        left *= 1.0 + self.pan;
        right *= 1.0 - self.pan;
        let amp = self.amp();
        frame.left = left * amp;
        frame.right = right * amp;
    }
}

struct Tone {
    rumble_cutoff: f32,
    body_cutoff: f32,
    whistle_cutoff: f32,
    hiss_cutoff: f32,
    rumble: f32,
    body: f32,
    whistle: f32,
    hiss: f32,
}

struct Voice {
    noise: Noise,
    pink: PinkNoise,
    rumble: Svf,
    body: Svf,
    whistle: Svf,
    hiss: Svf,
}

impl Voice {
    fn new(seed: u32) -> Self {
        Self {
            noise: Noise::new(seed),
            pink: PinkNoise::default(),
            rumble: Svf::default(),
            body: Svf::default(),
            whistle: Svf::default(),
            hiss: Svf::default(),
        }
    }

    fn frame(&mut self, tone: &Tone, sample_rate: f32) -> f32 {
        let pink = self.pink.next(self.noise.next());

        self.rumble.set(tone.rumble_cutoff, 0.7, sample_rate);
        self.body.set(tone.body_cutoff, 0.9, sample_rate);
        self.whistle.set(tone.whistle_cutoff, 7.0, sample_rate);
        self.hiss.set(tone.hiss_cutoff, 0.7, sample_rate);

        let (low, _, _) = self.rumble.run(pink);
        let (_, band, _) = self.body.run(pink);
        let (_, whistle, _) = self.whistle.run(pink);
        let (_, _, high) = self.hiss.run(pink);

        low * tone.rumble + band * tone.body + whistle * tone.whistle + high * tone.hiss
    }
}

struct Gust {
    rng: Noise,
    fast: f32,
    fast_target: f32,
    fast_timer: f32,
    fast_coeff: f32,
    slow: f32,
    slow_target: f32,
    slow_timer: f32,
    slow_coeff: f32,
}

impl Gust {
    fn new(seed: u32, sample_rate: f32) -> Self {
        Self {
            rng: Noise::new(seed),
            fast: 0.0,
            fast_target: 0.0,
            fast_timer: 0.0,
            fast_coeff: sample_coeff(0.55, sample_rate),
            slow: 0.0,
            slow_target: 0.0,
            slow_timer: 0.0,
            slow_coeff: sample_coeff(2.5, sample_rate),
        }
    }

    fn block(&mut self, dt: f32) {
        self.fast_timer -= dt;
        if self.fast_timer <= 0.0 {
            self.fast_target = self.rng.next();
            self.fast_timer = 0.4 + self.rng.next().abs() * 1.6;
        }

        self.slow_timer -= dt;
        if self.slow_timer <= 0.0 {
            self.slow_target = self.rng.next();
            self.slow_timer = 3.0 + self.rng.next().abs() * 7.0;
        }
    }

    fn frame(&mut self) -> f32 {
        self.fast += (self.fast_target - self.fast) * self.fast_coeff;
        self.slow += (self.slow_target - self.slow) * self.slow_coeff;
        self.fast * 0.55 + self.slow * 0.45
    }
}
