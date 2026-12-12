//! Sparse pentatonic bells over a ping-pong echo.

use std::{
    f32::consts::TAU,
    sync::{Arc, Mutex},
};

use crate::{
    math::lpc,
    sound::{
        SoundPass,
        dsp::{Delay, Noise},
    },
};

const ROOT: f32 = 220.0;
const SCALE: [f32; 7] = [0.0, 3.0, 5.0, 7.0, 10.0, 12.0, 15.0];
const VOICES: usize = 4;
const ATTACK: f32 = 0.50;
const DECAY: f32 = 2.6;
const DELAY: f32 = 0.38;
const FEEDBACK: f32 = 0.4;
const WET: f32 = 0.45;
const GAIN_SMOOTHING: f32 = 0.2;

pub struct Music {
    inner: Arc<Mutex<Inner>>,
}

impl Music {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner::new())),
        }
    }

    pub fn write(&self, gain: f32) {
        self.inner.lock().unwrap().gain_target = gain.clamp(0.0, 1.0);
    }

    pub fn emit(&self, spass: &mut SoundPass) {
        let inner = self.inner.clone();
        spass.ops.push(Box::new(move |frame, info| {
            let mut inner = inner.lock().unwrap();
            let (left, right) = inner.frame(info.dt);
            frame.left += left;
            frame.right += right;
        }));
    }
}

struct Inner {
    arrangement: Arrangement,
    bells: Bells,
    gain: f32,
    gain_target: f32,
    echo: Delay,
}

impl Inner {
    fn new() -> Self {
        Self {
            arrangement: Arrangement::new(),
            bells: Bells::new(),
            gain: 0.0,
            gain_target: 0.0,
            echo: Delay::new(DELAY, FEEDBACK, WET),
        }
    }

    fn frame(&mut self, dt: f32) -> (f32, f32) {
        if let Some(note) = self.arrangement.tick(dt) {
            self.bells.trigger(note);
        }

        let (left, right) = self.bells.frame(dt);
        self.gain += (self.gain_target - self.gain) * lpc(dt, GAIN_SMOOTHING);

        let (left, right) = self.echo.frame(left, right, dt);

        (left * self.gain, right * self.gain)
    }
}

struct Note {
    freq: f32,
    pan: f32,
}

struct Arrangement {
    rng: Noise,
    timer: f32,
    degree: usize,
}

impl Arrangement {
    fn new() -> Self {
        Self {
            rng: Noise::new(0x5eed_1a7e),
            timer: 1.5,
            degree: 2,
        }
    }

    fn tick(&mut self, dt: f32) -> Option<Note> {
        self.timer -= dt;
        if self.timer > 0.0 {
            return None;
        }
        self.timer = 0.9 + self.rng.next().abs() * 1.9;

        if self.rng.next() < 0.2 {
            return None;
        }

        let step = if self.rng.next() > 0.0 { 1 } else { -1 };
        let step = if self.rng.next().abs() < 0.15 {
            step * 2
        } else {
            step
        };
        self.degree = (self.degree as i32 + step).clamp(0, SCALE.len() as i32 - 1) as usize;

        Some(Note {
            freq: ROOT * 2.0_f32.powf(SCALE[self.degree] / 12.0),
            pan: self.rng.next() * 0.5,
        })
    }
}

struct Bells {
    voices: [Bell; VOICES],
    next: usize,
}

impl Bells {
    fn new() -> Self {
        Self {
            voices: std::array::from_fn(|_| Bell::new()),
            next: 0,
        }
    }

    fn trigger(&mut self, note: Note) {
        let slot = self
            .voices
            .iter()
            .position(|voice| !voice.active)
            .unwrap_or(self.next);
        self.next = (slot + 1) % VOICES;
        self.voices[slot].trigger(note);
    }

    fn frame(&mut self, dt: f32) -> (f32, f32) {
        let mut left = 0.0;
        let mut right = 0.0;
        for voice in &mut self.voices {
            let sample = voice.frame(dt);
            left += sample * (1.0 - voice.pan);
            right += sample * (1.0 + voice.pan);
        }
        (left, right)
    }
}

struct Bell {
    phase: f32,
    step: f32,
    age: f32,
    pan: f32,
    active: bool,
}

impl Bell {
    fn new() -> Self {
        Self {
            phase: 0.0,
            step: 0.0,
            age: 0.0,
            pan: 0.0,
            active: false,
        }
    }

    fn trigger(&mut self, note: Note) {
        self.phase = 0.0;
        self.step = note.freq;
        self.age = 0.0;
        self.pan = note.pan;
        self.active = true;
    }

    fn frame(&mut self, dt: f32) -> f32 {
        if !self.active {
            return 0.0;
        }

        self.age += dt;
        let decay = (-self.age / DECAY).exp();
        if decay < 1.0e-4 {
            self.active = false;
            return 0.0;
        }

        let attack = (self.age / ATTACK).min(1.0);
        self.phase = (self.phase + self.step * dt).fract();
        let phase = self.phase * TAU;
        let tone = phase.sin() + 0.25 * (phase * 2.0).sin() + 0.08 * (phase * 3.0).sin();
        tone * attack * decay
    }
}
