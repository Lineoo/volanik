use std::sync::{Arc, Mutex};

use crate::{
    math::lpc,
    sound::{Frame, FrameInfo, SoundPass, SoundSettings, dsp::DcBlocker},
};

const FADE_SECONDS: f32 = 0.6;
const MASTER_SMOOTHING: f32 = 0.15;
const GAIN_SMOOTHING: f32 = 0.35;
const OUTPUT_GAIN: f32 = 0.9;

pub struct Synth {
    inner: Arc<Mutex<Inner>>,
}

impl Synth {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner::new())),
        }
    }

    pub fn apply(&self, spass: &mut SoundPass) {
        let inner = self.inner.clone();
        spass.ops.push(Box::new(move |frame, info| {
            let mut inner = inner.lock().unwrap();
            inner.apply(frame, info);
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
    master: f32,
    master_target: f32,
    gain: f32,
    gain_target: f32,
    left: DcBlocker,
    right: DcBlocker,
}

impl Inner {
    fn new() -> Self {
        Self {
            fade: 0.0,
            master: 0.0,
            master_target: 0.0,
            gain: 0.0,
            gain_target: OUTPUT_GAIN,
            left: DcBlocker::default(),
            right: DcBlocker::default(),
        }
    }

    fn apply(&mut self, frame: &mut Frame, info: &FrameInfo) {
        self.fade = (self.fade + (info.dt / FADE_SECONDS)).min(1.0);
        self.master += (self.master_target - self.master) * lpc(info.dt, MASTER_SMOOTHING);
        self.gain += (self.gain_target - self.gain) * lpc(info.dt, GAIN_SMOOTHING);
        let level = self.gain * self.master * self.fade;
        frame.left = self.left.run(frame.left * level).tanh();
        frame.right = self.right.run(frame.right * level).tanh();
    }
}
