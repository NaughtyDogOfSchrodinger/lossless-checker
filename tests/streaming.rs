//! Compare the same tones with only the right high-frequency component inverted.
use std::{fs, process::Command};

use serde_json::Value;

fn wav(channels: u16, polarity: i16) -> Vec<u8> {
    let bytes: u16 = channels * 2;
    let size = 44_100 * u32::from(bytes);
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0");
    wav.extend(channels.to_le_bytes());
    wav.extend(44_100u32.to_le_bytes());
    wav.extend(size.to_le_bytes());
    wav.extend(bytes.to_le_bytes());
    wav.extend(b"\x10\0data");
    wav.extend(size.to_le_bytes());
    for i in 0..44_100 {
        let t = std::f64::consts::TAU * i as f64 / 44_100.0;
        let low = (16_000.0 * (t * 1_000.0).sin()) as i16;
        let high = (8_000.0 * (t * 20_500.0).sin()) as i16;
        wav.extend((low + high).to_le_bytes());
        if channels == 2 {
            wav.extend((low + polarity * high).to_le_bytes());
        }
    }
    wav
}

#[test]
fn in_phase_and_opposing_highs_match_the_mono_reference() {
    let root = std::env::temp_dir().join(format!("lc-phase-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    for (name, channels, polarity) in [
        ("mono.wav", 1, 1),
        ("plus.wav", 2, 1),
        ("reverse.wav", 2, -1),
    ] {
        fs::write(root.join(name), wav(channels, polarity)).unwrap();
    }
    let output = Command::new(env!("CARGO_BIN_EXE_lossless-checker"))
        .current_dir(&root)
        .args(["check", ".", "--jobs", "2", "--json", "scan.json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let report: Value = serde_json::from_slice(&fs::read(root.join("scan.json")).unwrap()).unwrap();
    fs::remove_dir_all(&root).unwrap();
    let results = report["results"].as_array().unwrap();
    assert_eq!(results.len(), 3);
    let reference = results[0]["cutoff_hz"].as_f64().unwrap();
    // Frozen mono analyzer on the same WAV, to the nearest Hz.
    assert!(
        (reference - 20_537.0).abs() <= 44_100.0 / 8192.0,
        "{reference}"
    );
    assert!(results[0].get("stereo").is_none());
    for r in results {
        assert_eq!(r["valid_frames"], 44_100);
        assert_eq!(r["verdict"], "clean");
        assert!((r["cutoff_hz"].as_f64().unwrap() - reference).abs() <= 44_100.0 / 8192.0);
    }
    assert_eq!(results[1]["stereo"]["bands"][0]["reason"], "dual_mono");
    let bands = results[2]["stereo"]["bands"].as_array().unwrap();
    assert!(bands[0]["mid_share"].as_f64().unwrap() > 0.999);
    let high = bands.last().unwrap();
    assert!(high["side_share"].as_f64().unwrap() > 0.999);
    assert!(high["correlation"].as_f64().unwrap() < -0.999);
}
