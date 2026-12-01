//! Demo: a moving gradient with a white square that follows the mouse, plus a 440 Hz sine.

use std::f64::consts::TAU;

use anyhow::Result;
use frontend::{App, AudioOut, Input};

const WIDTH: u32 = 320;
const HEIGHT: u32 = 240;
const SCALE: u32 = 3;
const TONE_HZ: f32 = 440.0;
const TONE_AMPLITUDE: f32 = 0.2;
/// Keep roughly this much audio queued ahead of playback.
const TARGET_QUEUE_SECONDS: f32 = 0.05;

struct Demo {
    audio: AudioOut,
    frame_no: u32,
    phase: f64,
}

impl Demo {
    /// Push enough sine samples to keep about `TARGET_QUEUE_SECONDS` queued.
    fn feed_audio(&mut self) {
        let rate = f64::from(self.audio.sample_rate());
        let target_frames = (rate * f64::from(TARGET_QUEUE_SECONDS)) as usize;
        let missing = target_frames.saturating_sub(self.audio.queued_frames());
        let mut buf = Vec::with_capacity(missing * 2);
        for _ in 0..missing {
            let s = ((self.phase * TAU).sin() * f64::from(TONE_AMPLITUDE)) as f32;
            buf.extend_from_slice(&[s, s]);
            self.phase = (self.phase + f64::from(TONE_HZ) / rate).fract();
        }
        self.audio.push(&buf);
    }
}

impl App for Demo {
    fn size(&self) -> (u32, u32) {
        (WIDTH, HEIGHT)
    }

    fn title(&self) -> String {
        "frontend demo".into()
    }

    fn frame(&mut self, fb: &mut [u32], input: &Input) {
        self.frame_no = self.frame_no.wrapping_add(1);
        let t = self.frame_no;
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let r = (x + t) & 0xFF;
                let g = (y * 2) & 0xFF;
                let b = (x ^ y).wrapping_add(t) & 0xFF;
                fb[(y * WIDTH + x) as usize] = (r << 16) | (g << 8) | b;
            }
        }
        let (mx, my) = input.mouse.unwrap_or((WIDTH / 2, HEIGHT / 2));
        for y in my.saturating_sub(8)..(my + 8).min(HEIGHT) {
            for x in mx.saturating_sub(8)..(mx + 8).min(WIDTH) {
                fb[(y * WIDTH + x) as usize] = 0x00FF_FFFF;
            }
        }
        self.feed_audio();
    }
}

fn main() -> Result<()> {
    let audio = AudioOut::open(48_000)?;
    println!("audio: {} Hz", audio.sample_rate());
    frontend::run(
        Demo {
            audio,
            frame_no: 0,
            phase: 0.0,
        },
        SCALE,
    )
}
