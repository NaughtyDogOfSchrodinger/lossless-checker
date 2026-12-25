//! End-to-end album grouping with temporary, generated files.
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use serde_json::{json, Value};

fn native(path: &str) -> String {
    path.replace('/', std::path::MAIN_SEPARATOR_STR)
}

struct Library(PathBuf);

impl Library {
    fn new(kind: &str) -> Self {
        let path = std::env::temp_dir().join(format!("lc-album-{kind}-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn add(&self, name: &str, data: &[u8]) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }

    fn run(&self, args: &[&str]) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_lossless-checker"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn pcm(&self, path: &str, lang: &str, jobs: &str, out: &str) -> (String, Value) {
        let text = self.run(&["check", path, "--lang", lang, "--jobs", jobs, "--json", out]);
        let bytes = fs::read(self.0.join(out)).unwrap();
        (text, serde_json::from_slice(&bytes).unwrap())
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn tone(rate: u32, hz: f64) -> Vec<u8> {
    let mut wav = b"RIFF\x24\x40\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * 2).to_le_bytes());
    wav.extend(b"\x02\0\x10\0data\0\x40\0\0");
    for i in 0..8192 {
        let phase = std::f64::consts::TAU * hz * i as f64 / rate as f64;
        wav.extend(((28_000.0 * phase.sin()) as i16).to_le_bytes());
    }
    wav
}

#[test]
fn rank_comparable_evidence_without_changing_tracks() {
    let lib = Library::new("pcm");
    let suspect = tone(44100, 16_000.0);
    let clean = tone(44100, 20_000.0);
    for i in 0..10 {
        let disc = if i < 5 { "CD1" } else { "Disc 02" };
        lib.add(
            &format!("Artist/Z/{disc}/{i}.wav"),
            if i < 8 { &suspect } else { &clean },
        );
        lib.add(
            &format!("Artist/A/{i}.wav"),
            if i < 1 { &suspect } else { &clean },
        );
    }
    lib.add("Artist/Z/truncated.wav", &clean[..4096]);
    lib.add("Artist/Z/invalid.wav", b"not a wave");
    lib.add("Artist/Z/silent.wav", &tone(44100, 0.0));
    lib.add("Artist/Z/high.wav", &tone(96000, 31_000.0));
    lib.add("Artist/Z/up.wav", &tone(96000, 20_000.0));
    lib.add("Other/Z/1.wav", &suspect);
    lib.add("Other/Z/bonus/1.wav", &suspect);
    lib.add("loose.wav", &suspect);
    let (en, data) = lib.pcm(".", "en", "1", "en.json");
    let (zh, parallel) = lib.pcm(".", "zh", "4", "zh.json");
    assert_eq!(data, parallel);
    let albums = data["albums"].as_array().unwrap();
    let names: Vec<_> = albums.iter().map(|r| &r["path"]).collect();
    assert_eq!(
        json!(names),
        json!([
            native("Artist/Z"),
            native("Artist/A"),
            native("Other/Z"),
            native("Other/Z/bonus"),
            null
        ])
    );
    let first = &albums[0];
    assert_eq!(first["total"], 15);
    let expected = json!({"matched":8, "eligible":10, "excluded":5, "ratio":0.8, "limited":false});
    assert_eq!(first["same_cutoff"], expected);
    assert_eq!(first["low_cutoff"], expected);
    assert_eq!(
        first["upsampled"],
        json!({"matched":1, "eligible":2, "excluded":13, "ratio":0.5, "limited":true})
    );
    assert_eq!(first["transcode"]["eligible"], 0);
    assert!(first["transcode"]["ratio"].is_null());
    assert_eq!(albums[1]["same_cutoff"]["matched"], 1);
    assert_eq!(albums[2]["same_cutoff"]["limited"], true);
    assert!(en.contains("8/10 (80.0%, excluded 5)"));
    assert!(zh.contains("8/10 (80.0%, 排除 5)"));
    assert!(en.contains("1/2* (50.0%, excluded 13)"));
    for report in [en, zh] {
        let mut rest = report.as_str();
        for name in &names[..4] {
            let label = format!("  {}  (", name.as_str().unwrap());
            rest = rest.split_once(&label).unwrap().1;
        }
    }
    // The same track in a narrower scan and as an explicit single file.
    let (_, sub) = lib.pcm("Artist/Z", "zh", "2", "sub.json");
    assert_eq!(sub["albums"][0]["path"], ".");
    assert!(sub["albums"][1]["path"].is_null());
    let (_, single) = lib.pcm("Artist/Z/CD1/0.wav", "zh", "1", "one.json");
    assert_eq!(single["albums"], json!([]));
    for (doc, path) in [(&data, "Artist/Z/CD1/0.wav"), (&sub, "CD1/0.wav")] {
        let mut row = doc["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["path"] == native(path))
            .unwrap()
            .clone();
        row["path"] = json!("0.wav");
        assert_eq!(row, single["results"][0]);
    }
}

fn dsf(blocks: u64) -> Vec<u8> {
    let size = blocks * 4096;
    let mut bytes = b"DSD ".to_vec();
    for n in [28, size + 92, 0] {
        bytes.extend(n.to_le_bytes());
    }
    bytes.extend(b"fmt ");
    bytes.extend(52_u64.to_le_bytes());
    for n in [1_u32, 0, 1, 1, 2_822_400, 1] {
        bytes.extend(n.to_le_bytes());
    }
    bytes.extend((size * 8).to_le_bytes());
    bytes.extend(4096_u32.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend((12 + size).to_le_bytes());
    bytes.resize(92 + size as usize, 0x69);
    bytes
}

#[test]
fn dsd_uses_the_same_folder_rules_and_excludes_errors_and_unsupported_files() {
    let lib = Library::new("dsd");
    lib.add("Artist/Z/CD1/1.dsf", &dsf(16));
    lib.add("Artist/Z/CD2/2.dsf", &dsf(16));
    lib.add("Artist/Z/CD2/short.dsf", &dsf(1));
    lib.add("Artist/Z/bad.dsf", b"broken");
    lib.add("Artist/A/short.dsf", &dsf(1));
    let json = lib.run(&[
        "check-dsd",
        ".",
        "--album-summary",
        "--format",
        "json",
        "--jobs",
        "2",
    ]);
    let data: Value = serde_json::from_str(&json).unwrap();
    let rows = data["albums"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["path"], native("Artist/Z"));
    assert_eq!(
        rows[0]["dsd_suspicious"],
        json!({"matched":2, "eligible":2, "excluded":2, "ratio":1.0, "limited":true})
    );
    assert_eq!(rows[1]["path"], native("Artist/A"));
    assert_eq!(rows[1]["dsd_suspicious"]["eligible"], 0);
    assert!(rows[1]["dsd_suspicious"]["ratio"].is_null());
    let en = lib.run(&[
        "check-dsd",
        ".",
        "--album-summary",
        "--lang",
        "en",
        "--jobs",
        "1",
    ]);
    assert!(en.find(&native("Artist/Z  (")).unwrap() < en.find(&native("Artist/A  (")).unwrap());
    assert!(en.contains("Suspicious DSD 2/2* (100.0%, excluded 2)"));
    let multi: Value = serde_json::from_str(&lib.run(&[
        "check-dsd",
        "Artist/Z",
        "Artist/A",
        "--album-summary",
        "--format",
        "json",
    ]))
    .unwrap();
    assert_eq!(multi["albums"][0]["path"], "Z");
    assert_eq!(multi["albums"][1]["path"], "A");
    assert_eq!(
        multi["albums"][0]["dsd_suspicious"],
        rows[0]["dsd_suspicious"]
    );
    // Reverse order, change locale and job count, and repeat the first disc
    // via an absolute path. No repeated track should inflate the ratio.
    let absolute = lib.0.join("Artist/Z/CD1").canonicalize().unwrap();
    let overlapping: Value = serde_json::from_str(&lib.run(&[
        "check-dsd",
        "Artist/A",
        "./Artist/Z",
        absolute.to_str().unwrap(),
        "Artist/Z",
        "--album-summary",
        "--format",
        "json",
        "--lang",
        "en",
        "--jobs",
        "1",
    ]))
    .unwrap();
    assert_eq!(multi, overlapping);
    let discs: Value = serde_json::from_str(&lib.run(&[
        "check-dsd",
        "Artist/Z/CD2",
        "Artist/Z/CD1",
        "--album-summary",
        "--format",
        "json",
    ]))
    .unwrap();
    assert_eq!(discs["albums"].as_array().unwrap().len(), 1);
    assert_eq!(discs["albums"][0]["path"], ".");
    assert_eq!(discs["albums"][0]["total"], 3);
    assert_eq!(discs["albums"][0]["dsd_suspicious"]["excluded"], 1);
    let one: Value = serde_json::from_str(&lib.run(&[
        "check-dsd",
        "Artist/Z/CD1/1.dsf",
        "--format",
        "json",
        "--jobs",
        "1",
    ]))
    .unwrap();
    assert!(one.get("albums").is_none());
    let album_track = data["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["file"].as_str().unwrap().ends_with("1.dsf"))
        .unwrap();
    assert_eq!(one["results"][0]["status"], album_track["status"]);
}

#[test]
fn dsd_resolves_overlapping_roots_without_rewriting_track_paths() {
    let lib = Library::new("dsd-overlap");
    lib.add("Artist/Z/CD1/one.dsf", &dsf(16));
    lib.add("Artist/Z/CD1/broken.dsf", b"invalid");
    let direct = "Artist/Z";
    let alias = "Artist/Z/CD1/../CD1";
    let run = |paths: &[&str], summary: bool| -> Value {
        let mut args = vec!["check-dsd", "--format", "json"];
        if summary {
            args.push("--album-summary");
        }
        args.extend_from_slice(paths);
        serde_json::from_str(&lib.run(&args)).unwrap()
    };
    let one = run(&[direct], true);
    assert_eq!(one["scanned"], 2);
    assert_eq!(one["albums"][0]["path"], ".");
    assert_eq!(one["albums"][0]["total"], 2);
    assert_eq!(one["albums"][0]["dsd_suspicious"]["excluded"], 1);
    for paths in [[direct, alias], [alias, direct]] {
        assert_eq!(run(&paths, true), one);
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("CD1", lib.0.join("Artist/Z/disc-link")).unwrap();
        assert_eq!(run(&[direct, "./Artist/Z/disc-link"], true), one);
    }
    let plain = run(&[direct, alias], false);
    assert!(plain.get("albums").is_none());
    assert_eq!(plain["results"], one["results"]);
    assert_eq!(plain["errors"], one["errors"]);
    for group in ["results", "errors"] {
        let path = plain[group][0]["file"].as_str().unwrap();
        assert!(std::path::Path::new(path).is_relative(), "{path}");
    }
}
