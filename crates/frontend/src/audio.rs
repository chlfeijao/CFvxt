//! Stereo audio output backed by cpal, fed from a shared sample queue.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use anyhow::{Context as _, Result, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig, SupportedStreamConfig};

/// Interleaved stereo sample queue shared between the caller and the cpal callback.
type Queue = Arc<Mutex<VecDeque<f32>>>;

/// Stereo f32 audio output.
///
/// The producer side calls [`AudioOut::push`]; the cpal callback pops samples on the audio
/// thread. Underruns play silence and overflow drops the oldest queued samples. The queue
/// holds at most about 0.5 s of audio.
///
/// `AudioOut` owns a `cpal::Stream`, which is not `Send` on every platform. Create it and call
/// `push` on the thread that opened it (in the demo, the main thread that runs the event loop).
pub struct AudioOut {
    /// Keeps the output stream alive; dropping it stops playback.
    _stream: cpal::Stream,
    queue: Queue,
    sample_rate: u32,
    /// Queue capacity in interleaved samples (even, about 0.5 s of stereo audio).
    capacity: usize,
}

impl AudioOut {
    /// Open the default output device at the requested rate.
    ///
    /// If the device does not support `preferred_rate`, its default rate is used instead; check
    /// [`AudioOut::sample_rate`] for the rate actually in use.
    ///
    /// # Errors
    /// Fails if there is no output device, the device exposes no usable stream format
    /// (`f32` or `i16` with at least two channels), or the stream cannot be built or started.
    pub fn open(preferred_rate: u32) -> Result<Self> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .context("no default audio output device")?;
        let supported = choose_config(&device, preferred_rate)?;
        let sample_rate = supported.sample_rate();
        let format = supported.sample_format();
        let channels = usize::from(supported.channels());
        let config: StreamConfig = supported.config();

        let queue: Queue = Arc::new(Mutex::new(VecDeque::new()));
        let stream = match format {
            SampleFormat::F32 => build_stream::<f32>(&device, &config, &queue, channels)?,
            SampleFormat::I16 => build_stream::<i16>(&device, &config, &queue, channels)?,
            other => bail!("unsupported audio sample format {other:?}"),
        };
        stream.play().context("starting audio stream")?;

        Ok(Self {
            _stream: stream,
            queue,
            sample_rate,
            capacity: (sample_rate as usize) & !1,
        })
    }

    /// Sample rate in Hz of the opened output stream.
    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Queue interleaved stereo frames (L, R, L, R, ...).
    ///
    /// A trailing unpaired sample is ignored. If the queue would exceed its capacity, the
    /// oldest queued samples are dropped. Input longer than the capacity keeps only its newest
    /// samples.
    pub fn push(&self, interleaved: &[f32]) {
        let even_len = interleaved.len() & !1;
        let mut incoming = &interleaved[..even_len];
        if incoming.len() > self.capacity {
            incoming = &incoming[incoming.len() - self.capacity..];
        }
        let mut queue = lock(&self.queue);
        let overflow = (queue.len() + incoming.len())
            .saturating_sub(self.capacity)
            .min(queue.len());
        drop(queue.drain(..overflow));
        queue.extend(incoming.iter().copied());
    }

    /// Stereo frames currently queued, for pacing the producer.
    #[must_use]
    pub fn queued_frames(&self) -> usize {
        lock(&self.queue).len() / 2
    }
}

fn lock(queue: &Queue) -> MutexGuard<'_, VecDeque<f32>> {
    // A panic on another thread cannot leave the sample deque in an invalid state, so a
    // poisoned lock is safe to recover.
    queue.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Pick a stream configuration: the preferred rate if supported, else the device default.
fn choose_config(device: &cpal::Device, preferred_rate: u32) -> Result<SupportedStreamConfig> {
    let ranges = device
        .supported_output_configs()
        .context("querying supported output configs")?;

    let mut best: Option<SupportedStreamConfig> = None;
    for range in ranges {
        let usable = matches!(range.sample_format(), SampleFormat::F32 | SampleFormat::I16)
            && range.channels() >= 2;
        if !usable {
            continue;
        }
        let Some(candidate) = range.try_with_sample_rate(preferred_rate) else {
            continue;
        };
        // Prefer the narrowest layout (stereo) among the ranges that match.
        if best
            .as_ref()
            .is_none_or(|b| candidate.channels() < b.channels())
        {
            best = Some(candidate);
        }
    }
    if let Some(config) = best {
        return Ok(config);
    }
    device
        .default_output_config()
        .context("querying default output config")
}

fn build_stream<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    queue: &Queue,
    channels: usize,
) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let queue = Arc::clone(queue);
    device
        .build_output_stream(
            *config,
            move |out: &mut [T], _info: &cpal::OutputCallbackInfo| {
                let mut queue = lock(&queue);
                for frame in out.chunks_mut(channels) {
                    // Underrun: `unwrap_or` yields silence.
                    let left = queue.pop_front().unwrap_or(0.0);
                    let right = queue.pop_front().unwrap_or(0.0);
                    for (index, sample) in frame.iter_mut().enumerate() {
                        *sample = match index {
                            0 => T::from_sample(left),
                            1 => T::from_sample(right),
                            _ => T::EQUILIBRIUM,
                        };
                    }
                }
            },
            |err| eprintln!("audio stream error: {err}"),
            None,
        )
        .context("building audio output stream")
}
