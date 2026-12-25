//! Decode the selected audio track to interleaved PCM blocks, retaining progress on failures.

use std::fs::File;
use std::io::{self, ErrorKind, Read, Seek, SeekFrom};
use std::path::Path;

use serde::Serialize;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::*;
use symphonia::core::errors::Error;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

#[derive(Default, Serialize)]
pub struct TrackInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channels: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_frames: Option<u64>,
    /// Successfully decoded PCM frames per channel, including on an incomplete read.
    pub valid_frames: u64,
}

pub enum Audio {
    KnownLossy,
    Pcm { sample_rate: u32 },
}

pub struct DecodeError {
    pub reason: &'static str,
    pub detail: String,
}

impl DecodeError {
    fn new(reason: &'static str, detail: impl ToString) -> Self {
        Self {
            reason,
            detail: detail.to_string(),
        }
    }
}

fn is_lossy(codec: CodecType) -> bool {
    matches!(
        codec,
        CODEC_TYPE_AAC
            | CODEC_TYPE_MP1
            | CODEC_TYPE_MP2
            | CODEC_TYPE_MP3
            | CODEC_TYPE_VORBIS
            | CODEC_TYPE_OPUS
            | CODEC_TYPE_SPEEX
            | CODEC_TYPE_PCM_ALAW
            | CODEC_TYPE_PCM_MULAW
            | CODEC_TYPE_ADPCM_MS
            | CODEC_TYPE_ADPCM_IMA_WAV
            | CODEC_TYPE_ADPCM_IMA_QT
    )
}

#[derive(Clone, Copy)]
enum FrameCount {
    Decoder,
    Aiff(u64),
    Unknown,
}

// Symphonia 0.5 includes the eight-byte SSND header in AIFF n_frames
// and treats the streaming WAV data-size sentinel as an actual byte count.
// Check chunk headers by magic and skip payloads without allocating them.
fn frame_count_source(file: &mut File) -> io::Result<FrameCount> {
    let mut header = [0; 12];
    if file.read(&mut header)? != header.len() {
        return Ok(FrameCount::Decoder);
    }
    let wave = match (&header[..4], &header[8..]) {
        (b"RIFF", b"WAVE") => true,
        (b"FORM", b"AIFF" | b"AIFC") => false,
        _ => return Ok(FrameCount::Decoder),
    };
    loop {
        let mut chunk = [0; 8];
        file.read_exact(&mut chunk)?;
        let bytes = chunk[4..].try_into().unwrap();
        let size = if wave {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        };
        if wave && &chunk[..4] == b"data" {
            return Ok(if size == u32::MAX {
                FrameCount::Unknown
            } else {
                FrameCount::Decoder
            });
        }
        if !wave && &chunk[..4] == b"COMM" && size >= 18 {
            let mut common = [0; 6];
            file.read_exact(&mut common)?;
            let count = u32::from_be_bytes(common[2..].try_into().unwrap());
            return Ok(FrameCount::Aiff(count.into()));
        }
        let size = i64::from(size);
        file.seek(SeekFrom::Current(size + size % 2))?;
    }
}

// RIFF data chunks, CAF packet tables, FLAC STREAMINFO and ALAC tracks can
// declare sample counts. Other containers may give durations in unrelated ticks.
// Never compare padded, delayed or estimated lossy durations to decoded PCM.
fn expected_frames(source: FrameCount, params: &CodecParameters, rate: Option<u32>) -> Option<u64> {
    match source {
        FrameCount::Unknown => return None,
        FrameCount::Aiff(n) => return Some(n),
        FrameCount::Decoder => {}
    }
    let rate = rate?;
    let base = params.time_base?;
    if base.numer != 1
        || base.denom != rate
        || params.delay.unwrap_or(0) != 0
        || params.padding.unwrap_or(0) != 0
    {
        return None;
    }
    params.n_frames.filter(|&n| n > 0 && n != u64::MAX)
}

/// Deliver blocks in time order. Only a fully verified decode may use the accumulated evidence.
pub fn decode_audio(
    path: &Path,
    info: &mut TrackInfo,
    mut consume: impl FnMut(&[f32], u32, usize),
) -> Result<Audio, DecodeError> {
    let mut file = File::open(path).map_err(|e| DecodeError::new("open_error", e))?;
    let source = frame_count_source(&mut file).map_err(|e| DecodeError::new("read_error", e))?;
    file.rewind()
        .map_err(|e| DecodeError::new("read_error", e))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let mut format = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| DecodeError::new("probe_error", e))?
        .format;
    let track = format
        .default_track()
        .filter(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .or_else(|| {
            format
                .tracks()
                .iter()
                .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        })
        .ok_or_else(|| DecodeError::new("no_track", "no recognized audio track"))?;
    let track_id = track.id;
    let params = &track.codec_params;
    let codecs = symphonia::default::get_codecs();
    info.format_label = Some(
        codecs
            .get_codec(params.codec)
            .map(|d| d.short_name.to_uppercase())
            .unwrap_or_else(|| match params.codec {
                CODEC_TYPE_OPUS => "OPUS".to_string(),
                CODEC_TYPE_SPEEX => "SPEEX".to_string(),
                codec => codec.to_string(),
            }),
    );
    info.sample_rate = params.sample_rate.filter(|&rate| rate > 0);
    info.channels = params.channels.map(|c| c.count()).filter(|&n| n > 0);

    // This is a fact about the current track, independent of its prior history.
    // No decoder or spectral analysis is needed, so valid_frames stays zero.
    if is_lossy(params.codec) {
        return Ok(Audio::KnownLossy);
    }
    let mut decoder = codecs
        .make(
            params,
            &DecoderOptions {
                verify: params.verification_check.is_some(),
            },
        )
        .map_err(|e| DecodeError::new("decoder_error", e))?;

    info.expected_frames = expected_frames(source, decoder.codec_params(), info.sample_rate);
    let mut buffer: Option<SampleBuffer<f32>> = None;
    let mut layout = None;
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            // Symphonia uses UnexpectedEof for normal end of stream too. Check
            // declared lengths below before accepting the decoded prefix.
            Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(DecodeError::new("read_error", e)),
        };
        if packet.track_id() != track_id {
            continue;
        }
        // Even UnexpectedEof *inside* a packet is a decode failure.
        let audio = decoder
            .decode(&packet)
            .map_err(|e| DecodeError::new("decode_error", e))?;
        let spec = *audio.spec();
        let channels = spec.channels.count();
        if channels == 0
            || spec.rate == 0
            || info.sample_rate.is_some_and(|sr| sr != spec.rate)
            || layout.is_some_and(|c| c != spec.channels)
        {
            return Err(DecodeError::new(
                "invalid_stream",
                "invalid or changing signal format",
            ));
        }
        info.sample_rate = Some(spec.rate);
        info.channels = Some(channels);
        layout = Some(spec.channels);
        let frames = audio.frames();
        let block = buffer.get_or_insert_with(|| SampleBuffer::new(frames as u64, spec));
        if block.capacity() < frames * channels {
            *block = SampleBuffer::new(frames as u64, spec);
        }
        block.copy_interleaved_ref(audio);
        // Symphonia can return trailing AIFF metadata as PCM. Limit each block
        // before accumulating evidence, rather than trimming the signal afterwards.
        let frames = match source {
            FrameCount::Aiff(n) => n.saturating_sub(info.valid_frames).min(frames as u64) as usize,
            _ => frames,
        };
        let samples = &block.samples()[..frames * channels];
        if let Some(invalid) = samples.iter().position(|s| !s.is_finite()) {
            info.valid_frames += (invalid / channels) as u64;
            return Err(DecodeError::new("invalid_sample", "non-finite PCM"));
        }
        if frames > 0 {
            consume(samples, spec.rate, channels);
            info.valid_frames += frames as u64;
        }
    }
    if info.expected_frames.is_none() {
        info.expected_frames = expected_frames(source, decoder.codec_params(), info.sample_rate);
    }
    if let Some(n) = info.expected_frames {
        if n != info.valid_frames {
            return Err(DecodeError::new(
                "length_mismatch",
                format!("expected {n} frames, decoded {}", info.valid_frames),
            ));
        }
    }
    if decoder.finalize().verify_ok == Some(false) {
        return Err(DecodeError::new(
            "verification_failed",
            "decoded audio checksum mismatch",
        ));
    }
    if info.valid_frames == 0 {
        return Err(DecodeError::new("empty", "no frames decoded"));
    }
    let sample_rate = info
        .sample_rate
        .ok_or_else(|| DecodeError::new("no_rate", "unknown sample rate"))?;
    Ok(Audio::Pcm { sample_rate })
}
