// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Where the samples go: the sound card, or nowhere.

use std::any::Any;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, OutputCallbackInfo, SampleFormat, SizedSample, StreamConfig};

use super::mixer::Mixer;

/// What the device takes. The samples are always `f32` up to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    pub rate: u32,
    pub channels: usize,
}

/// Set once, with the reason, when a stream stops working.
pub type Lost = Arc<OnceLock<String>>;

/// It plays until it is dropped.
pub type Stream = Box<dyn Any + Send>;

pub trait Output: Send {
    /// Starts a stream that calls the mixer made for its format. The error is what the
    /// system says.
    fn open(
        &mut self,
        mixer: &mut dyn FnMut(Format) -> Mixer,
        lost: Lost,
    ) -> Result<Stream, String>;

    /// What the samples go through once it is open, as far as it knows.
    fn route(&self) -> Vec<String>;
}

/// The default device of ALSA. On a desktop with PipeWire or PulseAudio, that is them.
pub struct Alsa;

/// Asked for when the device takes it: what most hardware runs at.
const RATE: u32 = 48_000;
const CHANNELS: u16 = 2;

/// Of each call. What is written can't be taken back, so this is also how late a pause
/// or a new volume is heard.
const PERIOD_FRAMES: u32 = 1_024;

impl Output for Alsa {
    fn open(
        &mut self,
        mixer: &mut dyn FnMut(Format) -> Mixer,
        lost: Lost,
    ) -> Result<Stream, String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("nenhum dispositivo")?;
        let ranges = device
            .supported_output_configs()
            .map_err(|error| error.to_string())?;
        let preferred = ranges
            .filter(|range| range.channels() == CHANNELS)
            .filter_map(|range| range.try_with_sample_rate(RATE))
            .find(|config| config.sample_format() == SampleFormat::F32);
        let supported = match preferred {
            Some(config) => config,
            None => device
                .default_output_config()
                .map_err(|error| error.to_string())?,
        };
        let mut config = supported.config();
        if let cpal::SupportedBufferSize::Range { min, max } = *supported.buffer_size() {
            config.buffer_size = cpal::BufferSize::Fixed(PERIOD_FRAMES.clamp(min, max));
        }
        let format = Format {
            rate: config.sample_rate,
            channels: config.channels.into(),
        };
        let mixer = mixer(format);
        let stream = match supported.sample_format() {
            SampleFormat::F32 => build::<f32>(&device, config, mixer, lost),
            SampleFormat::I32 => build::<i32>(&device, config, mixer, lost),
            SampleFormat::I24 => build::<cpal::I24>(&device, config, mixer, lost),
            SampleFormat::I16 => build::<i16>(&device, config, mixer, lost),
            SampleFormat::U8 => build::<u8>(&device, config, mixer, lost),
            other => return Err(format!("formato {other}")),
        };
        let stream = stream
            .and_then(|stream| stream.play().map(|()| stream))
            .map_err(|error| error.to_string())?;
        tracing::info!(
            rate = format.rate,
            channels = format.channels,
            sample = %supported.sample_format(),
            period = ?stream.buffer_size().ok(),
            "audio opened"
        );
        Ok(Box::new(stream))
    }

    fn route(&self) -> Vec<String> {
        let description = cpal::default_host()
            .default_output_device()
            .and_then(|device| device.description().ok());
        let last = description.map(|description| {
            let id = description.driver().unwrap_or("default");
            server_of(id, description.extended()).unwrap_or_else(|| id.to_owned())
        });
        let steps = ["cpal", "alsa"].map(str::to_owned).into_iter();
        steps.chain(last).collect()
    }
}

/// The sound server behind a device of ALSA, which only says it in its description.
fn server_of<'a>(id: &'a str, description: impl Iterator<Item = &'a str>) -> Option<String> {
    let text = std::iter::once(id).chain(description);
    let text = text.collect::<Vec<_>>().join(" ").to_lowercase();
    let servers = [
        ("pipewire", "pipewire"),
        ("pulse", "pulseaudio"),
        ("jack", "jack"),
    ];
    let mut known = servers.into_iter();
    let (_, name) = known.find(|(word, _)| text.contains(word))?;
    Some(name.to_owned())
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: StreamConfig,
    mixer: Mixer,
    lost: Lost,
) -> Result<cpal::Stream, cpal::Error> {
    let mut callback = Callback::new(mixer, config.channels.into());
    device.build_output_stream(
        config,
        move |out: &mut [T], info: &OutputCallbackInfo| {
            let time = info.timestamp();
            let delay = time.playback.saturating_duration_since(time.callback);
            callback.fill(out, delay);
        },
        move |error| match error.kind() {
            // It goes on by itself after these.
            ErrorKind::Xrun | ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied => {}
            _ => {
                let _ = lost.set(error.to_string());
            }
        },
        // So that it looks at the device now and then, even if nothing wakes it.
        Some(Duration::from_secs(1)),
    )
}

/// The mixer only makes `f32`, and a device may want another type.
struct Callback {
    mixer: Mixer,
    /// Whole frames. A call with more than these takes more than one turn.
    samples: Vec<f32>,
}

impl Callback {
    fn new(mixer: Mixer, channels: usize) -> Self {
        Self {
            mixer,
            samples: vec![0.0; 1_024 * channels],
        }
    }

    fn fill<T: SizedSample + FromSample<f32>>(&mut self, out: &mut [T], delay: Duration) {
        for out in out.chunks_mut(self.samples.len()) {
            let samples = &mut self.samples[..out.len()];
            self.mixer.fill(samples, delay);
            for (out, sample) in out.iter_mut().zip(samples) {
                *out = T::from_sample(*sample);
            }
        }
    }
}

/// Takes the samples at the pace of a sound card, and drops them.
pub struct Null;

struct NullStream(Arc<AtomicBool>);

impl Drop for NullStream {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl Output for Null {
    fn open(&mut self, mixer: &mut dyn FnMut(Format) -> Mixer, _: Lost) -> Result<Stream, String> {
        const PERIOD: Duration = Duration::from_millis(10);
        let mut mixer = mixer(Format {
            rate: RATE,
            channels: CHANNELS.into(),
        });
        let closed = Arc::new(AtomicBool::new(false));
        let stream = NullStream(Arc::clone(&closed));
        let mut samples = vec![0.0; (RATE / 100) as usize * usize::from(CHANNELS)];
        thread::Builder::new()
            .name("null-audio".to_owned())
            .spawn(move || {
                let mut next = Instant::now();
                while !closed.load(Ordering::Relaxed) {
                    mixer.fill(&mut samples, Duration::ZERO);
                    next += PERIOD;
                    thread::sleep(next.saturating_duration_since(Instant::now()));
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(Box::new(stream))
    }

    fn route(&self) -> Vec<String> {
        vec!["null".to_owned()]
    }
}

#[cfg(test)]
mod tests {
    use super::super::mixer::{Feed, Tap};
    use super::super::testing::allocations;
    use super::*;

    /// The rule of the callback: whatever it does, it does not touch the heap. That it
    /// doesn't lock or wait is in what `Mixer` has: only atomics.
    #[test]
    fn the_callback_never_allocates() {
        let feed = Arc::new(Feed::new(9_000, 80));
        let tap = Arc::new(Tap::new());
        let mixer = Mixer::new(Arc::clone(&feed), Arc::clone(&tap), 2, RATE);
        let mut callback = Callback::new(mixer, 2);
        let mut floats = vec![0.0_f32; 6_000];
        let mut integers = vec![0_i16; 6_000];
        let tone = vec![0.5; 9_000];
        // It starts, plays, starves, changes the volume, pauses, resumes after a seek, and
        // has a visualizer that doesn't keep up.
        for step in 0..60 {
            match step % 12 {
                0 => feed.playing.store(true, Ordering::Release),
                2 => feed.set_volume(step as u8),
                4 => feed.playing.store(false, Ordering::Release),
                6 => feed.start.store(feed.ring.written(), Ordering::Release),
                7 => feed.playing.store(true, Ordering::Release),
                8 => tap.turn(step > 20),
                _ => {}
            }
            if step % 5 != 0 {
                feed.ring.push(&tone, 2);
            }
            let count = allocations(|| {
                callback.fill(&mut floats, Duration::from_millis(20));
                callback.fill(&mut integers, Duration::from_millis(20));
            });
            assert_eq!(count, 0, "step {step}");
        }
        assert!(feed.starved.load(Ordering::Relaxed) > 0);
        assert!(tap.ring.written() > 0);
        assert_eq!(allocations(|| drop(Box::new(1))), 2, "the counter works");
    }

    #[test]
    fn the_sound_server_is_in_the_description_of_the_device() {
        let server = |id, text: &'static str| server_of(id, text.lines());
        let pipewire = "Default ALSA Output (currently PipeWire Media Server)";
        assert_eq!(server("default", pipewire).as_deref(), Some("pipewire"));
        assert_eq!(server("pulse", "").as_deref(), Some("pulseaudio"));
        assert_eq!(server("hw:0,0", "Analog\nDirect hardware device"), None);
    }

    #[test]
    fn other_types_of_sample_have_the_same_sound() {
        let feed = Arc::new(Feed::new(9_000, 100));
        let mixer = Mixer::new(Arc::clone(&feed), Arc::new(Tap::new()), 2, RATE);
        let mut callback = Callback::new(mixer, 2);
        feed.ring.push(&[0.5; 9_000], 2);
        feed.playing.store(true, Ordering::Release);
        let mut out = vec![0_i16; 4_000];
        callback.fill(&mut out, Duration::ZERO);
        assert_eq!(out[0], (0.5 / 480.0 * 32_768.0) as i16);
        assert!((16_380..=16_384).contains(&out[3_999]), "{}", out[3_999]);
    }
}
