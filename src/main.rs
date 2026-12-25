// Stream PCM into per-channel spectra. The default classifier flags limited
// bandwidth for review. Short-time diagnostics estimate prior compression
// and resampling independently. Neither measurement establishes provenance.
//
// Native DSD analysis and spectrum export operate on the raw 1-bit streams.

mod album;
mod check;
mod decode;
mod diagnostics;
mod dsd;
mod evidence;
mod i18n;
mod model;
mod output;
mod report;
mod spectrum;
mod verdict;

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::exit;
use std::sync::atomic::{AtomicUsize, Ordering};

use clap::{Parser, Subcommand, ValueEnum};
use rayon::prelude::*;

use check::{analyze_file, Outcome};
use dsd::judge::DsdThresholds;
use dsd::{run_check_dsd, run_export_spectrum, ChannelSel, DsdCheckArgs, ExportArgs};
use evidence::Mode;
use i18n::Lang;
use report::{build_json, build_single_report, build_text_report, TraversalError};
use spectrum::SpectrumOpts;

#[derive(Parser)]
#[command(name = "lossless-checker", version)]
#[command(about = "Detect fake-lossless audio (PCM transcodes/upsampled hi-res) and fake DSD", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Detect fake-lossless PCM (lossy transcodes / upsampled hi-res). Scans a file or folder.
    Check(CheckArgs),
    /// Detect fake DSD (PCM/lossy "washed" into DSD) via native noise-shaping analysis (no ffmpeg).
    CheckDsd(CheckDsdArgs),
    /// Export one DSD file's power spectrum to CSV (frequency_hz,power_db) for plotting.
    ExportSpectrum(ExportSpectrumArgs),
}

#[derive(Parser)]
struct CheckArgs {
    /// Path to a single audio file, or a directory to scan recursively
    path: PathBuf,

    /// Analysis mode. Only deep and forensic use the optional local model.
    #[arg(long, value_enum, default_value = "fast")]
    mode: Mode,

    /// Trusted lossprint 1.1.0 executable (default: lossprint on PATH).
    #[arg(long, value_name = "PATH")]
    lossprint: Option<PathBuf>,

    /// Peak-relative cutoff threshold, in dB below the spectral peak. This is the default detection
    /// method: the cutoff is the highest frequency whose energy stays within this many dB of the
    /// track's own peak. Calibrated to 65.0; override only for debugging.
    #[arg(long, default_value_t = 65.0)]
    peak_db: f64,

    /// Report experimental window texture and resampling edges without changing the verdict.
    #[arg(long)]
    diagnostics: bool,

    /// Use the legacy noise-floor detection method (with --threshold) instead of peak-relative.
    #[arg(long)]
    noise_floor: bool,

    /// Noise-floor multiplier for the legacy method (only used with --noise-floor).
    #[arg(long, default_value_t = 10.0)]
    threshold: f64,

    /// Write the text report to a new file instead of stdout
    #[arg(long)]
    report: Option<PathBuf>,

    /// Also write a JSON report to a new file
    #[arg(long)]
    json: Option<PathBuf>,

    /// Comma-separated extensions for directory scans. Codec identity comes from the audio track.
    #[arg(long, default_value = "flac,wav,m4a,aif,aiff,caf,alac")]
    ext: String,

    /// Number of parallel worker threads (default: number of CPU cores)
    #[arg(long)]
    jobs: Option<usize>,

    /// Output language for logs and reports: zh (中文, default) or en. JSON is unaffected.
    #[arg(long, value_enum, default_value = "zh")]
    lang: Lang,
}

#[derive(Parser)]
struct CheckDsdArgs {
    /// One or more .dsf/.dff files or directories (directories are scanned recursively)
    paths: Vec<PathBuf>,

    /// FFT size for the Welch power spectrum (DSD64 @65536 ≈ 43 Hz/bin)
    #[arg(long, default_value_t = 65536)]
    fft_size: usize,

    /// Noise-shaping slope fit: lower bound in Hz at DSD64 (scaled up with the DSD rate)
    #[arg(long, default_value_t = 30_000.0)]
    slope_lo: f64,

    /// Noise-shaping slope fit: upper bound in Hz at DSD64 (scaled up with the DSD rate)
    #[arg(long, default_value_t = 100_000.0)]
    slope_hi: f64,

    /// Minimum noise-shaping slope (dB/oct) below which a file is flagged
    #[arg(long, default_value_t = 6.0)]
    min_slope: f64,

    /// Ultrasonic energy is summed above this frequency (Hz) at DSD64 (scaled up with the DSD rate)
    #[arg(long, default_value_t = 50_000.0)]
    hf_threshold: f64,

    /// Minimum ultrasonic energy ratio below which a file is flagged
    #[arg(long, default_value_t = 0.05)]
    min_hf_ratio: f64,

    /// Number of parallel worker threads (default: number of CPU cores)
    #[arg(long, short = 'j')]
    jobs: Option<usize>,

    /// Output format: text (default) or json
    #[arg(long, value_enum, default_value = "text")]
    format: OutputFormat,

    /// Include per-album evidence in text or JSON output
    #[arg(long)]
    album_summary: bool,

    /// Print metrics for every file, not just the suspicious ones
    #[arg(long, short = 'v')]
    verbose: bool,

    /// Output language for logs and the text report: zh (中文, default) or en. JSON is unaffected.
    #[arg(long, value_enum, default_value = "zh")]
    lang: Lang,
}

#[derive(Parser)]
struct ExportSpectrumArgs {
    /// The .dsf/.dff file to analyze
    file: PathBuf,

    /// FFT size for the Welch power spectrum
    #[arg(long, default_value_t = 65536)]
    fft_size: usize,

    /// New CSV output path [default: <file>.spectrum.csv]
    #[arg(long, short = 'o')]
    output: Option<PathBuf>,

    /// Channel to export: `mix` (all channels averaged, default) or a 0-based index
    #[arg(long, default_value = "mix")]
    channel: String,

    /// Output language for log messages: zh (中文, default) or en
    #[arg(long, value_enum, default_value = "zh")]
    lang: Lang,
}

#[derive(Clone, Copy, ValueEnum)]
enum OutputFormat {
    Text,
    Json,
}

fn main() {
    match Cli::parse().command {
        Command::Check(args) => run_check(args),
        Command::CheckDsd(args) => run_dsd(args),
        Command::ExportSpectrum(args) => run_export(args),
    }
}

/// `check` subcommand: the PCM fake-lossless detector.
fn run_check(cli: CheckArgs) {
    if cli.mode == Mode::Fast && cli.lossprint.is_some() {
        eprintln!("{}", cli.lang.pick(
            "--lossprint 仅适用于 --mode deep 或 --mode forensic",
            "--lossprint requires --mode deep or --mode forensic",
        ));
        exit(2);
    }
    if let Some(jobs) = cli.jobs {
        // Best-effort: ignore the error if a global pool was already built.
        let _ = rayon::ThreadPoolBuilder::new()
            .num_threads(jobs)
            .build_global();
    }

    let single = cli.path.is_file();
    let (mut outcomes, traversal) = if single {
        (vec![analyze_file(&cli.path, opts(&cli))], Vec::new())
    } else if cli.path.is_dir() {
        run_batch(&cli)
    } else {
        eprintln!(
            "{}: {}",
            cli.lang.pick("路径不存在或无法访问", "path does not exist or is not accessible"),
            cli.path.display()
        );
        exit(1);
    };

    evidence::analyze(cli.mode, cli.lossprint.as_deref(), &mut outcomes);
    if let Err(e) = write_reports(&cli, &outcomes, &traversal, single) {
        eprintln!("{}: {e}", cli.lang.pick("写入报告失败，请使用不同的新文件名", "failed to write reports, use distinct new files"));
        exit(1);
    }
    if !traversal.is_empty() || (single && outcomes[0].state.error().is_some()) {
        exit(1);
    }
}

/// `check-dsd` subcommand: native DSD authenticity check.
fn run_dsd(cli: CheckDsdArgs) {
    if let Some(jobs) = cli.jobs {
        let _ = rayon::ThreadPoolBuilder::new()
            .num_threads(jobs)
            .build_global();
    }

    let thresholds = DsdThresholds {
        min_noise_shaping_slope: cli.min_slope,
        min_hf_ratio: cli.min_hf_ratio,
        slope_fit_lo_hz: cli.slope_lo,
        slope_fit_hi_hz: cli.slope_hi,
        hf_threshold_hz: cli.hf_threshold,
        ..Default::default()
    };

    let code = run_check_dsd(DsdCheckArgs {
        paths: cli.paths,
        fft_size: cli.fft_size,
        thresholds,
        as_json: matches!(cli.format, OutputFormat::Json),
        album_summary: cli.album_summary,
        verbose: cli.verbose,
        lang: cli.lang,
    });
    exit(code);
}

/// `export-spectrum` subcommand: dump a single file's power spectrum to CSV.
fn run_export(cli: ExportSpectrumArgs) {
    let channel = match cli.channel.trim().to_ascii_lowercase().as_str() {
        "mix" => ChannelSel::Mix,
        other => match other.parse::<usize>() {
            Ok(i) => ChannelSel::Index(i),
            Err(_) => {
                eprintln!(
                    "{}",
                    cli.lang.pick(
                        "--channel 只接受 `mix` 或一个 0 起始的声道序号",
                        "--channel accepts only `mix` or a 0-based channel index"
                    )
                );
                exit(2);
            }
        },
    };

    let code = run_export_spectrum(ExportArgs {
        file: cli.file,
        fft_size: cli.fft_size,
        output: cli.output,
        channel,
        lang: cli.lang,
    });
    exit(code);
}

/// Build the detection options from CLI knobs.
fn opts(cli: &CheckArgs) -> SpectrumOpts {
    SpectrumOpts {
        peak_db: if cli.noise_floor { None } else { Some(cli.peak_db) },
        threshold_mult: cli.threshold,
        diagnostics: cli.diagnostics || cli.mode == Mode::Forensic,
    }
}

/// Directory mode: report traversal errors separately from audio results.
fn run_batch(cli: &CheckArgs) -> (Vec<Outcome>, Vec<TraversalError>) {
    let exts: Vec<String> = cli
        .ext
        .split(',')
        .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|e| !e.is_empty())
        .collect();

    let lang = cli.lang;
    eprintln!(
        "{} ({}: {})",
        lang.pick("收集音频文件中…", "Collecting audio files…"),
        lang.pick("扩展名", "extensions"),
        exts.join(", ")
    );
    let (files, traversal) = collect_audio_files(&cli.path, &exts);

    if files.is_empty() && traversal.is_empty() {
        eprintln!(
            "{} {}",
            lang.pick("在以下目录未找到匹配的音频文件:", "no matching audio files found under"),
            cli.path.display()
        );
        exit(1);
    }

    let total = files.len();
    eprintln!("{}", lang.pick(&format!("找到 {total} 个文件，开始扫描…"), &format!("Found {total} files, scanning…")));

    let done = AtomicUsize::new(0);
    // Indexed parallel collection preserves sorted input order.
    let outcomes: Vec<Outcome> = files
        .par_iter()
        .map(|p| {
            let o = analyze_file(p, opts(cli));
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            if n % 25 == 0 || n == total {
                eprint!("\r{} {n}/{total}", lang.pick("扫描中…", "Scanning…"));
                let _ = io::stderr().flush();
            }
            o
        })
        .collect();
    eprintln!();
    (outcomes, traversal)
}

fn write_reports(
    cli: &CheckArgs,
    outcomes: &[Outcome],
    traversal: &[TraversalError],
    single: bool,
) -> io::Result<()> {
    let mut outputs = output::OutputSet::default();
    let text_file = cli.report.as_deref().map(|p| outputs.reserve(p)).transpose()?;
    let json_file = cli.json.as_deref().map(|p| outputs.reserve(p)).transpose()?;

    let lang = cli.lang;
    let albums = if single { Vec::new() } else { album::pcm(&cli.path, outcomes) };
    let (root, text) = if single {
        let parent = cli.path.parent().filter(|p| !p.as_os_str().is_empty());
        (parent.unwrap_or(Path::new(".")), build_single_report(&outcomes[0], lang))
    } else {
        (cli.path.as_path(), build_text_report(&cli.path, outcomes, traversal, &albums, cli.mode, lang))
    };
    let mode = cli.mode.to_possible_value().unwrap();
    let text = format!("{}: {}\n{text}", lang.pick("分析模式", "Analysis mode"), mode.get_name());
    if let Some(mut file) = text_file {
        file.write_all(text.as_bytes())?;
    }
    if let Some(file) = json_file {
        let mut writer = io::BufWriter::new(file);
        serde_json::to_writer_pretty(&mut writer, &build_json(root, outcomes, traversal, &albums, cli.mode))?;
        writer.flush()?;
    }
    outputs.commit();

    if let Some(p) = &cli.report {
        eprintln!("{}: {}", lang.pick("文本报告已写入", "Text report written to"), p.display());
    } else {
        print!("{text}");
    }
    if let Some(p) = &cli.json {
        eprintln!("{}: {}", lang.pick("JSON 报告已写入", "JSON report written to"), p.display());
    }
    Ok(())
}

fn collect_audio_files(root: &Path, exts: &[String]) -> (Vec<PathBuf>, Vec<TraversalError>) {
    let mut files = Vec::new();
    let mut traversal = Vec::new();
    collect_into(root, root, exts, &mut files, &mut traversal);
    traversal.sort_by(|a, b| a.path.cmp(&b.path));
    files.sort();
    (files, traversal)
}

/// Follow aliases of regular files, never recurse into symlinked directories.
fn collect_into(
    root: &Path,
    dir: &Path,
    exts: &[String],
    out: &mut Vec<PathBuf>,
    errors: &mut Vec<TraversalError>,
) {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            errors.push(TraversalError::new(root, dir, e));
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                errors.push(TraversalError::new(root, dir, e));
                continue;
            }
        };
        let path = entry.path();
        let kind = match entry.file_type() {
            Ok(kind) => kind,
            Err(e) => {
                errors.push(TraversalError::new(root, &path, e));
                continue;
            }
        };
        if kind.is_dir() {
            collect_into(root, &path, exts, out, errors);
            continue;
        }
        if kind.is_symlink() {
            match path.metadata() {
                Ok(m) if m.is_file() => {}
                Ok(_) => continue,
                Err(e) => {
                    errors.push(TraversalError::new(root, &path, e));
                    continue;
                }
            }
        } else if !kind.is_file() {
            continue;
        }
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            if exts.iter().any(|want| want.eq_ignore_ascii_case(ext)) {
                out.push(path);
            }
        }
    }
}
