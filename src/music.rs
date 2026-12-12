//! Sparse pentatonic bells over a ping-pong echo.

use std::{
    f32::consts::TAU,
    sync::{Arc, Mutex},
};

use crate::sound::{
    SoundKit, SoundPass,
    dsp::{Noise, sample_coeff},
};

const ATTACK: f32 = 0.50;
const DECAY: f32 = 2.6;
const DELAY: f32 = 0.38;
const FEEDBACK: f32 = 0.4;
const WET: f32 = 0.45;
const VOICES: usize = 4;
const GAIN_SMOOTHING: f32 = 0.2;
const SCALE: [f32; 7] = [0.0, 3.0, 5.0, 7.0, 10.0, 12.0, 15.0];

pub struct Music {
    inner: Arc<Mutex<Inner>>,
}

impl Music {
    pub fn new(kit: SoundKit) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner::new(kit.config.sample_rate as f32))),
        }
    }

    pub fn write(&self, gain: f32) {
        self.inner.lock().unwrap().gain_target = gain.clamp(0.0, 1.0);
    }

    pub fn emit(&self, spass: &mut SoundPass) {
        let inner = self.inner.clone();
        spass.ops.push(Box::new(move |frame, _info| {
            let mut inner = inner.lock().unwrap();
            let (left, right) = inner.frame();
            frame.left += left;
            frame.right += right;
        }));
    }
}

struct Inner {
    rng: Noise,
    voices: [Voice; VOICES],
    next: usize,
    timer: f32,
    degree: usize,
    sample_rate: f32,
    gain: f32,
    gain_target: f32,
    gain_coeff: f32,
    delay_left: Vec<f32>,
    delay_right: Vec<f32>,
    delay_pos: usize,
}

impl Inner {
    fn new(sample_rate: f32) -> Self {
        let sample_rate = sample_rate.max(8_000.0);
        let delay_len = (DELAY * sample_rate) as usize;
        Self {
            rng: Noise::new(0x5eed_1a7e),
            voices: std::array::from_fn(|_| Voice::new()),
            next: 0,
            timer: 1.5,
            degree: 2,
            sample_rate,
            gain: 0.0,
            gain_target: 0.0,
            gain_coeff: sample_coeff(GAIN_SMOOTHING, sample_rate),
            delay_left: vec![0.0; delay_len],
            delay_right: vec![0.0; delay_len],
            delay_pos: 0,
        }
    }

    fn trigger(&mut self) {
        self.timer = 0.9 + self.rng.next().abs() * 1.9;
        if self.rng.next() < 0.2 {
            return;
        }

        let step = if self.rng.next() > 0.0 { 1 } else { -1 };
        let step = if self.rng.next().abs() < 0.15 {
            step * 2
        } else {
            step
        };
        self.degree = (self.degree as i32 + step).clamp(0, SCALE.len() as i32 - 1) as usize;

        let freq = 220.0 * 2.0_f32.powf(SCALE[self.degree] / 12.0);
        let pan = self.rng.next() * 0.5;
        let slot = self
            .voices
            .iter()
            .position(|voice| !voice.active)
            .unwrap_or(self.next);
        self.next = (slot + 1) % VOICES;
        self.voices[slot].trigger(freq, pan, self.sample_rate);
    }

    fn frame(&mut self) -> (f32, f32) {
        let dt = 1.0 / self.sample_rate;
        self.timer -= dt;
        if self.timer <= 0.0 {
            self.trigger();
        }

        let mut left = 0.0;
        let mut right = 0.0;
        for voice in &mut self.voices {
            let sample = voice.frame(self.sample_rate);
            left += sample * (1.0 - voice.pan);
            right += sample * (1.0 + voice.pan);
        }
        self.gain += (self.gain_target - self.gain) * self.gain_coeff;

        let pos = self.delay_pos;
        let echo_left = self.delay_left[pos];
        let echo_right = self.delay_right[pos];
        self.delay_left[pos] = left + echo_right * FEEDBACK;
        self.delay_right[pos] = right + echo_left * FEEDBACK;
        self.delay_pos = (pos + 1) % self.delay_left.len();

        (
            (left + echo_left * WET) * self.gain,
            (right + echo_right * WET) * self.gain,
        )
    }
}

struct Voice {
    phase: f32,
    step: f32,
    age: f32,
    pan: f32,
    active: bool,
}

impl Voice {
    fn new() -> Self {
        Self {
            phase: 0.0,
            step: 0.0,
            age: 0.0,
            pan: 0.0,
            active: false,
        }
    }

    fn trigger(&mut self, freq: f32, pan: f32, sample_rate: f32) {
        self.phase = 0.0;
        self.step = freq / sample_rate;
        self.age = 0.0;
        self.pan = pan;
        self.active = true;
    }

    fn frame(&mut self, sample_rate: f32) -> f32 {
        if !self.active {
            return 0.0;
        }

        self.age += 1.0 / sample_rate;
        let decay = (-self.age / DECAY).exp();
        if decay < 1.0e-4 {
            self.active = false;
            return 0.0;
        }

        let attack = (self.age / ATTACK).min(1.0);
        self.phase = (self.phase + self.step).fract();
        let phase = self.phase * TAU;
        let tone = phase.sin() + 0.25 * (phase * 2.0).sin() + 0.08 * (phase * 3.0).sin();
        tone * attack * decay
    }
}
