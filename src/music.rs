//! Generative ambient: detuned pad chords over common minor progressions,
//! a sub bass, sparse pentatonic bells, a dotted-eighth echo and a small
//! Schroeder reverb.

use std::{
    f32::consts::TAU,
    sync::{Arc, Mutex},
};

use crate::{
    math::{lpc, noise::WhiteNoise},
    sound::{
        SoundPass,
        dsp::{Delay, Svf},
    },
};

const ROOT: f32 = 110.0;
const BPM: f32 = 58.0;
const BEAT: f32 = 60.0 / BPM;
const STEP: f32 = BEAT * 0.5;
const STEPS: usize = 16;

const MINOR: [i32; 7] = [0, 2, 3, 5, 7, 8, 10];
const PENTA: [i32; 5] = [0, 3, 5, 7, 10];

/// i-VI-III-VII, i-iv-VII-III, i-VII-VI-v, VI-III-VII-i, i-III-VI-iv.
const PROGRESSIONS: [&[usize]; 5] = [
    &[0, 5, 2, 6],
    &[0, 3, 6, 2],
    &[0, 6, 5, 4],
    &[5, 2, 6, 0],
    &[0, 2, 5, 3],
];

const GAIN_SMOOTHING: f32 = 0.25;
const REVERB_SEND: f32 = 0.42;
const REVERB_RETURN: f32 = 0.5;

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
    conductor: Conductor,
    pad: Pad,
    bass: Bass,
    bells: Bells,
    echo: Delay,
    space: Space,
    gain: f32,
    gain_target: f32,
}

impl Inner {
    fn new() -> Self {
        Self {
            conductor: Conductor::new(),
            pad: Pad::new(),
            bass: Bass::new(),
            bells: Bells::new(),
            echo: Delay::new(BEAT * 0.75, 0.45, 0.35),
            space: Space::new(),
            gain: 0.0,
            gain_target: 0.0,
        }
    }

    fn frame(&mut self, dt: f32) -> (f32, f32) {
        let tick = self.conductor.tick(dt);
        if let Some(chord) = tick.chord {
            self.pad.play(chord.notes);
            self.bass.play(chord.bass);
        }
        if let Some(note) = tick.bell {
            self.bells.trigger(note);
        }

        let (pad_left, pad_right) = self.pad.frame(dt);
        let bass = self.bass.frame(dt);
        let (bell_left, bell_right) = self.bells.frame(dt);
        let (bell_left, bell_right) = self.echo.frame(bell_left, bell_right, dt);

        let (wet_left, wet_right) = self.space.frame(
            (pad_left + bell_left) * REVERB_SEND,
            (pad_right + bell_right) * REVERB_SEND,
            dt,
        );

        let left = pad_left * 0.85 + bass + bell_left * 0.9 + wet_left * REVERB_RETURN;
        let right = pad_right * 0.85 + bass + bell_right * 0.9 + wet_right * REVERB_RETURN;

        self.gain += (self.gain_target - self.gain) * lpc(dt, GAIN_SMOOTHING);
        (left * self.gain, right * self.gain)
    }
}

struct Chord {
    notes: [i32; 4],
    bass: i32,
}

#[derive(Default)]
struct Tick {
    chord: Option<Chord>,
    bell: Option<Note>,
}

struct Conductor {
    rng: WhiteNoise,
    clock: f32,
    step: usize,
    started: bool,
    progression: usize,
    chord: usize,
    notes: [i32; 4],
    motif: [Option<i32>; STEPS],
}

impl Conductor {
    fn new() -> Self {
        let mut this = Self {
            rng: WhiteNoise::new(0x5eed_1a7e),
            clock: 0.0,
            step: 0,
            started: false,
            progression: 0,
            chord: 0,
            notes: [0; 4],
            motif: [None; STEPS],
        };
        this.progression = this.pick(PROGRESSIONS.len());
        this.notes = initial_voicing(PROGRESSIONS[this.progression][0]);
        this.motif = this.compose();
        this
    }

    fn tick(&mut self, dt: f32) -> Tick {
        self.clock -= dt;
        if self.clock > 0.0 {
            return Tick::default();
        }
        self.clock += STEP;

        let mut tick = Tick::default();

        if self.step == 0 {
            if self.started {
                self.chord += 1;
                if self.chord >= PROGRESSIONS[self.progression].len() {
                    let next = self.pick(PROGRESSIONS.len());
                    self.progression = if next == self.progression {
                        (next + 1) % PROGRESSIONS.len()
                    } else {
                        next
                    };
                    self.chord = 0;
                    self.motif = self.compose();
                }
                self.notes = voicing(self.notes, PROGRESSIONS[self.progression][self.chord]);
            }
            self.started = true;
            tick.chord = Some(Chord {
                notes: self.notes,
                bass: root_semitone(PROGRESSIONS[self.progression][self.chord]),
            });
        }

        if let Some(degree) = self.motif[self.step] {
            let mut semi = penta(degree);
            if tick.chord.is_some() {
                semi = snap(semi, &self.notes);
            }
            if self.chance(0.12) {
                semi += 12;
            }
            tick.bell = Some(Note {
                freq: freq(semi as f32),
                pan: self.signed() * 0.6,
                velocity: 0.6 + 0.2 * self.chance(0.6) as u8 as f32,
            });
        }

        self.step = (self.step + 1) % STEPS;
        tick
    }

    fn compose(&mut self) -> [Option<i32>; STEPS] {
        let mut motif = [None; STEPS];
        let mut degree = 6 + self.pick(4) as i32;
        for step in 0..STEPS {
            let accent = if step % 4 == 0 {
                0.45
            } else if step % 2 == 0 {
                0.22
            } else {
                0.12
            };
            if self.chance(accent) {
                let motion = [-2, -1, -1, 0, 1, 1, 2][self.pick(7)];
                degree = (degree + motion).clamp(3, 11);
                motif[step] = Some(degree);
            }
        }
        if motif.iter().flatten().count() < 2 {
            motif[0] = Some(degree);
            motif[STEPS / 2] = Some((degree + 1).clamp(3, 11));
        }
        motif
    }

    fn pick(&mut self, n: usize) -> usize {
        (((self.rng.next() * 0.5 + 0.5) * n as f32) as usize).min(n - 1)
    }

    fn chance(&mut self, p: f32) -> bool {
        self.rng.next() * 0.5 + 0.5 < p
    }

    fn signed(&mut self) -> f32 {
        self.rng.next()
    }
}

struct Note {
    freq: f32,
    pan: f32,
    velocity: f32,
}

fn freq(semi: f32) -> f32 {
    ROOT * 2.0_f32.powf(semi / 12.0)
}

fn penta(degree: i32) -> i32 {
    PENTA[degree.rem_euclid(5) as usize] + 12 * degree.div_euclid(5)
}

fn scale(degree: usize) -> i32 {
    MINOR[degree % 7] + 12 * (degree / 7) as i32
}

fn root_semitone(degree: usize) -> i32 {
    let pc = MINOR[degree % 7];
    if pc > 6 { pc - 12 } else { pc }
}

fn initial_voicing(degree: usize) -> [i32; 4] {
    [0, 2, 4, 6].map(|k| scale(degree + k) + 12)
}

fn voicing(previous: [i32; 4], degree: usize) -> [i32; 4] {
    let tones = [0, 2, 4, 6].map(|k| scale(degree + k).rem_euclid(12));
    let mut best = previous;
    let mut best_cost = i32::MAX;
    for a in 0..4 {
        for b in 0..4 {
            if b == a {
                continue;
            }
            for c in 0..4 {
                if c == a || c == b {
                    continue;
                }
                let order = [a, b, c, 6 - a - b - c];
                let mut notes = [0; 4];
                let mut cost = 0;
                for (slot, &tone) in order.iter().enumerate() {
                    let pc = tones[tone];
                    let base = (previous[slot] - pc).div_euclid(12) * 12 + pc;
                    let note =
                        if (previous[slot] - base).abs() <= (base + 12 - previous[slot]).abs() {
                            base
                        } else {
                            base + 12
                        };
                    notes[slot] = note;
                    cost += (note - previous[slot]).abs();
                }
                for i in 0..4 {
                    for j in i + 1..4 {
                        if notes[i] > notes[j] {
                            cost += 3;
                        }
                    }
                }
                if cost < best_cost {
                    best_cost = cost;
                    best = notes;
                }
            }
        }
    }
    let mean = best.iter().sum::<i32>() as f32 / best.len() as f32;
    if mean > 28.0 {
        best.iter_mut().for_each(|note| *note -= 12);
    } else if mean < 12.0 {
        best.iter_mut().for_each(|note| *note += 12);
    }
    best
}

fn snap(semi: i32, chord: &[i32; 4]) -> i32 {
    chord
        .iter()
        .map(|tone| {
            let pc = tone.rem_euclid(12);
            let base = (semi - pc).div_euclid(12) * 12 + pc;
            if (semi - base).abs() <= (base + 12 - semi).abs() {
                base
            } else {
                base + 12
            }
        })
        .min_by_key(|tone| (*tone - semi).abs())
        .unwrap()
}

const PAD_VOICES: usize = 4;
const PAD_ATTACK: f32 = 1.7;
const PAD_RELEASE: f32 = 2.4;
const PAD_LEVEL: f32 = 0.23;
const PAD_DETUNE: [f32; 4] = [0.0042, 0.0029, 0.0051, 0.0034];
const PAD_PAN: [f32; 4] = [-0.78, -0.26, 0.26, 0.78];
const PAD_START: [f32; 4] = [0.0, 0.31, 0.67, 0.89];

struct Pad {
    banks: [[PadVoice; PAD_VOICES]; 2],
    bank: usize,
}

impl Pad {
    fn new() -> Self {
        Self {
            banks: std::array::from_fn(|_| std::array::from_fn(|_| PadVoice::new())),
            bank: 1,
        }
    }

    fn play(&mut self, notes: [i32; 4]) {
        let next = (self.bank + 1) % 2;
        for (index, (voice, note)) in self.banks[next].iter_mut().zip(notes).enumerate() {
            voice.trigger(note, index);
        }
        for voice in &mut self.banks[self.bank] {
            voice.release();
        }
        self.bank = next;
    }

    fn frame(&mut self, dt: f32) -> (f32, f32) {
        let mut left = 0.0;
        let mut right = 0.0;
        for bank in &mut self.banks {
            for (index, voice) in bank.iter_mut().enumerate() {
                let sample = voice.frame(index, dt);
                left += sample * (1.0 - PAD_PAN[index]) * 0.5;
                right += sample * (1.0 + PAD_PAN[index]) * 0.5;
            }
        }
        (left, right)
    }
}

struct PadVoice {
    phase: [f32; 2],
    freq: f32,
    gain: f32,
    gate: bool,
    lfo: f32,
    filter_clock: f32,
    filter: Svf,
}

impl PadVoice {
    fn new() -> Self {
        Self {
            phase: [0.0; 2],
            freq: 0.0,
            gain: 0.0,
            gate: false,
            lfo: 0.0,
            filter_clock: 0.0,
            filter: Svf::default(),
        }
    }

    fn trigger(&mut self, note: i32, index: usize) {
        self.freq = freq(note as f32);
        self.gate = true;
        self.phase = [PAD_START[index], (PAD_START[index] + 0.5).fract()];
    }

    fn release(&mut self) {
        self.gate = false;
    }

    fn frame(&mut self, index: usize, dt: f32) -> f32 {
        if !self.gate && self.gain < 1.0e-4 {
            return 0.0;
        }

        let target = if self.gate { 1.0 } else { 0.0 };
        self.gain +=
            (target - self.gain) * lpc(dt, if self.gate { PAD_ATTACK } else { PAD_RELEASE });
        self.lfo = (self.lfo + 0.07 * dt).fract();

        let cutoff = 380.0 + 1500.0 * self.gain + 320.0 * (self.lfo * TAU).sin();
        self.filter_clock -= dt;
        if self.filter_clock <= 0.0 {
            self.filter_clock += 0.004;
            self.filter.set(cutoff, 0.9, dt);
        }

        let detune = PAD_DETUNE[index];
        let inc = [
            self.freq * (1.0 + detune) * dt,
            self.freq * (1.0 - detune) * dt,
        ];
        for (phase, inc) in self.phase.iter_mut().zip(inc) {
            *phase += inc;
            if *phase >= 1.0 {
                *phase -= 1.0;
            }
        }
        let tone = (saw(self.phase[0], inc[0]) + saw(self.phase[1], inc[1])) * 0.5;
        let (low, _, _) = self.filter.run(tone);
        low * self.gain * PAD_LEVEL
    }
}

fn saw(phase: f32, inc: f32) -> f32 {
    let mut value = 2.0 * phase - 1.0;
    if phase < inc {
        let t = phase / inc;
        value -= t + t - t * t - 1.0;
    } else if phase > 1.0 - inc {
        let t = (phase - 1.0) / inc;
        value -= t * t + t + t + 1.0;
    }
    value
}

const BASS_LEVEL: f32 = 0.17;

struct Bass {
    phase: f32,
    freq: f32,
    target: f32,
    gain: f32,
}

impl Bass {
    fn new() -> Self {
        Self {
            phase: 0.0,
            freq: 0.0,
            target: 0.0,
            gain: 0.0,
        }
    }

    fn play(&mut self, note: i32) {
        self.target = freq(note as f32);
        if self.freq == 0.0 {
            self.freq = self.target;
        }
        self.gain *= 0.72;
    }

    fn frame(&mut self, dt: f32) -> f32 {
        self.freq += (self.target - self.freq) * lpc(dt, 0.12);
        self.gain += (BASS_LEVEL - self.gain) * lpc(dt, 0.3);
        self.phase = (self.phase + self.freq * dt).fract();
        let phase = self.phase * TAU;
        (phase.sin() + 0.2 * (phase * 2.0).sin() + 0.1 * (phase * 3.0).sin()) * self.gain
    }
}

const BELL_VOICES: usize = 5;
const BELL_ATTACK: f32 = 0.015;
const BELL_DECAY: f32 = 2.8;
const BELL_LEVEL: f32 = 0.24;

struct Bells {
    voices: [Bell; BELL_VOICES],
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
        self.next = (slot + 1) % BELL_VOICES;
        self.voices[slot].trigger(note);
    }

    fn frame(&mut self, dt: f32) -> (f32, f32) {
        let mut left = 0.0;
        let mut right = 0.0;
        for voice in &mut self.voices {
            let sample = voice.frame(dt);
            left += sample * (1.0 - voice.pan) * 0.5;
            right += sample * (1.0 + voice.pan) * 0.5;
        }
        (left, right)
    }
}

struct Bell {
    phase: f32,
    step: f32,
    age: f32,
    pan: f32,
    velocity: f32,
    active: bool,
}

impl Bell {
    fn new() -> Self {
        Self {
            phase: 0.0,
            step: 0.0,
            age: 0.0,
            pan: 0.0,
            velocity: 0.0,
            active: false,
        }
    }

    fn trigger(&mut self, note: Note) {
        self.phase = 0.0;
        self.step = note.freq;
        self.age = 0.0;
        self.pan = note.pan;
        self.velocity = note.velocity;
        self.active = true;
    }

    fn frame(&mut self, dt: f32) -> f32 {
        if !self.active {
            return 0.0;
        }

        self.age += dt;
        let decay = (-self.age / BELL_DECAY).exp();
        if decay < 1.0e-4 {
            self.active = false;
            return 0.0;
        }

        let attack = (self.age / BELL_ATTACK).min(1.0);
        self.phase = (self.phase + self.step * dt).fract();
        let phase = self.phase * TAU;
        let tone = phase.sin() + 0.3 * (phase * 2.0).sin() + 0.08 * (phase * 3.0).sin();
        tone * attack * decay * self.velocity * BELL_LEVEL
    }
}

const COMB_TIMES: [[f32; 4]; 2] = [
    [0.0297, 0.0371, 0.0411, 0.0437],
    [0.0313, 0.0361, 0.0409, 0.0449],
];
const AP_TIMES: [[f32; 2]; 2] = [[0.0050, 0.0017], [0.0057, 0.0019]];

struct Space {
    chains: [Chain; 2],
}

impl Space {
    fn new() -> Self {
        Self {
            chains: [Chain::new(0), Chain::new(1)],
        }
    }

    fn frame(&mut self, left: f32, right: f32, dt: f32) -> (f32, f32) {
        (
            self.chains[0].frame(left, dt),
            self.chains[1].frame(right, dt),
        )
    }
}

struct Chain {
    combs: [Comb; 4],
    aps: [Allpass; 2],
}

impl Chain {
    fn new(side: usize) -> Self {
        Self {
            combs: std::array::from_fn(|i| Comb::new(COMB_TIMES[side][i])),
            aps: std::array::from_fn(|i| Allpass::new(AP_TIMES[side][i])),
        }
    }

    fn frame(&mut self, input: f32, dt: f32) -> f32 {
        let sum: f32 = self
            .combs
            .iter_mut()
            .map(|comb| comb.frame(input, dt))
            .sum();
        let mut out = sum * 0.25;
        for ap in &mut self.aps {
            out = ap.frame(out, dt);
        }
        out
    }
}

struct Comb {
    buf: Vec<f32>,
    pos: usize,
    time: f32,
    feedback: f32,
    damp: f32,
    store: f32,
}

impl Comb {
    fn new(time: f32) -> Self {
        Self {
            buf: Vec::new(),
            pos: 0,
            time,
            feedback: 0.84,
            damp: 0.32,
            store: 0.0,
        }
    }

    fn frame(&mut self, input: f32, dt: f32) -> f32 {
        let len = ((self.time / dt) as usize).max(1);
        self.buf.resize(len, 0.0);
        if self.pos >= len {
            self.pos = 0;
        }

        let out = self.buf[self.pos];
        self.store = out * (1.0 - self.damp) + self.store * self.damp;
        self.buf[self.pos] = input + self.store * self.feedback;
        self.pos = (self.pos + 1) % len;
        out
    }
}

struct Allpass {
    buf: Vec<f32>,
    pos: usize,
    time: f32,
}

impl Allpass {
    fn new(time: f32) -> Self {
        Self {
            buf: Vec::new(),
            pos: 0,
            time,
        }
    }

    fn frame(&mut self, input: f32, dt: f32) -> f32 {
        let len = ((self.time / dt) as usize).max(1);
        self.buf.resize(len, 0.0);
        if self.pos >= len {
            self.pos = 0;
        }

        let delayed = self.buf[self.pos];
        let out = delayed - input * 0.5;
        self.buf[self.pos] = input + delayed * 0.5;
        self.pos = (self.pos + 1) % len;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sound::{Frame, FrameInfo, SoundPass};
    use smallvec::SmallVec;

    #[test]
    fn render_is_finite_and_audible() {
        let music = Music::new();
        music.write(0.5);
        let mut spass = SoundPass {
            ops: SmallVec::new(),
        };
        music.emit(&mut spass);

        let dt = 1.0 / 22_050.0;
        let mut peak = 0.0_f32;
        let mut energy = 0.0_f64;
        for _ in 0..22_050 * 8 {
            let mut frame = Frame {
                left: 0.0,
                right: 0.0,
            };
            let info = FrameInfo { dt };
            for op in &mut spass.ops {
                op(&mut frame, &info);
            }
            let value = frame.left.abs().max(frame.right.abs());
            assert!(value.is_finite());
            peak = peak.max(value);
            energy += (frame.left as f64).powi(2) + (frame.right as f64).powi(2);
        }
        let rms = (energy / (22_050.0 * 8.0 * 2.0)).sqrt();
        assert!(peak > 0.02 && peak < 2.0, "peak {peak}");
        assert!(rms > 0.005, "rms {rms}");
    }
}
