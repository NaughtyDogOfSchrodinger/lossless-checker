//! Synthetic audio only. FFmpeg is used solely to prepare same-source codec fixtures.
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use serde_json::{json, Value};

struct Fixtures(PathBuf);

impl Fixtures {
    fn new(test: &str) -> Self {
        let root = std::env::temp_dir().join(format!("lc-status-{test}-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("audio")).unwrap();
        Self(root)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join("audio").join(name)
    }

    fn check(&self, name: &str, success: bool) -> (String, Value) {
        let json = self.0.join(format!("{name}.json"));
        let report = self.0.join(format!("{name}.txt"));
        let output = Command::new(env!("CARGO_BIN_EXE_lossless-checker"))
            .arg("check")
            .arg(self.file(name))
            .args(["--lang", "en", "--jobs", "1", "--report"])
            .arg(&report)
            .arg("--json")
            .arg(&json)
            .output()
            .unwrap();
        assert_eq!(
            output.status.success(),
            success,
            "{name} {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let text = fs::read_to_string(report).unwrap();
        let data: Value = serde_json::from_slice(&fs::read(json).unwrap()).unwrap();
        assert_eq!(data["schema_version"], 2);
        let counts: u64 = data["summary"]
            .as_object()
            .unwrap()
            .values()
            .map(|v| v.as_u64().unwrap())
            .sum();
        assert_eq!(counts, data["results"].as_array().unwrap().len() as u64);
        assert_eq!(data["scanned"], counts);
        (text, data)
    }

    fn assert_parity(&self, expect_failure: &[&str]) -> Value {
        let (batch, data) = self.check("", true);
        for row in data["results"].as_array().unwrap() {
            let name = row["path"].as_str().unwrap();
            let (single, one) = self.check(name, !expect_failure.contains(&name));
            assert_eq!(one["results"][0], *row);
            let line = batch.lines().find(|l| l.contains(name)).unwrap();
            let status = format!(
                "Status: {}  Reason: {}  Valid frames: {}",
                row["status"].as_str().unwrap(),
                row["reason"].as_str().unwrap_or("-"),
                row["valid_frames"]
            );
            assert!(
                single.contains(&status) && line.contains(&status),
                "{name} {line} {single}"
            );
            if row["status"] == "ok" {
                assert_eq!(row["reason"], Value::Null);
                assert!(row["verdict"].is_string());
            } else {
                assert!(row["reason"].is_string());
                assert!(row.get("verdict").is_none() && row.get("cutoff_hz").is_none());
                assert!(!single.contains("Verdict:"));
            }
        }
        data
    }
}

impl Drop for Fixtures {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn row<'a>(data: &'a Value, path: &str) -> &'a Value {
    data["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["path"] == path)
        .unwrap()
}

// Deterministic broadband stereo PCM. Frame counts must be per channel.
fn wav(rate: u32, frames: u32, silence: bool) -> Vec<u8> {
    let size = frames * 4;
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((36 + size).to_le_bytes());
    bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    bytes.extend(rate.to_le_bytes());
    bytes.extend((4 * rate).to_le_bytes());
    bytes.extend(b"\x04\0\x10\0data");
    bytes.extend(size.to_le_bytes());
    let mut n = 1_u32;
    for _ in 0..frames {
        n = n.wrapping_mul(1664525).wrapping_add(1013904223);
        bytes.extend(if silence { [0; 4] } else { n.to_le_bytes() });
    }
    bytes
}

#[test]
fn streaming_wav_unknown_length_is_not_a_declared_frame_count() {
    let f = Fixtures::new("stream");
    let mut bytes = wav(44_100, 44_100, false);
    bytes[4..8].fill(0xff);
    // A placeholder RIFF size alone must not disable a reliable data count.
    fs::write(f.file("cut.wav"), &bytes[..44 + 22_050 * 4]).unwrap();
    bytes[40..44].fill(0xff);
    fs::write(f.file("stream.wav"), bytes).unwrap();

    let data = f.assert_parity(&["cut.wav"]);
    let stream = row(&data, "stream.wav");
    assert_eq!(stream["status"], "ok");
    assert_eq!(stream["valid_frames"], 44_100);
    assert!(stream.get("expected_frames").is_none());
    assert_eq!(row(&data, "cut.wav")["reason"], "length_mismatch");
    assert_eq!(row(&data, "cut.wav")["expected_frames"], 44_100);
}

#[test]
fn truncated_and_invalid_inputs_never_get_verdicts() {
    let f = Fixtures::new("truncated");
    let whole = wav(44_100, 88_200, false);
    fs::write(f.file("cut.wav"), &whole[..44 + 44_100 * 4]).unwrap();
    fs::write(f.file("invalid.wav"), b"invalid").unwrap();
    fs::write(f.file("read.aiff"), b"FORM\0\0\0\x40AIFF").unwrap();
    let data = f.assert_parity(&["cut.wav", "invalid.wav", "read.aiff"]);
    assert_eq!(data["summary"]["partial"], 1);
    assert_eq!(data["summary"]["error"], 2);
    let cut = row(&data, "cut.wav");
    assert_eq!(cut["status"], "partial");
    assert_eq!(cut["reason"], "length_mismatch");
    assert_eq!(cut["valid_frames"], 44_100);
    assert_eq!(cut["expected_frames"], 88_200);
    assert_eq!(row(&data, "read.aiff")["reason"], "read_error");
    assert_eq!(row(&data, "invalid.wav")["reason"], "probe_error");

    // Single-file support uses the same exclusive output reservations as batch mode.
    let conflict = f.0.join("unused");
    let status = Command::new(env!("CARGO_BIN_EXE_lossless-checker"))
        .arg("check")
        .arg(f.file("cut.wav"))
        .arg("--report")
        .arg(&conflict)
        .arg("--json")
        .arg(f.file("cut.wav"))
        .output()
        .unwrap();
    assert!(!status.status.success() && !conflict.exists());
    assert_eq!(
        fs::read(f.file("cut.wav")).unwrap(),
        &whole[..44 + 44_100 * 4]
    );
}

#[test]
fn require_a_full_informative_window_and_an_observable_band() {
    let f = Fixtures::new("limits");
    let cases = [
        (44_100, 4_096, false, "too_short"),
        (44_100, 8_191, false, "too_short"),
        (44_100, 8_192, true, "silence"),
        (96_000, 8_192, true, "silence"),
        (32_000, 8_192, false, "cutoff_band_unobservable"),
        (50_000, 8_192, false, "hires_band_unobservable"),
        (56_000, 8_192, false, "hires_band_unobservable"),
    ];
    for (i, (rate, frames, silent, _)) in cases.iter().copied().enumerate() {
        fs::write(f.file(&format!("skip-{i}.wav")), wav(rate, frames, silent)).unwrap();
    }
    let controls = [44_100, 48_000, 88_200, 96_000, 192_000];
    for rate in controls {
        fs::write(f.file(&format!("ok-{rate}.wav")), wav(rate, 8192, false)).unwrap();
    }
    let data = f.assert_parity(&[]);
    assert_eq!(data["summary"]["inconclusive"], cases.len());
    assert_eq!(data["summary"]["clean"], controls.len());
    for (i, (_, frames, _, reason)) in cases.iter().copied().enumerate() {
        let item = row(&data, &format!("skip-{i}.wav"));
        assert_eq!(item["status"], "inconclusive");
        assert_eq!(item["reason"], reason);
        assert_eq!(item["valid_frames"], frames);
    }
    for rate in controls {
        let item = row(&data, &format!("ok-{rate}.wav"));
        assert_eq!(item["status"], "ok");
        assert_eq!(item["valid_frames"], 8192);
        assert_eq!(item["verdict"], "clean");
    }
}

#[cfg(unix)]
#[test]
fn traversal_failures_are_not_audio_results() {
    use std::os::unix::fs::symlink;
    let f = Fixtures::new("paths");
    symlink("missing", f.file("broken.wav")).unwrap();
    symlink(".", f.file("loop")).unwrap();
    let (text, data) = f.check("", false);
    assert!(text.contains("Traversal errors") && text.contains("broken.wav"));
    assert_eq!(data["scanned"], 0);
    assert_eq!(data["results"], json!([]));
    assert_eq!(data["traversal_errors"][0]["path"], "broken.wav");
    assert_eq!(data["traversal_errors"].as_array().unwrap().len(), 1);
}

#[test]
fn same_source_m4a_and_corrupt_frames() {
    if let Err(e) = Command::new("ffmpeg").arg("-version").output() {
        assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
        eprintln!("Install ffmpeg to run the same-source container test");
        return;
    }
    let f = Fixtures::new("codecs");
    fs::write(f.file("source.wav"), wav(44_100, 16_384, false)).unwrap();
    for (codec, name) in [
        ("aac", "lossy.m4a"),
        ("alac", "intact.m4a"),
        ("pcm_s16be", "intact.aiff"),
        ("flac", "intact.flac"),
    ] {
        assert!(Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(f.file("source.wav"))
            .args(["-c:a", codec])
            .arg(f.file(name))
            .status()
            .unwrap()
            .success());
    }
    fs::copy(f.file("lossy.m4a"), f.file("renamed.wav")).unwrap();
    let mut corrupt = fs::read(f.file("intact.m4a")).unwrap();
    let first = corrupt.windows(4).position(|w| w == b"mdat").unwrap() + 4;
    corrupt[first] = 0x40; // Unsupported ALAC element in packet one.
    fs::write(f.file("broken.m4a"), corrupt).unwrap();
    let mut damaged = fs::read(f.file("intact.flac")).unwrap();
    damaged[26] ^= 1; // First byte of STREAMINFO's reference checksum.
    fs::write(f.file("bad-checksum.flac"), damaged).unwrap();
    let data = f.assert_parity(&["broken.m4a", "bad-checksum.flac"]);
    assert_eq!(data["summary"]["known_lossy"], 2);
    let loose = &data["albums"][0];
    assert!(loose["path"].is_null());
    assert_eq!(loose["known_lossy"], 2);
    assert_eq!(loose["low_cutoff"]["eligible"], 4);
    assert_eq!(loose["low_cutoff"]["excluded"], 4);
    assert_eq!(loose["transcode"]["matched"], 0);
    assert_eq!(data["summary"]["clean"], 4);
    for path in ["lossy.m4a", "renamed.wav"] {
        assert_eq!(row(&data, path)["status"], "known_lossy");
        assert_eq!(row(&data, path)["format_label"], "AAC");
        assert_eq!(row(&data, path)["valid_frames"], 0);
    }
    assert_eq!(row(&data, "intact.m4a")["format_label"], "ALAC");
    for path in ["intact.m4a", "intact.aiff", "intact.flac"] {
        assert_eq!(row(&data, path)["valid_frames"], 16_384);
        assert_eq!(row(&data, path)["expected_frames"], 16_384);
        assert_eq!(
            row(&data, path)["verdict"],
            row(&data, "source.wav")["verdict"]
        );
    }
    assert_eq!(row(&data, "broken.m4a")["reason"], "decode_error");
    assert_eq!(
        row(&data, "bad-checksum.flac")["reason"],
        "verification_failed"
    );
}
