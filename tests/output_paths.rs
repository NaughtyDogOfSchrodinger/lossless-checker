//! Run the real CLI only on files made inside a fresh temporary directory.
use std::fs;
use std::path::PathBuf;
use std::process::Command;

struct Sandbox(PathBuf);

impl Sandbox {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("lc-{test}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        fs::create_dir(dir.join("audio")).unwrap();
        Self(dir)
    }

    fn run(&self, args: &[&str], success: bool) {
        let output = Command::new(env!("CARGO_BIN_EXE_lossless-checker"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            output.status.success(),
            success,
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        if !success {
            assert!(output.stdout.is_empty(), "partial report for {args:?}");
        }
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn batch_reserves_both_paths_before_writing() {
    let temp = Sandbox::new("reports");
    let source = temp.0.join("audio/source.wav");
    let wav = b"RIFF\x24\x40\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x44\xac\0\0\x88\x58\x01\0\x02\0\x10\0data\0\x40\0\0";
    let samples = [0u8, 8, 0, 0, 0, 248, 0, 0].repeat(2048);
    let bytes = [&wav[..], &samples].concat();
    fs::write(&source, &bytes).unwrap();
    fs::hard_link(&source, temp.0.join("hard")).unwrap();
    fs::write(temp.0.join("old"), b"previous").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(&source, temp.0.join("link")).unwrap();
        symlink("missing", temp.0.join("dangling")).unwrap();
        symlink("audio", temp.0.join("alias")).unwrap();
    }
    for path in [
        "audio/source.wav",
        "audio/../audio/source.wav",
        "hard",
        "old",
        "new",
        "audio/../new",
        #[cfg(unix)]
        "link",
        #[cfg(unix)]
        "dangling",
    ] {
        for (report, json) in [("new", path), (path, "new")] {
            temp.run(
                &["check", "audio", "--report", report, "--json", json],
                false,
            );
            assert_eq!(fs::read(&source).unwrap(), bytes);
            assert_eq!(fs::read(temp.0.join("old")).unwrap(), b"previous");
            assert!(!temp.0.join("new").exists());
            assert!(!temp.0.join("missing").exists());
        }
    }
    #[cfg(unix)]
    {
        temp.run(
            &["check", "audio", "--report", "audio/x", "--json", "alias/x"],
            false,
        );
        assert!(!temp.0.join("audio/x").exists());
    }
    temp.run(
        &["check", "audio", "--report", "new", "--json", "new.json"],
        true,
    );
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(temp.0.join("new.json")).unwrap()).unwrap();
    assert_eq!(json["scanned"], 1);
    assert!(!fs::read(temp.0.join("new")).unwrap().is_empty());
}

#[test]
fn spectrum_csv_never_truncates_an_input_or_previous_export() {
    let temp = Sandbox::new("spectrum");
    let source = temp.0.join("source.dsf");
    // DSF mono, one block of 65,536 samples.
    let mut dsf = b"DSD ".to_vec();
    for field in [28u64, 92 + 8192, 0] {
        dsf.extend(field.to_le_bytes());
    }
    dsf.extend(b"fmt ");
    dsf.extend(52u64.to_le_bytes());
    for field in [1u32, 0, 1, 1, 2_822_400, 1, 65_536, 0, 8192, 0] {
        dsf.extend(field.to_le_bytes());
    }
    dsf.extend(b"data");
    dsf.extend(8204u64.to_le_bytes());
    dsf.extend([0x69; 8192]);
    fs::write(&source, &dsf).unwrap();
    fs::hard_link(&source, temp.0.join("hard")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&source, temp.0.join("link")).unwrap();
    for path in [
        "source.dsf",
        "audio/../source.dsf",
        "hard",
        #[cfg(unix)]
        "link",
    ] {
        temp.run(
            &[
                "export-spectrum",
                "source.dsf",
                "--fft-size",
                "1024",
                "-o",
                path,
            ],
            false,
        );
        assert_eq!(fs::read(&source).unwrap(), dsf);
    }
    temp.run(
        &["export-spectrum", "source.dsf", "--fft-size", "1024"],
        true,
    );
    let csv = temp.0.join("source.dsf.spectrum.csv");
    let first = fs::read(&csv).unwrap();
    assert!(first.starts_with(b"frequency_hz,power_db\n"));
    temp.run(
        &["export-spectrum", "source.dsf", "--fft-size", "1024"],
        false,
    );
    assert_eq!(fs::read(&csv).unwrap(), first);
}
