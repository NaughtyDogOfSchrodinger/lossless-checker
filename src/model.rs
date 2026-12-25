//! Optional, local lossprint 1.1.0 CLI adapter. Never invoked for fast scans.
//! The CLI emits one JSON line per success, potentially in a different order.

use std::collections::HashMap;
use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::check::{Outcome, State};

const VERSION: &str = "lossprint 1.1.0";
const MAX_FILES: usize = 128;
// Leave room in the Windows command line for the executable, options and quoting.
const MAX_PATH_BYTES: usize = 24_000;
const MAX_OUTPUT: u64 = 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct ModelEvidence {
    pub status: &'static str,
    pub reason: Option<&'static str>,
    pub score: Option<f64>,
    pub estimated_encoder: Option<String>,
    pub estimated_bitrate_kbps: Option<f64>,
    pub planned_coverage: Option<f64>,
    /// Both interval lists contain [start frame, frame count] at the original rate.
    pub planned_windows: Vec<[u64; 2]>,
    pub unsampled_ranges: Vec<[u64; 2]>,
}

impl ModelEvidence {
    fn absent(status: &'static str, reason: &'static str) -> Self {
        Self {
            status,
            reason: Some(reason),
            score: None,
            estimated_encoder: None,
            estimated_bitrate_kbps: None,
            planned_coverage: None,
            planned_windows: Vec::new(),
            unsampled_ranges: Vec::new(),
        }
    }

    fn scored(input: &Input, row: Row) -> Self {
        let planned_windows = windows(input.frames, input.rate);
        let mut unsampled_ranges = Vec::new();
        let mut end = 0;
        for &[start, count] in &planned_windows {
            if start > end {
                unsampled_ranges.push([end, start - end]);
            }
            end = end.max(start + count);
        }
        if end < input.frames {
            unsampled_ranges.push([end, input.frames - end]);
        }
        let missed: u64 = unsampled_ranges.iter().map(|r| r[1]).sum();
        let coverage = (input.frames - missed) as f64 / input.frames as f64;
        Self {
            status: "ok",
            reason: None,
            score: Some(row.transcode_probability),
            estimated_encoder: match row.encoder.as_deref() {
                Some("ffmpeg_aac") => Some("aac".to_owned()),
                _ => row.encoder,
            },
            estimated_bitrate_kbps: row.bitrate_kbps,
            planned_coverage: Some(coverage),
            planned_windows,
            unsampled_ranges,
        }
    }
}

// Reproduce the v1.1 planner used by benchmark/lossprint/run.py. Its JSONL
// doesn't report actual window positions. Count overlapping regions once.
fn windows(total: u64, rate: u32) -> Vec<[u64; 2]> {
    let length = u64::from(rate) * 29 / 2;
    if total <= length {
        return vec![[0, total]];
    }
    let lo = 0.04 * total as f64;
    let hi = 0.96 * total as f64 - length as f64;
    if hi <= lo {
        let start = lo as u64;
        return vec![[start, length.min(total - start)]];
    }
    let step = (hi - lo) / 5.0;
    (0..6)
        .map(|i| [(lo + i as f64 * step) as u64, length])
        .collect()
}

struct Input {
    slot: usize,
    path: String,
    frames: u64,
    rate: u32,
}

fn input(slot: usize, track: &Outcome) -> Result<Input, &'static str> {
    let rate = track.info.sample_rate.ok_or("sample_rate")?;
    if !matches!(rate, 44_100 | 48_000) {
        return Err("sample_rate");
    }
    if !matches!(track.info.channels, Some(1 | 2)) {
        return Err("channel_count");
    }
    let frames = track.info.valid_frames;
    if frames < 2 * u64::from(rate) {
        return Err("too_short");
    }
    let ext = track
        .path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let codec = track.info.format_label.as_deref().unwrap_or_default();
    match ext.to_ascii_lowercase().as_str() {
        "flac" if codec == "FLAC" => (),
        "wav" | "aif" | "aiff" if codec.starts_with("PCM_") => (),
        _ => return Err("container"),
    }
    // Absolute paths avoid option parsing and preserve exact JSON path identity.
    let absolute = std::path::absolute(&track.path).map_err(|_| "input_path")?;
    let path = absolute.to_str().ok_or("non_utf8_path")?;
    if path.len() + 3 > MAX_PATH_BYTES {
        return Err("path_too_long");
    }
    Ok(Input {
        slot,
        path: path.to_owned(),
        frames,
        rate,
    })
}

#[derive(Deserialize)]
struct Row {
    path: String,
    transcode_probability: f64,
    verdict: String,
    encoder: Option<String>,
    bitrate_kbps: Option<f64>,
}

impl Row {
    fn valid(&self) -> bool {
        let p = self.transcode_probability;
        let expected = if p >= 0.5 { "transcode" } else { "clean" };
        (0.0..=1.0).contains(&p)
            && self.verdict == expected
            && !self
                .bitrate_kbps
                .is_some_and(|v| !v.is_finite() || v <= 0.0)
            && !self.encoder.as_ref().is_some_and(|name| {
                name.is_empty()
                    || name.len() > 32
                    || !name
                        .bytes()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
            })
    }
}

// A nonzero exit can still carry a valid subset of scores. Reject a broken
// protocol for the batch rather than guess which prediction belongs to a file.
fn parse(
    batch: &[Input],
    success: bool,
    stdout: &[u8],
    stderr: &[u8],
    result: &mut [ModelEvidence],
) -> Result<(), &'static str> {
    let mut pending: HashMap<_, _> = batch.iter().map(|i| (i.path.as_str(), i)).collect();
    for line in std::str::from_utf8(stdout)
        .map_err(|_| "invalid_output")?
        .lines()
    {
        let row: Row = serde_json::from_str(line).map_err(|_| "invalid_output")?;
        let i = pending.remove(row.path.as_str()).ok_or("invalid_output")?;
        if !row.valid() {
            return Err("invalid_output");
        }
        result[i.slot] = ModelEvidence::scored(i, row);
    }
    if !success && pending.is_empty() {
        return Err("process");
    }
    let stderr = String::from_utf8_lossy(stderr);
    for (path, i) in pending {
        let prefix = format!("lossprint: {path}: ");
        let detail = stderr.lines().find_map(|line| line.strip_prefix(&prefix));
        let reason = match detail {
            Some(s) if s.starts_with("model inference failed") => "inference",
            Some(_) => "decode",
            None if success => "missing_output",
            None => "process",
        };
        result[i.slot] = ModelEvidence::absent("error", reason);
    }
    Ok(())
}

// Drain both pipes concurrently to avoid a full stderr pipe blocking stdout.
// A wedged executable, or a wrapper retaining inherited pipes, cannot hold up
// the scan indefinitely. Do not copy child stderr into the user's report.
fn capture(command: &mut Command, timeout: Duration) -> Result<Output, &'static str> {
    fn drain(pipe: impl Read + Send + 'static) -> thread::JoinHandle<io::Result<Vec<u8>>> {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            pipe.take(MAX_OUTPUT + 1).read_to_end(&mut bytes)?;
            Ok(bytes)
        })
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                "model_missing"
            } else {
                "process"
            }
        })?;
    let stdout = drain(child.stdout.take().unwrap());
    let stderr = drain(child.stderr.take().unwrap());
    let start = Instant::now();
    let status = loop {
        let failure = match child.try_wait() {
            Ok(Some(status)) if stdout.is_finished() && stderr.is_finished() => break status,
            Err(_) => "process",
            _ if start.elapsed() >= timeout => "timeout",
            _ => {
                thread::sleep(Duration::from_millis(10));
                continue;
            }
        };
        let _ = child.kill();
        let _ = child.wait();
        return Err(failure);
    };
    let stdout = stdout
        .join()
        .map_err(|_| "process")?
        .map_err(|_| "process")?;
    let stderr = stderr
        .join()
        .map_err(|_| "process")?
        .map_err(|_| "process")?;
    if stdout.len() as u64 > MAX_OUTPUT || stderr.len() as u64 > MAX_OUTPUT {
        return Err("output_limit");
    }
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

fn check_version(binary: &Path) -> Result<(), &'static str> {
    #[cfg(windows)]
    if binary
        .extension()
        .is_some_and(|ext| !ext.eq_ignore_ascii_case("exe"))
    {
        // Windows runs batch files through cmd.exe, which can reinterpret paths.
        return Err("version_check_failed");
    }
    let out = capture(
        Command::new(binary).arg("--version"),
        Duration::from_secs(5),
    )?;
    if !out.status.success() {
        return Err("version_check_failed");
    }
    if std::str::from_utf8(&out.stdout).map(str::trim) != Ok(VERSION) {
        return Err("version_mismatch");
    }
    Ok(())
}

fn score_batch(binary: &Path, batch: &[Input], results: &mut [ModelEvidence]) {
    let mut cmd = Command::new(binary);
    cmd.args(["-o", "jsonl", "--jobs", "1", "--threshold", "0.5", "--"])
        .args(batch.iter().map(|i| &i.path));
    let timeout = Duration::from_secs(10 + 15 * batch.len() as u64);
    let scored = capture(&mut cmd, timeout).and_then(|out| {
        parse(
            batch,
            out.status.success(),
            &out.stdout,
            &out.stderr,
            results,
        )
    });
    if let Err(reason) = scored {
        for i in batch {
            results[i.slot] = ModelEvidence::absent("error", reason);
        }
    }
}

/// At most one process at a time. Dispatch by input eligibility, never by DSP verdict.
pub fn scan(binary: Option<&Path>, outcomes: &[Outcome]) -> Vec<ModelEvidence> {
    let binary = binary.unwrap_or_else(|| Path::new("lossprint"));
    let mut results = Vec::with_capacity(outcomes.len());
    let mut checked = None;
    let mut batch = Vec::new();
    let mut bytes = 0;
    for (slot, track) in outcomes.iter().enumerate() {
        if !matches!(track.state, State::Ok { .. }) {
            results.push(ModelEvidence::absent("skipped", track.state.status()));
            continue;
        }
        let input = match input(slot, track) {
            Ok(i) => i,
            Err(reason) => {
                results.push(ModelEvidence::absent("unsupported", reason));
                continue;
            }
        };
        if let Err(reason) = *checked.get_or_insert_with(|| check_version(binary)) {
            results.push(ModelEvidence::absent("unavailable", reason));
            continue;
        }
        let size = input.path.len() + 3;
        if batch.len() == MAX_FILES || bytes + size > MAX_PATH_BYTES {
            score_batch(binary, &batch, &mut results);
            batch.clear();
            bytes = 0;
        }
        bytes += size;
        batch.push(input);
        results.push(ModelEvidence::absent("error", "missing_output"));
    }
    if !batch.is_empty() {
        score_batch(binary, &batch, &mut results);
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(slot: usize, path: &str, seconds: u64) -> Input {
        Input {
            slot,
            path: path.to_owned(),
            rate: 44_100,
            frames: 44_100 * seconds,
        }
    }

    fn score(input: &Input) -> ModelEvidence {
        ModelEvidence::scored(
            input,
            Row {
                path: input.path.clone(),
                transcode_probability: 0.9,
                verdict: "transcode".into(),
                encoder: Some("ffmpeg_aac".into()),
                bitrate_kbps: Some(136.5),
            },
        )
    }

    #[test]
    fn window_edges_overlaps_and_gaps_match_pinned_adapter() {
        assert_eq!(windows(639_450, 44_100), [[0, 639_450]]);
        let fifteen = score(&fixture(0, "clip", 15));
        assert_eq!(fifteen.planned_windows, [[26_460, 635_040]]);
        assert_eq!(fifteen.unsampled_ranges, [[0, 26_460]]);
        let overlapping = score(&fixture(0, "clip", 20));
        assert_eq!(overlapping.planned_windows.len(), 6);
        assert!((overlapping.planned_coverage.unwrap() - 0.92).abs() < 1e-5);
        assert_eq!(overlapping.unsampled_ranges.len(), 2);
        let long = score(&fixture(0, "track", 180));
        assert_eq!(long.unsampled_ranges.len(), 7);
        assert_eq!(long.planned_coverage, Some(87.0 / 180.0));
        assert_eq!(long.estimated_encoder.as_deref(), Some("aac"));
        assert_eq!(long.estimated_bitrate_kbps, Some(136.5));
    }

    #[test]
    fn reorder_successful_rows_and_preserve_explicit_failures() {
        let batch = [
            fixture(0, "a", 2),
            fixture(1, "b", 3),
            fixture(2, "c", 4),
            fixture(3, "d", 5),
            fixture(4, "e", 6),
        ];
        let mut out = vec![ModelEvidence::absent("error", "missing_output"); batch.len()];
        let stdout = br#"{"path":"d","transcode_probability":0.1,"verdict":"clean","encoder":null,"bitrate_kbps":null}
{"path":"b","transcode_probability":0.5,"verdict":"transcode","encoder":"mp3","bitrate_kbps":136.5}"#;
        let stderr = b"lossprint: a: model inference failed: example\nlossprint: c: could not decode audio\n";
        parse(&batch, false, stdout, stderr, &mut out).unwrap();
        assert_eq!(out[0].reason, Some("inference"));
        assert_eq!(out[1].status, "ok");
        assert_eq!(out[1].score, Some(0.5));
        assert_eq!(out[1].estimated_bitrate_kbps, Some(136.5));
        assert_eq!(out[2].reason, Some("decode"));
        assert_eq!(out[3].score, Some(0.1));
        assert_eq!(out[4].reason, Some("process"));
        for i in [0, 2, 4] {
            assert_eq!(out[i].status, "error");
            assert_eq!(out[i].score, None);
            assert!(out[i].planned_coverage.is_none() && out[i].planned_windows.is_empty());
        }
        parse(&batch, true, b"", b"", &mut out).unwrap();
        assert!(out
            .iter()
            .all(|e| e.reason == Some("missing_output") && e.score.is_none()));
    }

    #[test]
    fn invalid_protocol_never_supplies_a_default_score() {
        let batch = [fixture(0, "a", 10)];
        let mut out = [ModelEvidence::absent("error", "missing_output")];
        let valid = r#"{"path":"a","transcode_probability":0.7,"verdict":"transcode","encoder":"opus","bitrate_kbps":120}"#;
        for line in [
            format!("{valid}\n{valid}"),
            valid.replace("0.7", "1.1"),
            valid.replace("0.7", "false"),
            valid.replace("0.7", "0.3"),
            valid.replace("opus", "mp3\\nforged"),
            valid.replace("120", "-1"),
            valid.replace("\"a\"", "\"b\""),
            "malformed".to_owned(),
        ] {
            assert_eq!(
                parse(&batch, true, line.as_bytes(), b"", &mut out),
                Err("invalid_output")
            );
        }
        assert_eq!(
            parse(&batch, false, valid.as_bytes(), b"", &mut out),
            Err("process")
        );
    }

    #[test]
    fn version_probe_and_deadline_are_bounded() {
        // Invoke the same test harness as a deliberately blocked child on all platforms.
        const CHILD: &str = "LOSSLESS_CHECKER_TEST_HUNG_CLI";
        if std::env::var_os(CHILD).is_some() {
            thread::sleep(Duration::from_secs(2));
            return;
        }
        let missing =
            std::env::temp_dir().join(format!("missing-lossprint-{}.exe", std::process::id()));
        assert_eq!(check_version(&missing), Err("model_missing"));
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .arg("version_probe_and_deadline_are_bounded")
            .env(CHILD, "1");
        assert_eq!(
            capture(&mut command, Duration::from_millis(50)).unwrap_err(),
            "timeout"
        );
    }
}
