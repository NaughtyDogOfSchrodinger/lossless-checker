//! CLI contract for optional short-time measurements. No external encoder or audio files.
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use realfft::RealFftPlanner;
use serde_json::Value;

const WINDOW: usize = 8192;

// One repeatable frame of flat-spectrum noise up to the chosen frequency.
// Vary only the band limit to separate a 16.5 kHz cliff from a CD-rate edge.
fn noise(rate: usize, limit: usize) -> Vec<i16> {
    let fft = RealFftPlanner::<f64>::new().plan_fft_inverse(WINDOW);
    let mut bins = fft.make_input_vec();
    let mut seed = 42_u32;
    for (i, bin) in bins.iter_mut().enumerate().take(WINDOW / 2).skip(1) {
        if i * rate >= limit * WINDOW {
            break;
        }
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let phase = std::f64::consts::TAU * seed as f64 / u32::MAX as f64;
        (bin.im, bin.re) = phase.sin_cos();
    }
    let mut samples = fft.make_output_vec();
    fft.process(&mut bins, &mut samples).unwrap();
    let peak = samples.iter().map(|s| s.abs()).fold(0.0, f64::max);
    samples
        .iter()
        .map(|x| (28_000.0 * x / peak) as i16)
        .collect()
}

struct Library(PathBuf);

impl Library {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("lc-diagnostics-{name}-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn wav(&self, name: &str, rate: u32, channels: u16, samples: &[i16]) {
        let size = (samples.len() * 2) as u32;
        let mut data = b"RIFF".to_vec();
        data.extend((36 + size).to_le_bytes());
        data.extend(b"WAVEfmt \x10\0\0\0\x01\0");
        data.extend(channels.to_le_bytes());
        data.extend(rate.to_le_bytes());
        data.extend((rate * u32::from(channels) * 2).to_le_bytes());
        data.extend((channels * 2).to_le_bytes());
        data.extend(b"\x10\0data");
        data.extend(size.to_le_bytes());
        data.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
        fs::write(self.0.join(name), data).unwrap();
    }

    fn check(&self, path: &str, lang: &str, jobs: &str, diagnostics: bool) -> (String, Value) {
        let file = format!("report-{path}-{lang}-{jobs}-{diagnostics}.json");
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_lossless-checker"));
        cmd.current_dir(&self.0).args([
            "check", path, "--json", &file, "--lang", lang, "--jobs", jobs,
        ]);
        if diagnostics {
            cmd.arg("--diagnostics");
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "{cmd:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let data = fs::read(self.0.join(file)).unwrap();
        (
            String::from_utf8(out.stdout).unwrap(),
            serde_json::from_slice(&data).unwrap(),
        )
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn opt_in_measurements_preserve_per_file_results_and_do_not_mix_signals() {
    let lib = Library::new("dsp");
    let low = noise(44_100, 16_500);
    let stereo: Vec<i16> = low.repeat(5).into_iter().flat_map(|s| [s, 0]).collect();
    lib.wav("cliff.wav", 44_100, 2, &stereo);
    lib.wav("limited.wav", 96_000, 1, &noise(96_000, 16_500).repeat(5));
    lib.wav("edge.wav", 96_000, 1, &noise(96_000, 22_050).repeat(5));
    lib.wav("wide.wav", 96_000, 1, &noise(96_000, 40_000).repeat(5));
    lib.wav("few.wav", 44_100, 1, &low.repeat(2));
    lib.wav("short.wav", 44_100, 1, &low[..WINDOW - 1]);
    lib.wav("silent.wav", 44_100, 1, &[0; WINDOW]);
    lib.wav("low-rate.wav", 8_000, 1, &noise(8_000, 3_800));
    let tone: Vec<_> = (0..4 * WINDOW)
        .map(|i| (28_000.0 * (std::f64::consts::TAU * i as f64 / 44.1).sin()) as i16)
        .collect();
    lib.wav("tone.wav", 44_100, 1, &tone);

    let (plain, baseline) = lib.check(".", "en", "1", false);
    let (en, data) = lib.check(".", "en", "1", true);
    let (zh, parallel) = lib.check(".", "zh", "4", true);
    assert_eq!(data, parallel);
    assert_eq!(data["scanned"], 9);
    assert_eq!(baseline["albums"][0]["transcode"]["eligible"], 0);
    assert_eq!(
        data["albums"][0]["transcode"],
        serde_json::json!({
            "matched": 2, "eligible": 4, "excluded": 5, "ratio": 0.5, "limited": false
        })
    );
    assert_eq!(data["summary"], baseline["summary"]);
    assert!(!plain.contains("Lossy history diagnostic") && !plain.contains("Resampling edge"));
    let rows = data["results"].as_array().unwrap();
    for (i, row) in rows.iter().enumerate() {
        let name = row["path"].as_str().unwrap();
        let mut original = row.clone();
        let extra = original.as_object_mut().unwrap().remove("diagnostics");
        let ok = row["status"] == "ok";
        assert_eq!(extra.is_some(), ok, "{name}");
        assert_eq!(original, baseline["results"][i]);
        for (lang, text, history, edge) in [
            ("en", &en, "Lossy history diagnostic", "Resampling edge"),
            ("zh", &zh, "有损历史诊断", "升频边缘"),
        ] {
            let (single, doc) = lib.check(name, lang, "2", true);
            assert_eq!(doc["results"][0], *row);
            let line = text.lines().find(|line| line.contains(name)).unwrap();
            assert_eq!(line.contains(history), ok, "{line}");
            assert_eq!(line.contains(edge), ok, "{line}");
            assert_eq!(single.contains(history), ok, "{single}");
            assert_eq!(single.contains(edge), ok, "{single}");
            if let Some((_, diagnostic)) = line.split_once(history) {
                assert!(single.contains(diagnostic), "{single}");
            }
        }
    }

    let row = |name: &str| rows.iter().find(|r| r["path"] == name).unwrap();
    let cliff = row("cliff.wav");
    assert_eq!(cliff["verdict"], "suspect");
    let history = &cliff["diagnostics"]["lossy_history"];
    assert_eq!(history["channel_windows"], 10);
    assert_eq!(history["valid"], 5);
    assert_eq!(history["quiet"], 5);
    assert_eq!(history["combined"], true);
    assert_eq!(history["shape"], true);
    assert_eq!(history["hole_area_hz_s"], 0.0);
    let skipped = &cliff["diagnostics"]["upsampling"];
    assert_eq!(skipped["candidate"], Value::Null);
    assert_eq!(skipped["reason"], "not_high_rate");

    // Two upsampled verdicts with opposite diagnostic evidence.
    let limited = row("limited.wav");
    assert_eq!(limited["verdict"], "upsampled");
    let d = &limited["diagnostics"];
    assert_eq!(d["lossy_history"]["combined"], true);
    assert_eq!(d["upsampling"]["candidate"], Value::Null);
    assert_eq!(d["upsampling"]["reason"], "insufficient_lower_band");
    for (name, verdict, candidate) in [
        ("edge.wav", "upsampled", true),
        ("wide.wav", "clean", false),
    ] {
        assert_eq!(row(name)["verdict"], verdict);
        let d = &row(name)["diagnostics"];
        assert_eq!(d["lossy_history"]["combined"], false);
        assert_eq!(d["upsampling"]["candidate"], candidate);
        let edges = &d["upsampling"]["edges"];
        assert_eq!(edges[0]["hz"], 22_050);
        assert_eq!(edges[0]["sharp"], if candidate { 5 } else { 0 });
        assert_eq!(edges[2]["hz"], 48_000);
        assert_eq!(edges[2]["reason"], "unobservable");
    }
    for (name, reason) in [
        ("tone.wav", "insufficient_high_band"),
        ("few.wav", "too_few_windows"),
    ] {
        let h = &row(name)["diagnostics"]["lossy_history"];
        assert_eq!(h["reason"], reason);
        assert_eq!(h["combined"], Value::Null);
        assert!(en.contains(reason) && zh.contains(reason));
    }
    for (name, reason) in [
        ("silent.wav", "silence"),
        ("short.wav", "too_short"),
        ("low-rate.wav", "cutoff_band_unobservable"),
    ] {
        assert_eq!(row(name)["status"], "inconclusive");
        assert_eq!(row(name)["reason"], reason);
        assert!(row(name).get("verdict").is_none());
    }
}

impl Library {
    fn mode(&self, path: &str, mode: &str, lang: &str, jobs: &str, model: &str) -> (String, Value) {
        let file = format!(
            "{mode}-{lang}-{jobs}-{}.json",
            path.trim_start_matches("./")
        );
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_lossless-checker"));
        cmd.current_dir(&self.0).args([
            "check", path, "--json", &file, "--mode", mode, "--lang", lang, "--jobs", jobs,
        ]);
        if !model.is_empty() {
            cmd.arg("--lossprint").arg(self.0.join(model));
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "{cmd:?} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let data = fs::read(self.0.join(file)).unwrap();
        (
            String::from_utf8(out.stdout).unwrap(),
            serde_json::from_slice(&data).unwrap(),
        )
    }
}

#[test]
fn missing_model_preserves_dsp_without_fabricating_a_negative() {
    let lib = Library::new("fallback");
    let samples = noise(44100, 16500).repeat(12);
    lib.wav("cliff.wav", 44100, 1, &samples);
    lib.wav("short.wav", 44100, 1, &samples[..WINDOW]);
    lib.wav("empty.wav", 44100, 1, &[0; WINDOW]);
    lib.wav("high.wav", 96000, 1, &noise(96000, 22050).repeat(24));
    fs::write(lib.0.join("broken.wav"), b"not a WAV").unwrap();
    let (_, fast) = lib.mode(".", "fast", "en", "2", "");
    let (_, default) = lib.check(".", "en", "1", false);
    assert_eq!(fast, default);
    assert_eq!(fast["schema_version"], 2);
    assert!(fast.get("history_summary").is_none());
    for mode in ["deep", "forensic"] {
        let (text, data) = lib.mode(".", mode, "zh", "2", "missing");
        assert_eq!(data["schema_version"], 3);
        assert_eq!(data["mode"], mode);
        assert_eq!(data["summary"], fast["summary"]);
        assert_eq!(
            data["history_summary"],
            serde_json::json!({
                "alert":0, "no_signal":0, "abstain":3, "skipped":2
            })
        );
        assert_eq!(data["albums"][0]["transcode"]["eligible"], 0);
        for row in data["results"].as_array().unwrap() {
            let evidence = &row["evidence"];
            let model = &evidence["model"];
            assert!(model["score"].is_null());
            match row["path"].as_str().unwrap() {
                "cliff.wav" => {
                    assert_eq!(model["status"], "unavailable");
                    assert_eq!(model["reason"], "model_missing");
                    assert_eq!(row["verdict"], "suspect");
                    if mode == "forensic" {
                        assert_eq!(row["diagnostics"]["lossy_history"]["combined"], true);
                    }
                }
                "short.wav" => assert_eq!(model["reason"], "too_short"),
                "high.wav" => {
                    assert_eq!(model["reason"], "sample_rate");
                    assert_eq!(
                        evidence["sample_rate_origin"]["decision"],
                        "possible_upsampling"
                    );
                    assert_eq!(evidence["history"]["decision"], "abstain");
                }
                "empty.wav" | "broken.wav" => {
                    assert_eq!(model["status"], "skipped");
                    assert_eq!(evidence["history"]["decision"], "skipped");
                    assert!(row.get("verdict").is_none());
                }
                _ => panic!("unexpected file"),
            }
        }
        assert!(text.contains("model_missing") && text.contains("possible_upsampling"));
    }
}

#[cfg(unix)]
#[test]
fn local_adapter_conflicts_estimates_and_mixed_failures_match_in_both_languages() {
    use std::os::unix::fs::PermissionsExt;
    let lib = Library::new("model");
    let exe = "local lossprint";
    let path = lib.0.join(exe);
    fs::write(&path, r#"#!/usr/bin/env python3
import json, os, sys
if sys.argv[1:] == ['--version']:
    print('lossprint 1.1.0')
    sys.exit()
assert sys.argv[1:8] == ['-o','jsonl','--jobs','1','--threshold','0.5','--']
failed = False
for path in reversed(sys.argv[8:]):
    name = os.path.basename(path)
    if name == 'error.wav':
        print('lossprint: ' + path + ': model inference failed', file=sys.stderr)
        failed = True
        continue
    score = {'-文件 *.wav': .97, 'low.wav': .04, 'margin.wav': .57, 'full.wav': .05}[name]
    print(json.dumps(dict(path=path, transcode_probability=score,
        verdict='transcode' if score >= .5 else 'clean',
        encoder='ffmpeg_aac' if score >= .5 else None, bitrate_kbps=254.3 if score >= .5 else None)))
sys.exit(int(failed))
"#).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    let full = noise(44100, 22000).repeat(12);
    for name in ["-文件 *.wav", "margin.wav", "error.wav", "full.wav"] {
        lib.wav(name, 44100, 1, &full);
    }
    lib.wav("low.wav", 44100, 1, &noise(44100, 16500).repeat(12));
    let (en, data) = lib.mode(".", "forensic", "en", "1", exe);
    let (zh, parallel) = lib.mode(".", "forensic", "zh", "4", exe);
    assert_eq!(data, parallel);
    let (_, deep) = lib.mode(".", "deep", "en", "2", exe);
    assert_eq!(data["summary"], deep["summary"]);
    assert_eq!(data["albums"][0]["transcode"]["eligible"], 2);
    assert_eq!(
        data["history_summary"],
        serde_json::json!({
            "alert":1,"no_signal":1,"abstain":3,"skipped":0
        })
    );
    assert_eq!(
        deep["history_summary"],
        serde_json::json!({
            "alert":2,"no_signal":2,"abstain":1,"skipped":0
        })
    );
    for row in data["results"].as_array().unwrap() {
        let name = row["path"].as_str().unwrap();
        let (single, doc) = lib.mode(&format!("./{name}"), "forensic", "zh", "1", exe);
        assert_eq!(doc["results"][0], *row);
        let e = &row["evidence"];
        let reason = e["history"]["reason"].as_str().unwrap();
        for text in [&en, &zh, &single] {
            assert!(text.contains(reason), "{text}");
        }
        match name {
            "-文件 *.wav" => {
                assert_eq!(e["model"]["estimated_encoder"], "aac");
                assert_eq!(e["model"]["estimated_bitrate_kbps"], 254.3);
                assert_eq!(e["history"]["decision"], "alert");
                assert_eq!(row["verdict"], "clean");
                assert!(en.contains("cutoff_vs_model") && zh.contains("254.3 kbps"));
            }
            "low.wav" => assert_eq!(reason, "conflicting_evidence"),
            "margin.wav" => assert_eq!(reason, "ambiguous_score"),
            "error.wav" => {
                assert_eq!(reason, "inference");
                assert!(e["model"]["score"].is_null());
            }
            "full.wav" => assert_eq!(reason, "below_threshold"),
            _ => panic!("unexpected file"),
        }
    }
}
