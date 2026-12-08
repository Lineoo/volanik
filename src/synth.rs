use std::sync::{Arc, Mutex};

use crate::sound::{
    Frame, SoundKit, SoundPass, SoundSettings,
    dsp::{DcBlocker, sample_coeff},
};

const FADE_SECONDS: f32 = 0.6;
const MASTER_SMOOTHING: f32 = 0.15;
const GAIN_SMOOTHING: f32 = 0.35;
const OUTPUT_GAIN: f32 = 0.9;
const MIN_SAMPLE_RATE: f32 = 8_000.0;

pub struct Synth {
    inner: Arc<Mutex<Inner>>,
}

impl Synth {
    pub fn new(kit: SoundKit) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner::new(kit))),
        }
    }

    pub fn apply(&self, spass: &mut SoundPass) {
        let inner = self.inner.clone();
        spass.ops.push(Box::new(move |frame, _info| {
            let mut inner = inner.lock().unwrap();
            inner.apply(frame);
        }));
    }

    pub fn write(&self, settings: &SoundSettings) {
        let mut inner = self.inner.lock().unwrap();
        if settings.muted {
            inner.master_target = 0.0;
        } else {
            inner.master_target = settings.master.clamp(0.0, 1.0);
        }
    }
}

struct Inner {
    fade: f32,
    fade_step: f32,
    master: f32,
    master_target: f32,
    master_coeff: f32,
    gain: f32,
    gain_target: f32,
    gain_coeff: f32,
    left: DcBlocker,
    right: DcBlocker,
}

impl Inner {
    fn new(kit: SoundKit) -> Self {
        let sample_rate = (kit.config.sample_rate as f32).max(MIN_SAMPLE_RATE);
        Self {
            fade: 0.0,
            fade_step: 1.0 / (FADE_SECONDS * sample_rate),
            master: 0.0,
            master_target: 0.0,
            master_coeff: sample_coeff(MASTER_SMOOTHING, sample_rate),
            gain: 0.0,
            gain_target: OUTPUT_GAIN,
            gain_coeff: sample_coeff(GAIN_SMOOTHING, sample_rate),
            left: DcBlocker::default(),
            right: DcBlocker::default(),
        }
    }

    fn apply(&mut self, frame: &mut Frame) {
        self.fade = (self.fade + self.fade_step).min(1.0);
        self.master += (self.master_target - self.master) * self.master_coeff;
        self.gain += (self.gain_target - self.gain) * self.gain_coeff;
        let level = self.gain * self.master * self.fade;
        frame.left = self.left.run(frame.left * level).tanh();
        frame.right = self.right.run(frame.right * level).tanh();
    }
}
