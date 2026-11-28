//! Optional subtle metallic clink/chime SFX playback (muted by default, lazy-initialized).

use rodio::buffer::SamplesBuffer;
use rodio::{DeviceSinkBuilder, MixerDeviceSink, Source};
use std::num::NonZero;
use std::time::{Duration, Instant};

const SAMPLE_RATE: u32 = 44_100;
const RETRY_INTERVAL: Duration = Duration::from_secs(5);

/// Lazy audio synthesizer/player for subtle charm clinks and chimes.
pub struct ClinkAudio {
    sink: Option<MixerDeviceSink>,
    last_init_attempt: Option<Instant>,
    base_buffer: SamplesBuffer,
}

impl Default for ClinkAudio {
    fn default() -> Self {
        Self::new()
    }
}

impl ClinkAudio {
    /// Creates a muted-ready audio manager (opens no OS audio stream until first clink).
    pub fn new() -> Self {
        let channels = NonZero::new(1).expect("non-zero channels");
        let rate = NonZero::new(SAMPLE_RATE).expect("non-zero sample rate");
        let base_buffer = SamplesBuffer::new(channels, rate, synthesize_clink_waveform());
        Self {
            sink: None,
            last_init_attempt: None,
            base_buffer,
        }
    }

    /// Drops the OS audio stream when no charms have SFX enabled.
    pub fn release_if_unused(&mut self, any_sfx_enabled: bool) {
        if !any_sfx_enabled {
            self.sink = None;
        }
    }

    /// Plays a gentle metallic clink scaled by `intensity` in `(0.0, 1.0]`.
    ///
    /// Fails silently on headless hosts without an audio output device and retries periodically.
    pub fn play_clink(&mut self, intensity: f32) {
        if self.sink.is_none() {
            let now = Instant::now();
            if let Some(last) = self.last_init_attempt
                && now.duration_since(last) < RETRY_INTERVAL
            {
                return;
            }
            self.last_init_attempt = Some(now);
            match DeviceSinkBuilder::open_default_sink() {
                Ok(mut sink) => {
                    sink.log_on_drop(false);
                    self.sink = Some(sink);
                }
                Err(err) => {
                    log::debug!("audio output unavailable for charm SFX: {err}");
                    return;
                }
            }
        }
        let Some(sink) = &self.sink else {
            return;
        };
        let gain = intensity.clamp(0.15, 1.0) * 0.22;
        sink.mixer().add(self.base_buffer.clone().amplify(gain));
    }
}

/// Synthesizes a clean ~130ms metallic chime/clink impulse with soft attack & exponential decay.
pub fn synthesize_clink_waveform() -> Vec<f32> {
    let duration_secs = 0.13f32;
    let total = (SAMPLE_RATE as f32 * duration_secs) as usize;
    let mut out = Vec::with_capacity(total);
    let two_pi = std::f32::consts::TAU;

    for i in 0..total {
        let t = i as f32 / SAMPLE_RATE as f32;
        let attack = (t / 0.0025).min(1.0);
        let env = attack * (-t * 28.0).exp();
        let chime = (two_pi * 1760.0 * t).sin() * 0.55
            + (two_pi * 2637.0 * t).sin() * 0.30 * (-t * 14.0).exp()
            + (two_pi * 3951.0 * t).sin() * 0.15 * (-t * 22.0).exp();
        out.push((chime * env).clamp(-1.0, 1.0));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clink_waveform_is_bounded_and_decays_to_silence() {
        let wave = synthesize_clink_waveform();
        assert!(wave.len() > 2000);
        assert!(wave.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
        assert!(wave.last().copied().unwrap_or(1.0).abs() < 0.05);
    }
}
