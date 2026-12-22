// SPDX-FileCopyrightText: 2021 Larry Hao
// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: MIT AND GPL-3.0-or-later
//
// Derived from ishell, the fork of termusic: Copyright (c) 2021 Larry Hao, MIT
// (LICENSES/MIT.txt). From playback/src/backends/rusty/decoder/mod.rs, as of commit
// 506cb534d1fbe5b37da9c42832e844cdd9e307a6: the choice of the track, the registry with
// libopus, and the decoding loop. The rest was changed here: exact seeks, no panics on
// unknown errors, and no rodio, streams or titles.

//! From a file to samples.

use std::fs::File;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions, CODEC_ID_NULL_AUDIO};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::errors::{Error as SymphoniaError, SeekErrorKind};
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, Track, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::packet::Packet;
use symphonia::core::units::{Time, TimeBase, Timestamp};
use symphonia::default::{get_probe, register_enabled_codecs};

use super::error::Error;

/// What is decoded before the point of a seek and thrown away. Opus asks for 80 ms and
/// mp3 for a few frames: without them, the first samples come out wrong.
const PREROLL_MS: u64 = 100;

/// A damaged file may claim any rate, and the resampler takes memory in proportion.
const RATES: std::ops::RangeInclusive<u32> = 1_000..=768_000;

static CODECS: LazyLock<CodecRegistry> = LazyLock::new(|| {
    let mut registry = CodecRegistry::new();
    register_enabled_codecs(&mut registry);
    registry.register_audio_decoder::<symphonia_adapter_libopus::OpusDecoder>();
    registry
});

/// Interleaved samples, never empty.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Chunk<'a> {
    pub samples: &'a [f32],
    pub channels: usize,
    pub rate: u32,
}

pub struct Decoder {
    path: PathBuf,
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    time_base: Option<TimeBase>,
    /// Where the audio starts in the time of the container, in nanoseconds.
    lead: i128,
    duration_ms: Option<u64>,
    samples: Vec<f32>,
    channels: usize,
    rate: u32,
    /// Where the part of `samples` that is still to be answered starts.
    start: usize,
    /// After a seek, what comes before this is thrown away.
    skip_to: Option<Time>,
    ended: bool,
}

impl Decoder {
    /// Opens a file and decodes its beginning, so that one that can't be played is known
    /// at once.
    pub fn open(path: &Path) -> Result<Self, Error> {
        let file = File::open(path).map_err(|error| Error::from_io(&error))?;
        let mut hint = Hint::new();
        if let Some(extension) = path.extension().and_then(|extension| extension.to_str()) {
            hint.with_extension(extension);
        }
        let format = get_probe()
            .probe(
                &hint,
                MediaSourceStream::new(Box::new(file), Default::default()),
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(from_symphonia)?;

        // The default may be a cover, or have a codec that is not known.
        let track = format
            .default_track(TrackType::Audio)
            .filter(|track| has_codec(track))
            .or_else(|| format.tracks().iter().find(|track| has_codec(track)))
            .ok_or(Error::Unsupported)?;
        let Some(CodecParameters::Audio(params)) = &track.codec_params else {
            return Err(Error::Unsupported);
        };
        let decoder = CODECS
            .make_audio_decoder(params, &AudioDecoderOptions::default())
            .map_err(from_symphonia)?;

        // The container counts the samples that Opus throws away at the start, and the
        // decoder already leaves them out. The other formats agree with their decoders.
        let lead = match track.delay {
            Some(delay) if params.codec == CODEC_ID_OPUS && track.start_ts == Timestamp::ZERO => {
                i128::from(delay) * 1_000_000_000 / 48_000
            }
            _ => 0,
        };
        let mut opened = Self {
            path: path.to_owned(),
            decoder,
            track_id: track.id,
            time_base: track.time_base,
            lead,
            duration_ms: duration_ms(track, lead),
            samples: Vec::new(),
            channels: 0,
            rate: 0,
            start: 0,
            skip_to: None,
            ended: false,
            format,
        };
        opened.decode()?;
        if opened.ended {
            return Err(Error::Corrupted);
        }
        Ok(opened)
    }

    /// As the file says it, which not every format does.
    pub fn duration_ms(&self) -> Option<u64> {
        self.duration_ms
    }

    /// The next samples, or `None` at the end.
    pub fn next(&mut self) -> Result<Option<Chunk<'_>>, Error> {
        if self.start == self.samples.len() {
            self.decode()?;
        }
        if self.ended {
            return Ok(None);
        }
        let samples = &self.samples[self.start..];
        self.start = self.samples.len();
        Ok(Some(Chunk {
            samples,
            channels: self.channels,
            rate: self.rate,
        }))
    }

    /// Goes to the exact sample. Past the end, the next answer is the end.
    pub fn seek(&mut self, position_ms: u64) -> Result<(), Error> {
        if self.ended {
            // Some containers, such as m4a, can't go back once they reached the end.
            *self = Self::open(&self.path)?;
        }
        let to = SeekTo::Time {
            time: self.time(position_ms.saturating_sub(PREROLL_MS)),
            track_id: Some(self.track_id),
        };
        self.samples.clear();
        self.start = 0;
        match self.format.seek(SeekMode::Accurate, to) {
            Ok(_) => {
                self.decoder.reset();
                self.skip_to = Some(self.time(position_ms));
                self.ended = false;
                Ok(())
            }
            Err(SymphoniaError::SeekError(SeekErrorKind::OutOfRange)) => {
                self.ended = true;
                Ok(())
            }
            Err(SymphoniaError::IoError(error)) if error.kind() == ErrorKind::UnexpectedEof => {
                self.ended = true;
                Ok(())
            }
            Err(error) => Err(from_symphonia(error)),
        }
    }

    fn time(&self, ms: u64) -> Time {
        let nanoseconds = i128::from(ms) * 1_000_000 + self.lead;
        Time::try_from_nanos_i128(nanoseconds).unwrap_or(Time::MAX)
    }

    /// Fills `samples` with the next ones, or notices the end.
    fn decode(&mut self) -> Result<(), Error> {
        self.samples.clear();
        self.start = 0;
        while !self.ended {
            let packet = match self.format.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => {
                    self.ended = true;
                    break;
                }
                // Cut short: what there was has been played.
                Err(SymphoniaError::IoError(error)) if error.kind() == ErrorKind::UnexpectedEof => {
                    self.ended = true;
                    break;
                }
                Err(error) => return Err(from_symphonia(error)),
            };
            if packet.track_id != self.track_id {
                continue;
            }
            match self.decoder.decode(&packet) {
                Ok(buffer) => {
                    // Some packets have no audio.
                    if buffer.frames() == 0 {
                        continue;
                    }
                    self.channels = buffer.spec().channels().count();
                    self.rate = buffer.spec().rate();
                    if self.channels == 0 || !RATES.contains(&self.rate) {
                        return Err(Error::Corrupted);
                    }
                    buffer.copy_to_vec_interleaved(&mut self.samples);
                }
                // One bad packet is a click, and not the end of the track.
                Err(SymphoniaError::DecodeError(reason)) => {
                    tracing::debug!(reason, "a packet could not be decoded");
                    continue;
                }
                Err(error) => return Err(from_symphonia(error)),
            }
            self.start = self.frames_to_skip(&packet) * self.channels;
            if self.start < self.samples.len() {
                self.skip_to = None;
                break;
            }
        }
        Ok(())
    }

    /// How many frames of what was just decoded come before the point of the seek.
    fn frames_to_skip(&self, packet: &Packet) -> usize {
        let (Some(to), Some(base)) = (self.skip_to, self.time_base) else {
            return 0;
        };
        // Of what the packet has, the decoder leaves out the trimmed part.
        let first = packet.pts.saturating_add(packet.trim_start);
        let early = to.as_nanos() - base.calc_time_saturating(first).as_nanos();
        let frames = early.max(0) * i128::from(self.rate) / 1_000_000_000;
        let frames = usize::try_from(frames).unwrap_or(usize::MAX);
        frames.min(self.samples.len() / self.channels)
    }
}

fn has_codec(track: &Track) -> bool {
    matches!(&track.codec_params, Some(CodecParameters::Audio(params))
        if params.codec != CODEC_ID_NULL_AUDIO)
}

fn duration_ms(track: &Track, lead: i128) -> Option<u64> {
    let end = Timestamp::ZERO.saturating_add(track.num_frames?.into());
    let time = track.time_base?.calc_time_saturating(end);
    u64::try_from((time.as_nanos() - lead) / 1_000_000)
        .ok()
        .filter(|ms| *ms > 0)
}

fn from_symphonia(error: SymphoniaError) -> Error {
    match error {
        SymphoniaError::IoError(error) => Error::from_io(&error),
        SymphoniaError::Unsupported(reason) => {
            tracing::debug!(reason, "unsupported");
            Error::Unsupported
        }
        SymphoniaError::SeekError(_) => Error::NotSeekable,
        // The enum may grow, and whatever comes is about the content of the file.
        error => {
            tracing::debug!(%error, "corrupted");
            Error::Corrupted
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::library::testing::audio;

    /// How long each file is, in samples per channel, and its rate. The two aac ones
    /// have what the encoder added: neither file says how much.
    const FILES: [(&str, usize, u32); 7] = [
        ("mp3", 48_000, 48_000),
        ("flac", 8_000, 8_000),
        ("ogg", 48_000, 48_000),
        ("opus", 48_000, 48_000),
        ("m4a", 49_152, 48_000),
        ("aac", 49_152, 48_000),
        ("wav", 8_000, 8_000),
    ];

    /// Every sample until the end.
    fn rest(decoder: &mut Decoder) -> Vec<f32> {
        let mut samples = Vec::new();
        while let Some(chunk) = decoder.next().unwrap() {
            assert_eq!(chunk.channels, 1);
            samples.extend_from_slice(chunk.samples);
        }
        samples
    }

    /// How many times the wave goes up through zero.
    fn cycles(samples: &[f32]) -> usize {
        let up = |pair: &&[f32]| pair[0] < 0.0 && pair[1] >= 0.0;
        samples.windows(2).filter(up).count()
    }

    #[test]
    fn every_format_is_decoded_whole() {
        for (name, frames, rate) in FILES {
            let mut decoder = Decoder::open(&audio(name)).unwrap();
            assert_eq!(decoder.rate, rate, "{name}");
            let ms = (frames * 1000 / rate as usize) as u64;
            assert_eq!(decoder.duration_ms(), Some(ms), "{name}");
            let samples = rest(&mut decoder);
            assert_eq!(samples.len(), frames, "{name}");
            // It is the tone of 440 Hz, and not noise or silence.
            let cycles = cycles(&samples);
            assert!((435..=460).contains(&cycles), "{name}: {cycles}");
            let loudest = samples
                .iter()
                .fold(0.0_f32, |loudest, s| loudest.max(s.abs()));
            assert!((0.1..0.2).contains(&loudest), "{name}: {loudest}");
        }
    }

    #[test]
    fn a_seek_is_exact_wherever_it_was() {
        for (name, frames, rate) in FILES {
            let whole = rest(&mut Decoder::open(&audio(name)).unwrap());
            let mut decoder = Decoder::open(&audio(name)).unwrap();
            // The first ones before the end is reached, the others after it.
            for ms in [500, 0, 900, 0, 1, 500, 90, 990] {
                decoder.seek(ms).unwrap();
                if ms == 500 {
                    decoder.next().unwrap();
                    decoder.seek(ms).unwrap();
                }
                let first = ms as usize * rate as usize / 1000;
                let samples = rest(&mut decoder);
                assert_eq!(samples.len(), frames - first, "{name} at {ms}");
                // The same sound, but for what a lossy decoder makes of having started
                // at another place.
                let error = samples
                    .iter()
                    .zip(&whole[first..])
                    .fold(0.0_f32, |worst, (a, b)| worst.max((a - b).abs()));
                assert!(error < 0.02, "{name} at {ms}: {error}");
            }
        }
    }

    #[test]
    fn past_the_end_there_is_nothing() {
        for (name, ..) in FILES {
            let mut decoder = Decoder::open(&audio(name)).unwrap();
            for ms in [5_000, u64::MAX] {
                decoder.seek(ms).unwrap();
                assert_eq!(decoder.next(), Ok(None), "{name}");
            }
            decoder.seek(0).unwrap();
            assert!(decoder.next().unwrap().is_some(), "{name}");
        }
    }

    #[test]
    fn what_is_not_audio_is_refused() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("x.mp3");
        let open = |content: &[u8]| {
            fs::write(&path, content).unwrap();
            Decoder::open(&path).err()
        };
        for content in [&b""[..], b"not audio", &[0; 100_000], &[0xff; 100_000]] {
            let error = open(content);
            assert!(
                matches!(error, Some(Error::Unsupported | Error::Corrupted)),
                "{error:?}"
            );
        }
        fs::remove_file(&path).unwrap();
        assert_eq!(Decoder::open(&path).err(), Some(Error::FileNotFound));
    }

    /// Whatever the damage, it ends, and with an error or with some of the audio.
    #[test]
    fn a_damaged_file_does_not_panic_or_go_on_forever() {
        let directory = tempfile::tempdir().unwrap();
        for (name, frames, _) in FILES {
            let good = fs::read(audio(name)).unwrap();
            let path = directory.path().join(name);
            for step in 1..40 {
                let mut bad = good.clone();
                if step % 2 == 0 {
                    bad.truncate(good.len() * step / 40);
                } else {
                    for byte in bad.iter_mut().skip(step * 7).step_by(step * 13) {
                        *byte ^= 0x55;
                    }
                }
                fs::write(&path, bad).unwrap();
                let Ok(mut decoder) = Decoder::open(&path) else {
                    continue;
                };
                for _ in 0..2 {
                    let mut decoded = 0;
                    while let Ok(Some(chunk)) = decoder.next() {
                        decoded += chunk.samples.len();
                        assert!(decoded < frames * 50, "{name} with damage {step}");
                    }
                    let _ = decoder.seek(300);
                }
            }
        }
    }
}
