//! Procedural ambient sound: a cpal output stream fed by the wind patch.

mod dsp;
pub mod synth;
pub mod wind;

use std::sync::mpsc;

use cpal::{
    Device, FromSample, I24, SampleFormat, SizedSample, Stream, StreamConfig, U24,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};

const MIN_DT: f32 = 1.0e-3;
const FADE_SECONDS: f32 = 0.6;
const MASTER_SMOOTHING: f32 = 0.15;
const GAIN_SMOOTHING: f32 = 0.35;
const OUTPUT_GAIN: f32 = 0.9;
const MIN_SAMPLE_RATE: f32 = 8_000.0;

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct SoundSettings {
    pub master: f32,
    pub muted: bool,
}

impl Default for SoundSettings {
    fn default() -> Self {
        Self {
            master: 0.6,
            muted: false,
        }
    }
}

pub struct Sound {
    _stream: Stream,
    device: Device,
    config: StreamConfig,
    tx: mpsc::Sender<SoundPass>,
}

#[derive(Debug, Clone, Copy)]
pub struct SoundKit<'s> {
    pub device: &'s Device,
    pub config: &'s StreamConfig,
}

impl Sound {
    pub fn new() -> Self {
        let host = cpal::default_host();
        let device = host.default_output_device().unwrap();
        let supported = device.default_output_config().unwrap();

        let config = supported.config();
        let format = supported.sample_format();

        log::info!(
            "audio: {}, {} Hz, {} ch, {format:?}",
            device,
            config.sample_rate,
            config.channels
        );

        let (tx, rx) = mpsc::channel();
        let _stream = match format {
            SampleFormat::I8 => stream::<i8>(&config, &device, rx),
            SampleFormat::I16 => stream::<i16>(&config, &device, rx),
            SampleFormat::I24 => stream::<I24>(&config, &device, rx),
            SampleFormat::I32 => stream::<i32>(&config, &device, rx),
            SampleFormat::I64 => stream::<i64>(&config, &device, rx),
            SampleFormat::U8 => stream::<u8>(&config, &device, rx),
            SampleFormat::U16 => stream::<u16>(&config, &device, rx),
            SampleFormat::U24 => stream::<U24>(&config, &device, rx),
            SampleFormat::U32 => stream::<u32>(&config, &device, rx),
            SampleFormat::U64 => stream::<u64>(&config, &device, rx),
            SampleFormat::F32 => stream::<f32>(&config, &device, rx),
            SampleFormat::F64 => stream::<f64>(&config, &device, rx),
            _ => panic!("不支持的采样格式: {format:?}"),
        };

        _stream.play().unwrap();

        Sound {
            _stream,
            device,
            config,
            tx,
        }
    }

    pub fn play(&self, f: impl FnOnce(&mut SoundPass)) {
        let mut spass = SoundPass { ops: Vec::new() };
        f(&mut spass);
        self.tx.send(spass).unwrap();
    }

    pub fn kit(&self) -> SoundKit<'_> {
        SoundKit {
            device: &self.device,
            config: &self.config,
        }
    }
}

type SoundFunc = Box<dyn FnMut(&mut Frame, &FrameInfo) + Send>;

pub struct SoundPass {
    ops: Vec<SoundFunc>,
}

struct FrameInfo {
    sample_rate: f32,
}

struct Frame {
    left: f32,
    right: f32,
}

fn stream<T: SizedSample + FromSample<f32>>(
    config: &StreamConfig,
    device: &Device,
    rx: mpsc::Receiver<SoundPass>,
) -> Stream {
    let channels = config.channels as usize;
    let sample_rate = config.sample_rate as f32;
    let mut spass = None;
    let stream = device.build_output_stream(
        *config,
        move |buf, _info| {
            while let Ok(new_pass) = rx.try_recv() {
                spass = Some(new_pass);
            }

            let Some(spass) = &mut spass else {
                return;
            };

            for chunk in buf.chunks_mut(channels) {
                let mut frame = Frame {
                    left: 0.0,
                    right: 0.0,
                };
                let info = FrameInfo { sample_rate };
                for op in &mut spass.ops {
                    op(&mut frame, &info);
                }

                let (l, r) = (frame.left, frame.right);
                match channels {
                    1 => {
                        chunk[0] = T::from_sample((l + r) * 0.5);
                    }
                    2 => {
                        chunk[0] = T::from_sample(l);
                        chunk[1] = T::from_sample(r);
                    }
                    3.. => {
                        chunk[0] = T::from_sample(l);
                        chunk[1] = T::from_sample(r);
                        // other channels will be 0
                    }
                    0 => unimplemented!(),
                }
            }
        },
        |error| log::error!("audio stream: {error}"),
        None,
    );

    stream.unwrap()
}
