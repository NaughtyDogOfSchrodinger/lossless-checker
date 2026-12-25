//! Report aggregation: human-readable text report and machine-readable JSON.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;

use serde::Serialize;

use crate::check::{Outcome, State};
use crate::decode::TrackInfo;
use crate::i18n::Lang;
use crate::verdict::Verdict;

#[derive(Serialize)]
pub struct TraversalError {
    pub path: String,
    pub error: String,
}

impl TraversalError {
    pub fn new(root: &Path, path: &Path, error: std::io::Error) -> Self {
        let path = if root == path { ".".into() } else { rel_display(root, path) };
        Self { path, error: error.to_string() }
    }
}

/// First path component below `root` — the "album" bucket for aggregation. Files directly
/// under root are grouped under a placeholder. Shared with the DSD checker's per-album
/// aggregation (`crate::dsd`).
pub(crate) fn album_of(root: &Path, path: &Path, lang: Lang) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    let comps: Vec<_> = rel.components().collect();
    if comps.len() > 1 {
        comps[0].as_os_str().to_string_lossy().into_owned()
    } else {
        lang.pick("(根目录直属文件)", "(files directly under root)")
            .to_string()
    }
}

/// Path shown in the report, relative to the scan root when possible.
fn rel_display(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

/// The same machine codes and frame counts are visible in both text modes.
fn status_line(o: &Outcome, lang: Lang) -> String {
    let mut line = format!(
        "{}: {}  {}: {}  {}: {}",
        lang.pick("状态", "Status"), o.state.status(),
        lang.pick("原因", "Reason"), o.state.reason().unwrap_or("-"),
        lang.pick("有效帧数", "Valid frames"), o.info.valid_frames,
    );
    if let Some(detail) = o.state.error() {
        let _ = write!(line, "  {detail}");
    }
    if let State::Ok { features, .. } = &o.state {
        if let Some(d) = &features.diagnostics {
            let label = |value: Option<bool>, reason: Option<&'static str>| match value {
                Some(true) => lang.pick("有线索", "signal"),
                Some(false) => lang.pick("未发现", "no signal"),
                None => reason.unwrap_or("unavailable"),
            };
            let h = &d.lossy_history;
            let u = &d.upsampling;
            let _ = write!(line, "  {} ({}): {}  {}: {}",
                lang.pick("有损历史诊断", "Lossy history diagnostic"), h.valid,
                label(h.combined, h.reason), lang.pick("升频边缘", "Resampling edge"),
                label(u.candidate, u.reason));
        }
    }
    line
}

pub fn build_single_report(o: &Outcome, lang: Lang) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "{}: {}", lang.pick("文件", "File"), o.path.display());
    if let Some(label) = &o.info.format_label {
        let _ = writeln!(s, "{}: {label}", lang.pick("格式", "Format"));
    }
    if let Some(rate) = o.info.sample_rate {
        let _ = writeln!(s, "{}: {rate} Hz", lang.pick("采样率", "Sample rate"));
    }
    let _ = writeln!(s, "{}", status_line(o, lang));
    let State::Ok { verdict, features, nyquist } = &o.state else {
        if o.path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            e.eq_ignore_ascii_case("dsf") || e.eq_ignore_ascii_case("dff")
        }) {
            let _ = writeln!(s, "{}", lang.pick("DSD 文件请用 check-dsd 分析。", "Use check-dsd for DSD files."));
        }
        return s;
    };
    let _ = writeln!(s, "{}: {nyquist:.0} Hz", lang.pick("奈奎斯特频率", "Nyquist frequency"));
    let _ = writeln!(
        s, "{}: {:.0} Hz ({:.1}% of Nyquist)",
        lang.pick("估计高频截止", "Estimated HF cutoff"),
        features.cutoff_hz,
        features.cutoff_hz / nyquist * 100.0
    );
    if let Some(db) = features.hires_ext_db {
        let _ = writeln!(
            s, "{}: {db:.1} dB ({})",
            lang.pick("高频延伸(>26kHz)", "HF extension (>26kHz)"),
            lang.pick("相对频谱峰值，越低代表高频越空", "relative to spectral peak, lower = emptier highs")
        );
    }
    if let Some(stereo) = &features.stereo {
        let _ = writeln!(s, "{}", lang.pick(
            "分频带声道相关性与中侧能量占比（仅供参考）",
            "Stereo correlation and Mid/Side energy shares (informational)"
        ));
        for band in &stereo.bands {
            let _ = write!(s, "  {}–{} Hz  ", band.low_hz, band.high_hz);
            match (band.correlation, band.mid_share, band.side_share) {
                (Some(r), Some(mid), Some(side)) => {
                    let _ = writeln!(s, "r={r:.3}  M/S={:.1}%/{:.1}%", mid * 100.0, side * 100.0);
                }
                _ => {
                    let _ = writeln!(s, "{} ({})", lang.pick("跳过", "Skipped"), band.reason.unwrap_or("-"));
                }
            }
        }
    }
    if features.holes.is_empty() {
        let _ = writeln!(s, "{}", lang.pick("频谱空洞: 无明显空洞", "Spectral holes: none significant"));
    } else {
        let _ = writeln!(
            s, "{}: {} {}",
            lang.pick("频谱空洞", "Spectral holes"),
            features.holes.len(),
            lang.pick("处（仅供参考，不影响判定）", "(informational only, does not affect the verdict)")
        );
        for h in &features.holes {
            let _ = writeln!(s, "  - {:.0}-{:.0} Hz ({} {:.0} dB)",
                h.low_hz, h.high_hz, lang.pick("深约", "depth ~"), h.depth_db);
        }
    }
    let _ = writeln!(s, "\n{}: {}\n", lang.pick("判断", "Verdict"), verdict.sentence(lang));
    let _ = writeln!(s, "{}", lang.pick(
        "古典乐、人声、老录音本身高频能量就少，可能误报。建议用 Spek 复核可疑文件。",
        "Classical, vocal and old recordings may have little HF energy. Verify suspects with Spek."
    ));
    s
}

/// Build the human-readable text report.
pub fn build_text_report(
    root: &Path,
    outcomes: &[Outcome],
    traversal: &[TraversalError],
    lang: Lang,
) -> String {
    let Summary { clean, narrowed, suspect, upsampled, known_lossy, inconclusive, partial, error } = summarize(outcomes);
    let mut flagged = Vec::new();
    // album -> [bad_count (suspect + upsampled), narrowed_count]
    let mut albums: HashMap<String, [usize; 2]> = HashMap::new();

    for o in outcomes {
        if let State::Ok { verdict, features, .. } = &o.state {
            if *verdict != Verdict::Clean {
                flagged.push((features.cutoff_hz, *verdict, o));
                let slot = albums.entry(album_of(root, &o.path, lang)).or_default();
                match verdict {
                    Verdict::Narrowed => slot[1] += 1,
                    _ => slot[0] += 1,
                }
            }
        }
    }

    // Worst first (suspect/upsampled rank above narrowed); within a tier by cutoff ascending.
    flagged.sort_by(|a, b| {
        let rank = |v: Verdict| if matches!(v, Verdict::Narrowed) { 1 } else { 0 };
        rank(a.1)
            .cmp(&rank(b.1))
            .then(a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
    });

    let mut album_rank: Vec<(&String, &[usize; 2])> = albums.iter().collect();
    album_rank.sort_by(|a, b| b.1[0].cmp(&a.1[0]).then(b.1[1].cmp(&a.1[1])).then(a.0.cmp(b.0)));

    let mut s = String::new();
    let _ = writeln!(s, "{}", lang.pick("假无损批量扫描报告", "Fake-lossless batch scan report"));
    let _ = writeln!(s, "{}: {}", lang.pick("生成时间", "Generated"), now_string());
    let _ = writeln!(s, "{}: {}", lang.pick("扫描根目录", "Scan root"), root.display());
    let _ = writeln!(s, "{}: {}", lang.pick("文件总数", "Total files"), outcomes.len());
    let _ = writeln!(s);
    let _ = writeln!(s, "== {} ==", lang.pick("汇总", "Summary"));
    for (verdict, count) in [
        (Verdict::Clean, clean),
        (Verdict::Narrowed, narrowed),
        (Verdict::Suspect, suspect),
        (Verdict::Upsampled, upsampled),
    ] {
        let label = verdict.summary_label(lang);
        // CJK characters occupy two columns. The warning icon includes a variation selector.
        let width = if lang == Lang::Zh { 24 } else { 31 } + usize::from(verdict == Verdict::Narrowed);
        let _ = writeln!(s, "  {label:<width$}  {count}");
    }
    let _ = writeln!(s, "  {}  {known_lossy}", lang.pick("已知有损编码", "Known lossy codec"));
    let _ = writeln!(s, "  {}  {inconclusive}", lang.pick("证据不足", "Inconclusive"));
    let _ = writeln!(s, "  {}  {partial}", lang.pick("解码不完整", "Partial decode"));
    let _ = writeln!(s, "  {}  {error}", lang.pick("解码失败", "Decode failed"));
    let _ = writeln!(s);
    let _ = writeln!(
        s,
        "{}",
        lang.pick(
            "启发式判断：古典/人声/老录音/间奏(interlude)/skit 本身高频就少，可能误报；",
            "Heuristic: classical/vocal/old recordings/interludes/skits naturally have little HF and may false-positive;"
        )
    );
    let _ = writeln!(
        s,
        "{}",
        lang.pick(
            "整张专辑同档位低截止＝来源八成有损，这是最强信号。可疑文件请用 Spek 复核。",
            "a whole album sharing the same low cutoff is the strongest signal of a lossy source. Verify suspects with Spek."
        )
    );

    let _ = writeln!(s);
    let _ = writeln!(s, "== {} ==", lang.pick("按专辑排行（🚩/🔼 数量降序）", "Albums ranked (by 🚩/🔼 count, descending)"));
    if album_rank.iter().all(|(_, c)| c[0] == 0) {
        let _ = writeln!(s, "  {}", lang.pick("（无 🚩/🔼 文件）", "(no 🚩/🔼 files)"));
    }
    for (name, c) in album_rank.iter().filter(|(_, c)| c[0] > 0) {
        let _ = writeln!(s, "  🚩/🔼{:>3}  ⚠️{:>3}  {}", c[0], c[1], name);
    }

    let _ = writeln!(s);
    let _ = writeln!(s, "== {} ==", lang.pick("可疑文件清单（🚩/🔼 在前，各按截止频率升序）", "Flagged files (🚩/🔼 first, each by cutoff ascending)"));
    if flagged.is_empty() {
        let _ = writeln!(s, "  {}", lang.pick("（无）", "(none)"));
    }
    for (cutoff, verdict, o) in flagged {
        let _ = writeln!(s, "  {cutoff:>6.0} Hz  {}  {}  {}",
            verdict.icon(), rel_display(root, &o.path), status_line(o, lang));
    }
    if clean > 0 {
        let _ = writeln!(s, "\n== {} ==", lang.pick("未发现异常", "No anomalies detected"));
        for o in outcomes {
            if let State::Ok { verdict: Verdict::Clean, features, .. } = &o.state {
                let _ = writeln!(s, "  {:>6.0} Hz  ✅  {}  {}",
                    features.cutoff_hz, rel_display(root, &o.path), status_line(o, lang));
            }
        }
    }
    if known_lossy + inconclusive + partial + error > 0 {
        let _ = writeln!(s, "\n== {} ==", lang.pick("未参与来源判定", "Excluded from source analysis"));
        for o in outcomes {
            if !matches!(o.state, State::Ok { .. }) {
                let _ = writeln!(s, "  {}  {}  {}", rel_display(root, &o.path),
                    o.info.format_label.as_deref().unwrap_or("-"), status_line(o, lang));
            }
        }
    }
    if !traversal.is_empty() {
        let _ = writeln!(s, "\n== {} ==", lang.pick("遍历失败", "Traversal errors"));
        for e in traversal {
            let _ = writeln!(s, "  {}  {}", e.path, e.error);
        }
    }
    s
}

#[derive(Serialize, Default)]
struct Summary {
    clean: usize,
    narrowed: usize,
    suspect: usize,
    upsampled: usize,
    known_lossy: usize,
    inconclusive: usize,
    partial: usize,
    error: usize,
}

fn summarize(outcomes: &[Outcome]) -> Summary {
    let mut counts = Summary::default();
    for o in outcomes {
        match o.state {
            State::Ok { verdict, .. } => match verdict {
                Verdict::Clean => counts.clean += 1,
                Verdict::Narrowed => counts.narrowed += 1,
                Verdict::Suspect => counts.suspect += 1,
                Verdict::Upsampled => counts.upsampled += 1,
            },
            State::KnownLossy => counts.known_lossy += 1,
            State::Inconclusive(_) => counts.inconclusive += 1,
            State::Partial(_) => counts.partial += 1,
            State::Error(_) => counts.error += 1,
        }
    }
    counts
}

#[derive(Serialize)]
struct AnalysisJson<'a> {
    cutoff_hz: f32,
    ratio: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    hires_ext_db: Option<f32>,
    holes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    stereo: Option<&'a crate::spectrum::StereoFeatures>,
    #[serde(skip_serializing_if = "Option::is_none")]
    diagnostics: Option<&'a crate::diagnostics::DiagnosticReport>,
    verdict: Verdict,
}

#[derive(Serialize)]
struct ResultJson<'a> {
    path: String,
    status: &'static str,
    reason: Option<&'static str>,
    #[serde(flatten)]
    info: &'a TrackInfo,
    #[serde(flatten)]
    analysis: Option<AnalysisJson<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a str>,
}

#[derive(Serialize)]
pub struct ReportJson<'a> {
    schema_version: u32,
    root: String,
    scanned: usize,
    summary: Summary,
    results: Vec<ResultJson<'a>>,
    traversal_errors: &'a [TraversalError],
}

pub fn build_json<'a>(
    root: &Path,
    outcomes: &'a [Outcome],
    traversal: &'a [TraversalError],
) -> ReportJson<'a> {
    let results = outcomes.iter().map(|o| {
        let analysis = match &o.state {
            State::Ok { verdict, features, nyquist } => Some(AnalysisJson {
                cutoff_hz: features.cutoff_hz.round(),
                ratio: (features.cutoff_hz / nyquist * 10000.0).round() / 10000.0,
                hires_ext_db: features.hires_ext_db.map(|db| (db * 10.0).round() / 10.0),
                holes: features.holes.len(),
                stereo: features.stereo.as_ref(),
                diagnostics: features.diagnostics.as_ref(),
                verdict: *verdict,
            }),
            _ => None,
        };
        ResultJson {
            path: rel_display(root, &o.path),
            status: o.state.status(),
            reason: o.state.reason(),
            info: &o.info,
            analysis,
            error: o.state.error(),
        }
    }).collect();
    ReportJson {
        schema_version: 2,
        root: root.to_string_lossy().into_owned(),
        scanned: outcomes.len(),
        summary: summarize(outcomes),
        results,
        traversal_errors: traversal,
    }
}

/// Local timestamp via the `date` command; empty string if it isn't available.
pub(crate) fn now_string() -> String {
    std::process::Command::new("date")
        .arg("+%Y-%m-%d %H:%M:%S")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}
