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
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("lc-diagnostics-{}", std::process::id()));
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
    let lib = Library::new();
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
