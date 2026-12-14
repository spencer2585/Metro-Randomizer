//! Audio output: the emu thread pushes core audio in, a cpal stream plays it.
//!
//! Cores produce audio at their own rate (mGBA 65536 Hz, Snes9x 32040 Hz), so we
//! resample to the output device's rate on the way in. The shared queue's fill
//! level is also what the emu thread uses to fine-tune its frame pacing.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

pub struct AudioOut {
    queue: Arc<Mutex<VecDeque<f32>>>, // interleaved stereo at device rate
    pub device_rate: f64,
    // Linear resampler state
    in_rate: f64,
    pos: f64,
    prev: (f32, f32),
}

impl AudioOut {
    /// Start the output stream. Returns None if there's no usable audio device
    /// (the emulator still runs, just silently).
    pub fn start() -> Option<AudioOut> {
        let queue = Arc::new(Mutex::new(VecDeque::<f32>::with_capacity(48_000)));
        let (rate_tx, rate_rx) = std::sync::mpsc::channel::<Option<f64>>();
        let q = queue.clone();

        // cpal streams aren't Send on every platform, so the stream lives on its own thread forever.
        std::thread::Builder::new()
            .name("audio".into())
            .spawn(move || {
                let stream = (|| {
                    let device = cpal::default_host().default_output_device()?;
                    let supported = device.default_output_config().ok()?;
                    let format = supported.sample_format();
                    let config: cpal::StreamConfig = supported.into();
                    let channels = config.channels as usize;
                    let rate = config.sample_rate.0 as f64;
                    let err = |e| eprintln!("audio stream error: {e}");
                    let stream = match format {
                        cpal::SampleFormat::F32 => device
                            .build_output_stream(&config, move |out: &mut [f32], _| fill(&q, out, channels, |v| v), err, None)
                            .ok()?,
                        cpal::SampleFormat::I16 => device
                            .build_output_stream(&config, move |out: &mut [i16], _| fill(&q, out, channels, |v| (v * 32767.0) as i16), err, None)
                            .ok()?,
                        other => {
                            eprintln!("unsupported audio sample format {other:?}");
                            return None;
                        }
                    };
                    stream.play().ok()?;
                    Some((stream, rate))
                })();
                match stream {
                    Some((stream, rate)) => {
                        let _ = rate_tx.send(Some(rate));
                        let _keep = stream;
                        loop {
                            std::thread::park();
                        }
                    }
                    None => {
                        let _ = rate_tx.send(None);
                    }
                }
            })
            .ok()?;

        let device_rate = rate_rx.recv().ok()??;
        Some(AudioOut { queue, device_rate, in_rate: 48_000.0, pos: 0.0, prev: (0.0, 0.0) })
    }

    /// Push one frame's worth of core audio (interleaved stereo i16 at `in_rate`).
    pub fn push(&mut self, samples: &[i16], in_rate: f64) {
        if (in_rate - self.in_rate).abs() > 0.5 {
            self.in_rate = in_rate;
            self.pos = 0.0;
        }
        let step = self.in_rate / self.device_rate;
        let mut q = self.queue.lock().unwrap();
        for frame in samples.chunks_exact(2) {
            let cur = (frame[0] as f32 / 32768.0, frame[1] as f32 / 32768.0);
            while self.pos < 1.0 {
                let t = self.pos as f32;
                q.push_back(self.prev.0 + (cur.0 - self.prev.0) * t);
                q.push_back(self.prev.1 + (cur.1 - self.prev.1) * t);
                self.pos += step;
            }
            self.pos -= 1.0;
            self.prev = cur;
        }
        // Never let latency build past ~200 ms.
        let max = (self.device_rate * 0.2) as usize * 2;
        if q.len() > max {
            let excess = q.len() - max;
            q.drain(..excess - excess % 2);
        }
    }

    /// Buffered audio in seconds.
    pub fn buffered_secs(&self) -> f64 {
        self.queue.lock().unwrap().len() as f64 / 2.0 / self.device_rate
    }

    /// Drop everything queued (used when switching games).
    pub fn clear(&mut self) {
        self.queue.lock().unwrap().clear();
        self.prev = (0.0, 0.0);
        self.pos = 0.0;
    }
}

fn fill<T: Copy + Default>(q: &Mutex<VecDeque<f32>>, out: &mut [T], channels: usize, conv: impl Fn(f32) -> T) {
    let mut q = q.lock().unwrap();
    for frame in out.chunks_mut(channels) {
        let (l, r) = if q.len() >= 2 { (q.pop_front().unwrap(), q.pop_front().unwrap()) } else { (0.0, 0.0) };
        for (i, s) in frame.iter_mut().enumerate() {
            *s = match i {
                0 => conv(l),
                1 => conv(r),
                _ => T::default(),
            };
        }
    }
}
