use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

/// Per-sample smoothing factor (~5 ms time constant at 48 kHz) to avoid zipper noise.
const SMOOTH_COEFF: f32 = 0.004;

/// Lock-free gain state shared between UI thread and real-time Core Audio IOProc.
pub struct GainState {
    target_gain: AtomicU32,
    current_gain: AtomicU32,
    muted: AtomicBool,
    total_frames: AtomicU64,
    non_zero_frames: AtomicU64,
}

impl GainState {
    pub fn new(initial_gain: f32, muted: bool) -> Self {
        let g = initial_gain.clamp(0.0, 1.5);
        let eff = if muted { 0.0 } else { g };
        Self {
            target_gain: AtomicU32::new(g.to_bits()),
            current_gain: AtomicU32::new(eff.to_bits()),
            muted: AtomicBool::new(muted),
            total_frames: AtomicU64::new(0),
            non_zero_frames: AtomicU64::new(0),
        }
    }

    pub fn set(&self, volume: f32, muted: bool) {
        self.target_gain
            .store(volume.clamp(0.0, 1.5).to_bits(), Ordering::Relaxed);
        self.muted.store(muted, Ordering::Relaxed);
    }

    #[inline]
    pub fn effective_target(&self) -> f32 {
        if self.muted.load(Ordering::Relaxed) {
            0.0
        } else {
            f32::from_bits(self.target_gain.load(Ordering::Relaxed))
        }
    }

    #[inline]
    pub fn load_current(&self) -> f32 {
        f32::from_bits(self.current_gain.load(Ordering::Relaxed))
    }

    #[inline]
    pub fn store_current(&self, g: f32) {
        self.current_gain.store(g.to_bits(), Ordering::Relaxed);
    }

    #[inline]
    pub fn record_frames(&self, total: u64, saw_non_zero: bool) {
        self.total_frames.fetch_add(total, Ordering::Relaxed);
        if saw_non_zero {
            self.non_zero_frames.fetch_add(total, Ordering::Relaxed);
        }
    }

    /// Heuristic to detect silent taps (often caused by missing macOS System Audio Recording permission).
    pub fn looks_silenced_by_permission(&self) -> bool {
        let total = self.total_frames.load(Ordering::Relaxed);
        let non_zero = self.non_zero_frames.load(Ordering::Relaxed);
        total > 96_000 && non_zero == 0
    }
}

/// Bit-transparent for |x| <= 1.0, smooth soft-clipper above 1.0 when boosting (>100%).
#[inline]
pub fn soft_clip(x: f32) -> f32 {
    if (-1.0..=1.0).contains(&x) {
        x
    } else if x > 1.0 {
        1.0 + (x - 1.0).tanh() * 0.05
    } else {
        -1.0 + (x + 1.0).tanh() * 0.05
    }
}

/// Advance smoothed gain by one frame toward target.
#[inline]
pub fn step_gain(current: f32, target: f32) -> f32 {
    let diff = target - current;
    if diff.abs() < 1e-5 {
        target
    } else {
        current + diff * SMOOTH_COEFF
    }
}

/// Process interleaved or non-interleaved Float32 buffers safely with zero allocations.
///
/// `inputs`: slice of `(channels_in_buffer, samples)`
/// `outputs`: mutable slice of `(channels_in_buffer, samples)`
pub fn process_buffers(
    inputs: &[(usize, &[f32])],
    outputs: &mut [(usize, &mut [f32])],
    state: &GainState,
) {
    // First clear all outputs so any extra channels stay silent.
    for (_, out_buf) in outputs.iter_mut() {
        out_buf.fill(0.0);
    }

    if inputs.is_empty() || outputs.is_empty() {
        return;
    }

    let in_is_planar = inputs.len() > 1 && inputs.iter().all(|(ch, _)| *ch == 1);
    let out_is_planar = outputs.len() > 1 && outputs.iter().all(|(ch, _)| *ch == 1);

    let in_channels: usize = if in_is_planar {
        inputs.len()
    } else {
        inputs[0].0.max(1)
    };
    let out_channels: usize = if out_is_planar {
        outputs.len()
    } else {
        outputs[0].0.max(1)
    };

    let in_frames = if in_is_planar {
        inputs.iter().map(|(_, s)| s.len()).min().unwrap_or(0)
    } else {
        inputs[0].1.len() / in_channels
    };
    let out_frames = if out_is_planar {
        outputs.iter().map(|(_, s)| s.len()).min().unwrap_or(0)
    } else {
        outputs[0].1.len() / out_channels
    };

    let frames = in_frames.min(out_frames);
    if frames == 0 {
        return;
    }

    let target = state.effective_target();
    let mut gain = state.load_current();
    let mut saw_non_zero = false;

    for frame in 0..frames {
        gain = step_gain(gain, target);

        for ch in 0..out_channels {
            let src_ch = if ch < in_channels {
                ch
            } else if in_channels == 1 {
                0
            } else {
                continue;
            };

            let sample = if in_is_planar {
                inputs[src_ch].1[frame]
            } else {
                inputs[0].1[frame * in_channels + src_ch]
            };

            if sample.abs() > 1e-6 {
                saw_non_zero = true;
            }

            let out_sample = if gain == 0.0 {
                0.0
            } else {
                soft_clip(sample * gain)
            };

            if out_is_planar {
                outputs[ch].1[frame] = out_sample;
            } else {
                outputs[0].1[frame * out_channels + ch] = out_sample;
            }
        }
    }

    state.store_current(gain);
    state.record_frames(frames as u64, saw_non_zero);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interleaved_stereo_scales_and_mutes() {
        let state = GainState::new(0.5, false);
        let input = vec![0.4f32, -0.8, 0.2, 0.6];
        let mut output = vec![0.0f32; 4];

        process_buffers(&[(2, &input)], &mut [(2, &mut output)], &state);
        assert!((output[0] - 0.2).abs() < 1e-5);
        assert!((output[1] + 0.4).abs() < 1e-5);

        state.set(0.5, true);
        // Run enough frames for smoothing to settle to 0
        let long_in = vec![0.5f32; 4000];
        let mut long_out = vec![0.0f32; 4000];
        process_buffers(&[(2, &long_in)], &mut [(2, &mut long_out)], &state);
        assert!(long_out.last().unwrap().abs() < 1e-3);
    }

    #[test]
    fn planar_to_interleaved_and_soft_clip() {
        let state = GainState::new(1.5, false);
        let left = vec![0.8f32, 0.2];
        let right = vec![-0.8f32, -0.2];
        let mut out = vec![0.0f32; 4];

        process_buffers(&[(1, &left), (1, &right)], &mut [(2, &mut out)], &state);
        // 0.8 * 1.5 = 1.2 -> soft clipped slightly above 1.0 but < 1.05
        assert!(out[0] > 1.0 && out[0] < 1.05);
        assert!(out[1] < -1.0 && out[1] > -1.05);
        // 0.2 * 1.5 = 0.3 -> exact
        assert!((out[2] - 0.3).abs() < 1e-5);
        assert!((out[3] + 0.3).abs() < 1e-5);
    }
}
