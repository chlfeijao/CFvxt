//! Diagnostic probe of the DSP audio path in the reference frame order (see `Dsp::probe_frame`):
//! each GRAM input offset `0x00..=0x7F` is driven with each DMA slot stream of a captured run
//! (`--audio-raw`), and the response of every GRAM output `0x80..=0xFF` is reported. The probe
//! works on copies of the chip, so the machine is not changed.

use anyhow::{Context, Result};
use machine::dsp::{Dsp, INPUT_OFFSETS};

/// Frames driven per experiment.
const FRAMES: usize = 1200;
/// GRAM outputs 0x80..=0xFF.
const OUT: usize = 128;

/// Outputs per frame (`out[f][o]`, o = offset - 0x80) with `input` staged at `offset`.
fn run(base: &Dsp, input: Option<(u8, &[i32])>, frames: usize) -> Result<Vec<Vec<f64>>> {
    let mut d = base.duplicate().map_err(anyhow::Error::msg).context("copying the DSP")?;
    let mut out = Vec::with_capacity(frames);
    for f in 0..frames {
        let staged: Vec<(u8, i32)> = match input {
            Some((k, s)) => vec![(k, s[f])],
            None => Vec::new(),
        };
        let o = d.probe_frame(&staged);
        out.push(o.into_iter().map(f64::from).collect());
    }
    Ok(out)
}



/// Run the probe against the DSP of a loaded state with the slot streams of `capture`.
///
/// # Errors
/// Fails if the capture cannot be read or the chip cannot be copied.
pub fn run_probe(dsp: &Dsp, capture: &str) -> Result<()> {
    let bytes = std::fs::read(capture).with_context(|| format!("reading {capture}"))?;
    let words: Vec<i32> = bytes.chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    let frames = (words.len() / 8).min(FRAMES);
    println!("capture {capture}: {} frames, driving {frames}", words.len() / 8);
    let base = run(dsp, None, frames)?;
    let idle: Vec<f64> = (0..OUT)
        .map(|o| (base.iter().map(|x| x[o] * x[o]).sum::<f64>() / frames as f64).sqrt())
        .collect();
    println!("idle RMS of 0xE8 {:.1}, 0xEC {:.1}, max {:.1}", idle[0x68], idle[0x6c], idle.iter().copied().fold(0.0, f64::max));
    // Output inventory with the 8 DMA slots staged at their input offsets (slot j -> INPUT_OFFSETS[j]).
    let streams: Vec<Vec<i32>> = (0..8usize).map(|slot| (0..frames).map(|f| words[f * 8 + slot] >> 8).collect()).collect();
    let mut d = dsp.duplicate().map_err(anyhow::Error::msg)?;
    let mut rec: Vec<Vec<f64>> = Vec::with_capacity(frames);
    for f in 0..frames {
        let inputs: Vec<(u8, i32)> = (0..8usize).map(|j| (INPUT_OFFSETS[j], streams[j][f])).collect();
        let o = d.probe_frame(&inputs);
        rec.push(o.iter().map(|&v| f64::from(v)).collect());
    }
    let peak_rms: Vec<(u32, f64, f64)> = (0..OUT)
        .map(|o| {
            let rms = (rec.iter().map(|x| x[o] * x[o]).sum::<f64>() / frames as f64).sqrt();
            let peak = rec.iter().map(|x| x[o].abs()).fold(0.0, f64::max);
            (0x80 + o as u32, rms, peak)
        })
        .collect();
    for (off, rms, peak) in peak_rms.iter().filter(|x| x.1 > 1.0) {
        println!("out {off:#04x}: rms {rms:.1} peak {peak:.0}");
    }
    for (l, r) in [(0xa0usize, 0xa1usize), (0xa0, 0xa8), (0xa1, 0xa9), (0xa2, 0xaa), (0xe8, 0xec), (0xe8, 0xe9), (0xf0, 0xf4)] {
        let s: f64 = rec.iter().map(|x| (x[l - 0x80] - x[r - 0x80]).powi(2)).sum();
        println!("pair {l:#04x}/{r:#04x}: L-R rms {:.1}", (s / frames as f64).sqrt());
    }
    // Staging combinations: slot streams at chosen offsets, absolute RMS of selected outputs.
    let combos: [(&str, &[(usize, u8)]); 9] = [
        ("slot2@2", &[(2, 2)]),
        ("slot4@4", &[(4, 4)]),
        ("slot5@5", &[(5, 5)]),
        ("slot4@4+slot5@5", &[(4, 4), (5, 5)]),
        ("slot2@2+slot4@4", &[(2, 2), (4, 4)]),
        ("slot2@16", &[(2, 0x10)]),
        ("slot4@16+slot5@17", &[(4, 0x10), (5, 0x11)]),
        ("slot4@4+zero@0", &[(4, 4), (0, 0)]),
        ("slot4@4+zeros@0,1,3,6,7", &[(4, 4), (0, 0), (1, 1), (3, 3), (6, 6), (7, 7)]),
    ];
    for (name, set) in combos {
        let mut d = dsp.duplicate().map_err(anyhow::Error::msg)?;
        let mut acc = vec![0.0f64; OUT];
        for f in 0..frames {
            let inputs: Vec<(u8, i32)> = set.iter().map(|&(slot, k)| (k, words[f * 8 + slot] >> 8)).collect();
            let o = d.probe_frame(&inputs);
            for (a, v) in acc.iter_mut().zip(&o) {
                *a += f64::from(*v) * f64::from(*v);
            }
        }
        let rms: Vec<f64> = acc.iter().map(|a| (a / frames as f64).sqrt()).collect();
        println!("combo {name}: 0xA0 {:.0} 0xA1 {:.0} 0xA8 {:.0} 0xE8 {:.0} 0xEC {:.0} 0xF0 {:.0} max {:.0}", rms[0x20], rms[0x21], rms[0x28], rms[0x68], rms[0x6c], rms[0x70], rms.iter().copied().fold(0.0, f64::max));
    }
    // GRAM input region as loaded: which offsets already hold values.
    let loaded: Vec<(u8, i32)> = (0..0x80u8).map(|k| (k, dsp.read_gram(k))).filter(|x| x.1 != 0).collect();
    println!("loaded GRAM 0x00..0x7f nonzero: {loaded:?}");
    let loaded_out: Vec<(u8, i32)> = (0x80..=0xffu8).map(|k| (k, dsp.read_gram(k))).filter(|x| x.1 != 0).take(40).collect();
    println!("loaded GRAM 0x80..0xff nonzero (first 40): {loaded_out:?}");
    // Whole-frame layouts: all 8 slots written every frame at the offsets of the layout.
    let layouts: [(&str, [u8; 8]); 9] = [
        ("0..7", [0, 1, 2, 3, 4, 5, 6, 7]),
        ("0x10+j", [0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17]),
        ("0x20+j", [0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27]),
        ("0x40+j", [0x40, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47]),
        ("17+2j", [17, 19, 21, 23, 25, 27, 29, 31]),
        ("16+2j", [16, 18, 20, 22, 24, 26, 28, 30]),
        ("240+2j", [240, 242, 244, 246, 248, 250, 252, 254]),
        ("112+2j", [112, 114, 116, 118, 120, 122, 124, 126]),
        ("46-2j", [46, 44, 42, 40, 38, 36, 34, 32]),
    ];
    for (name, offs) in layouts {
        let mut d = dsp.duplicate().map_err(anyhow::Error::msg)?;
        let mut acc = vec![0.0f64; OUT];
        for f in 0..frames {
            let inputs: Vec<(u8, i32)> = (0..8usize).map(|j| (offs[j], words[f * 8 + j] >> 8)).collect();
            let o = d.probe_frame(&inputs);
            for (a, v) in acc.iter_mut().zip(&o) {
                *a += f64::from(*v) * f64::from(*v);
            }
        }
        let rms: Vec<f64> = acc.iter().map(|a| (a / frames as f64).sqrt()).collect();
        let (imax, vmax) = rms.iter().enumerate().fold((0, 0.0), |m, (i, &v)| if v > m.1 { (i, v) } else { m });
        println!("layout {name}: 0xA0 {:.0} 0xE8 {:.0} 0xEC {:.0} 0xF0 {:.0} max {:.0} at {:#04x}", rms[0x20], rms[0x68], rms[0x6c], rms[0x70], vmax, 0x80 + imax);
    }
    // Stereo candidates: pairs that are correlated (same source, different processing), not identical.
    let live: Vec<usize> = (0..OUT).filter(|&o| peak_rms[o].1 > 1000.0).collect();
    let mut pairs: Vec<(f64, usize, usize, f64, f64)> = Vec::new();
    for &a in &live {
        for &b in &live {
            if b <= a { continue; }
            let (mut sab, mut saa, mut sbb, mut sd) = (0.0, 0.0, 0.0, 0.0);
            for x in &rec {
                sab += x[a] * x[b];
                saa += x[a] * x[a];
                sbb += x[b] * x[b];
                sd += (x[a] - x[b]).powi(2);
            }
            let corr = sab / (saa * sbb).sqrt().max(1e-9);
            let rel = (sd / saa.max(1e-9)).sqrt();
            pairs.push((corr, a, b, rel, (sd / frames as f64).sqrt()));
        }
    }
    pairs.retain(|p| p.0 > 0.2 && p.0 < 0.9995 && p.3 > 0.01);
    pairs.sort_by(|x, y| y.0.total_cmp(&x.0));
    for (corr, a, b, rel, d) in pairs.iter().take(16) {
        println!("pair {:#04x}/{:#04x}: corr {corr:.4}, L-R rms {d:.1}, relative {rel:.4}", 0x80 + a, 0x80 + b);
    }
    Ok(())
}
