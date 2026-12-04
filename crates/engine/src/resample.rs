//! Host-rate conversion of the engine's 44.1 kHz frames.
//!
//! Only [`HostResampler::render`] runs on the audio thread. It uses `rubato`'s
//! `process_into_buffer`, which writes into preallocated buffers, so it does not allocate once the
//! resampler is built in `initialize`. The sinc-free polynomial (cubic) mode is used because it is
//! cheap and its latency is a few host frames.

use std::collections::VecDeque;

use audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Async, FixedAsync, PolynomialDegree, Resampler};
use crate::AudioPort;

/// Rate of the engine's frames.
pub const ENGINE_RATE: f64 = 44_100.0;
/// Engine frames per resampler call (the fixed input size).
const CHUNK: usize = 256;

/// Converts engine frames to the host sample rate.
pub struct HostResampler {
    inner: Async<f32>,
    /// Engine frames for the next call.
    input: Vec<[f32; 2]>,
    /// Interleaved output of one call.
    output: Vec<f32>,
    /// Output frames per call at most.
    max_out: usize,
    /// Converted interleaved samples not yet handed to the host.
    fifo: VecDeque<f32>,
}

impl HostResampler {
    /// Build the converter for `host_rate`. `max_block` is the largest host buffer that will be
    /// rendered. Allocates; call it outside the audio thread.
    ///
    /// # Errors
    /// Fails if `rubato` rejects the rate ratio.
    pub fn new(host_rate: f64, max_block: usize) -> Result<Self, String> {
        let ratio = host_rate / ENGINE_RATE;
        let inner = Async::<f32>::new_poly(ratio, 1.1, PolynomialDegree::Cubic, CHUNK, 2, FixedAsync::Input)
            .map_err(|e| e.to_string())?;
        let max_out = inner.output_frames_max();
        Ok(Self {
            inner,
            input: vec![[0.0; 2]; CHUNK],
            output: vec![0.0; 2 * max_out],
            max_out,
            fifo: VecDeque::with_capacity(2 * (max_block + max_out + CHUNK)),
        })
    }

    /// Frames of delay the converter adds, in host frames.
    #[must_use]
    pub fn delay_frames(&self) -> usize {
        self.inner.output_delay()
    }

    /// Fill `out` with host-rate frames, pulling engine frames as needed. Missing engine frames are
    /// silence (and count as an underrun in the port).
    pub fn render(&mut self, audio: &mut AudioPort, out: &mut [[f32; 2]]) {
        let want = 2 * out.len();
        while self.fifo.len() < want {
            audio.pop_frames(&mut self.input);
            let (Ok(input), Ok(mut output)) = (
                InterleavedSlice::new(self.input.as_flattened(), 2, CHUNK),
                InterleavedSlice::new_mut(&mut self.output, 2, self.max_out),
            ) else {
                break;
            };
            let Ok((_, frames)) = self.inner.process_into_buffer(&input, &mut output, None) else {
                break;
            };
            self.fifo.extend(self.output[..2 * frames].iter().copied());
        }
        for frame in out.iter_mut() {
            *frame = [self.fifo.pop_front().unwrap_or(0.0), self.fifo.pop_front().unwrap_or(0.0)];
        }
    }
}

/// Converts host-rate stereo external audio input frames into 44.1 kHz engine frames and pushes
/// them into [`AudioPort::push_input_frames`]. Allocation-free once constructed in `initialize`.
pub struct InputResampler {
    inner: Async<f32>,
    in_fifo: VecDeque<[f32; 2]>,
    in_chunk: Vec<[f32; 2]>,
    out_interleaved: Vec<f32>,
    out_frames: Vec<[f32; 2]>,
    max_out: usize,
}

impl InputResampler {
    /// Build the input converter from `host_rate` to 44.1 kHz. Allocates; call outside audio thread.
    ///
    /// # Errors
    /// Fails if `rubato` rejects the rate ratio.
    pub fn new(host_rate: f64, max_block: usize) -> Result<Self, String> {
        let ratio = ENGINE_RATE / host_rate;
        let inner = Async::<f32>::new_poly(ratio, 1.1, PolynomialDegree::Cubic, CHUNK, 2, FixedAsync::Input)
            .map_err(|e| e.to_string())?;
        let max_out = inner.output_frames_max();
        Ok(Self {
            inner,
            in_fifo: VecDeque::with_capacity(max_block + CHUNK * 2),
            in_chunk: vec![[0.0; 2]; CHUNK],
            out_interleaved: vec![0.0; 2 * max_out],
            out_frames: vec![[0.0; 2]; max_out],
            max_out,
        })
    }

    /// Push host-rate stereo input frames and forward resampled 44.1 kHz frames to `audio`.
    /// Never allocates.
    pub fn push(&mut self, audio: &mut AudioPort, input: &[[f32; 2]]) {
        for &frame in input {
            if self.in_fifo.len() == self.in_fifo.capacity() {
                let _ = self.in_fifo.pop_front();
            }
            self.in_fifo.push_back(frame);
        }
        while self.in_fifo.len() >= CHUNK {
            for slot in &mut self.in_chunk {
                *slot = self.in_fifo.pop_front().unwrap_or([0.0; 2]);
            }
            let (Ok(in_buf), Ok(mut out_buf)) = (
                InterleavedSlice::new(self.in_chunk.as_flattened(), 2, CHUNK),
                InterleavedSlice::new_mut(&mut self.out_interleaved, 2, self.max_out),
            ) else {
                break;
            };
            let Ok((_, frames)) = self.inner.process_into_buffer(&in_buf, &mut out_buf, None) else {
                break;
            };
            for i in 0..frames {
                self.out_frames[i] = [self.out_interleaved[i * 2], self.out_interleaved[i * 2 + 1]];
            }
            audio.push_input_frames(&self.out_frames[..frames]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[global_allocator]
    static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

    #[test]
    #[allow(clippy::cast_precision_loss, reason = "a test signal")]
    fn render_does_not_allocate() {
        let (mut port, mut tx) = AudioPort::detached(1 << 16);
        for i in 0..40_000u32 {
            let _ = tx.push([(i as f32 * 0.05).sin(), 0.25]);
        }
        let mut r = HostResampler::new(48_000.0, 512).expect("48 kHz ratio");
        let mut out = vec![[0.0f32; 2]; 480];
        assert_no_alloc::assert_no_alloc(|| {
            for _ in 0..40 {
                r.render(&mut port, &mut out);
            }
        });
        assert!(out.iter().any(|f| f[0].abs() > 0.01), "resampled output should carry the input");
    }

    #[test]
    #[allow(clippy::cast_precision_loss, reason = "a test signal")]
    fn input_resampler_push_does_not_allocate() {
        let (mut port, _tx) = AudioPort::detached(1 << 16);
        let mut r = InputResampler::new(48_000.0, 512).expect("48 kHz input ratio");
        let block: Vec<[f32; 2]> = (0..480).map(|i| [(i as f32 * 0.05).sin(), 0.25]).collect();
        assert_no_alloc::assert_no_alloc(|| {
            for _ in 0..20 {
                r.push(&mut port, &block);
            }
        });
    }
}
