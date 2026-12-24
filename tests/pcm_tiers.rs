use std::fs;
use std::path::Path;
use std::process::Command;

// Mono, 44.1 kHz, 8192 samples. Leave ample room for the FFT bin width and smoothing.
fn tone(hz: f64) -> Vec<u8> {
    let mut wav = b"RIFF\x24\x40\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x44\xac\0\0\x88\x58\x01\0\x02\0\x10\0data\0\x40\0\0".to_vec();
    for i in 0..8192 {
        let phase = std::f64::consts::TAU * hz * i as f64 / 44_100.0;
        wav.extend(((28_000.0 * phase.sin()) as i16).to_le_bytes());
    }
    wav
}

fn check(root: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_lossless-checker"))
        .current_dir(root)
        .arg("check")
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn single_batch_and_json_agree_in_both_languages() {
    let root = std::env::temp_dir().join(format!("lc-pcm-tiers-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let cases = [
        ("a.wav", 16_000.0, "suspect", "🚩", "<16.8 kHz"),
        ("b.wav", 18_000.0, "narrowed", "⚠️", "[16.8, 19) kHz"),
        ("c.wav", 20_000.0, "clean", "✅", "≥19 kHz"),
    ];
    for (name, hz, ..) in cases {
        fs::write(root.join(name), tone(hz)).unwrap();
    }

    for lang in ["en", "zh"] {
        let json_path = format!("{lang}.json");
        let batch = check(&root, &[".", "--lang", lang, "--json", &json_path]);
        let json: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join(json_path)).unwrap()).unwrap();
        for (i, (name, _, verdict, icon, range)) in cases.iter().copied().enumerate() {
            let single = check(&root, &[name, "--lang", lang]);
            assert!(single.contains(icon), "{single}");
            if verdict != "clean" {
                assert!(single.contains(range), "{single}");
            }
            assert!(
                batch
                    .lines()
                    .any(|line| line.contains(icon) && line.contains(range) && line.ends_with('1')),
                "{batch}"
            );
            assert_eq!(json["results"][i]["path"], name);
            assert_eq!(json["results"][i]["verdict"], verdict);
            assert_eq!(json["summary"][verdict], 1);
        }
    }
    fs::remove_dir_all(root).unwrap();
}
