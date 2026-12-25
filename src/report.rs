//! Report aggregation: human-readable text report and machine-readable JSON.

use std::fmt::Write as _;
use std::path::Path;

use serde::Serialize;

use crate::album::{self, Album};
use crate::check::{Outcome, State};
use crate::decode::TrackInfo;
use crate::evidence::{Decision, Evidence, Mode};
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
            let _ = write!(line, "  {} ({} {}): {}  {}: {}",
                lang.pick("有损历史诊断", "Lossy history diagnostic"), h.valid,
                lang.pick("个有效声道窗口", "valid channel-windows"),
                label(h.combined, h.reason), lang.pick("升频边缘", "Resampling edge"),
                label(u.candidate, u.reason));
            if o.evidence.is_some() {
                let _ = write!(line, "  {} {}  {} {}", lang.pick("截止形态", "Shape"),
                    label(h.shape, h.reason), lang.pick("稀疏特征", "Sparsity"),
                    label(h.sparsity, h.reason));
            }
        }
    }
    if let Some(e) = &o.evidence {
        append_evidence(&mut line, e, lang);
    }
    line
}

fn append_evidence(line: &mut String, e: &Evidence, lang: Lang) {
    let m = &e.model;
    let label = match e.history.decision {
        Decision::Alert => lang.pick("有转码线索", "signal"),
        Decision::NoSignal => lang.pick("未检出线索", "no signal"),
        Decision::Abstain => lang.pick("证据不足", "undecided"),
        Decision::Skipped => lang.pick("已跳过", "skipped"),
    };
    let _ = write!(line, "  {} {} [{} / {}]  {} {}",
        lang.pick("有损历史", "Lossy history"), label,
        e.history.decision.code(), e.history.reason,
        lang.pick("模型", "Model"), m.status);
    if let Some(reason) = m.reason {
        let _ = write!(line, " ({reason})");
    }
    if let (Some(score), Some(coverage)) = (m.score, m.planned_coverage) {
        let _ = write!(line, "  {} {score:.6}  {} {:.1}%",
            lang.pick("原始分数", "Raw score"), lang.pick("计划覆盖", "Planned coverage"),
            coverage * 100.0);
        let _ = write!(line, " ({} {})", m.planned_windows.len(), lang.pick("个窗口", "windows"));
        if !m.unsampled_ranges.is_empty() {
            let _ = write!(line, "  {}", lang.pick("计划未采样帧区间", "Planned frame gaps"));
            for &[start, length] in &m.unsampled_ranges {
                let _ = write!(line, " [{start},{})", start + length);
            }
        }
        if let Some(codec) = &m.estimated_encoder {
            let _ = write!(line, "  {} {codec}", lang.pick("估计编码家族", "Estimated codec"));
        }
        if let Some(kbps) = m.estimated_bitrate_kbps {
            let _ = write!(line, "  {} {kbps:.1} kbps", lang.pick("估计码率", "Estimated bitrate"));
        }
    }
    let origin = &e.sample_rate_origin;
    let _ = write!(line, "  {} {} ({})", lang.pick("采样率来源", "Sample-rate origin"),
        origin.decision, origin.basis);
    if !e.conflicts.is_empty() {
        let _ = write!(line, "  {} {}", lang.pick("证据分歧", "Disagreements"), e.conflicts.join(", "));
    }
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
    let label = if o.evidence.is_some() { lang.pick("DSP 频带判定", "DSP bandwidth") }
        else { lang.pick("判断", "Verdict") };
    let _ = writeln!(s, "\n{label}: {}\n", verdict.sentence(lang));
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
    albums: &[Album],
    mode: Mode,
    lang: Lang,
) -> String {
    let Summary { clean, narrowed, suspect, upsampled, known_lossy, inconclusive, partial, error } = summarize(outcomes);
    let mut flagged = Vec::new();
    for o in outcomes {
        if let State::Ok { verdict, features, .. } = &o.state {
            if *verdict != Verdict::Clean {
                flagged.push((features.cutoff_hz, *verdict, o));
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

    let mut s = String::new();
    let _ = writeln!(s, "{}", lang.pick("假无损批量扫描报告", "Fake-lossless batch scan report"));
    let _ = writeln!(s, "{}: {}", lang.pick("生成时间", "Generated"), now_string());
    let _ = writeln!(s, "{}: {}", lang.pick("扫描根目录", "Scan root"), root.display());
    let _ = writeln!(s, "{}: {}", lang.pick("文件总数", "Total files"), outcomes.len());
    let _ = writeln!(s);
    if let Some(h) = history_summary(mode, outcomes) {
        let _ = writeln!(s, "== {} ==", lang.pick("有损历史汇总", "Compression history"));
        let _ = writeln!(s, "  alert {}  no_signal {}  abstain {}  skipped {}",
            h.alert, h.no_signal, h.abstain, h.skipped);
    }
    let _ = writeln!(s, "== {} ==", lang.pick("DSP 与处理状态汇总", "DSP and processing summary"));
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
    let _ = writeln!(s, "{}", lang.pick(
        "古典、人声和老录音的高频可能偏弱。相近截止仅用于安排复核，不改变单曲结论。",
        "Classical, vocal and old recordings can have weak highs. Similar cutoffs guide review without changing track verdicts."
    ));
    album::write_text(&mut s, albums, lang);

    let _ = writeln!(s);
    let _ = writeln!(s, "== {} ==", lang.pick("DSP 可疑文件清单（🚩/🔼 在前，各按截止频率升序）", "DSP flagged files (🚩/🔼 first, each by cutoff ascending)"));
    if flagged.is_empty() {
        let _ = writeln!(s, "  {}", lang.pick("（无）", "(none)"));
    }
    for (cutoff, verdict, o) in flagged {
        let _ = writeln!(s, "  {cutoff:>6.0} Hz  {}  {}  {}",
            verdict.icon(), rel_display(root, &o.path), status_line(o, lang));
    }
    if clean > 0 {
        let _ = writeln!(s, "\n== {} ==", lang.pick("未触发 DSP 截止告警", "No DSP cutoff alert"));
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
    evidence: Option<&'a Evidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a str>,
}

#[derive(Default, Serialize)]
struct HistorySummary {
    alert: usize,
    no_signal: usize,
    abstain: usize,
    skipped: usize,
}

fn history_summary(mode: Mode, outcomes: &[Outcome]) -> Option<HistorySummary> {
    if mode == Mode::Fast {
        return None;
    }
    let mut counts = HistorySummary::default();
    for e in outcomes.iter().filter_map(|o| o.evidence.as_deref()) {
        match e.history.decision {
            Decision::Alert => counts.alert += 1,
            Decision::NoSignal => counts.no_signal += 1,
            Decision::Abstain => counts.abstain += 1,
            Decision::Skipped => counts.skipped += 1,
        }
    }
    Some(counts)
}

#[derive(Serialize)]
pub struct ReportJson<'a> {
    schema_version: u32,
    mode: Mode,
    #[serde(skip_serializing_if = "Option::is_none")]
    history_summary: Option<HistorySummary>,
    root: String,
    scanned: usize,
    summary: Summary,
    albums: &'a [Album],
    results: Vec<ResultJson<'a>>,
    traversal_errors: &'a [TraversalError],
}

pub fn build_json<'a>(
    root: &Path,
    outcomes: &'a [Outcome],
    traversal: &'a [TraversalError],
    albums: &'a [Album],
    mode: Mode,
) -> ReportJson<'a> {
    let results = outcomes.iter().map(|o| {
        let analysis = match &o.state {
            State::Ok { verdict, features, nyquist } => Some(AnalysisJson {
                cutoff_hz: features.cutoff_hz.round(),
                ratio: (features.cutoff_hz / nyquist * 10000.0).round() / 10000.0,
                hires_ext_db: features.hires_ext_db.map(|db| (db * 10.0).round() / 10.0),
                holes: features.holes.len(),
                stereo: features.stereo.as_ref(),
                diagnostics: features.diagnostics.as_deref(),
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
            evidence: o.evidence.as_deref(),
            error: o.state.error(),
        }
    }).collect();
    ReportJson {
        schema_version: if mode == Mode::Fast { 2 } else { 3 },
        mode,
        history_summary: history_summary(mode, outcomes),
        root: root.to_string_lossy().into_owned(),
        scanned: outcomes.len(),
        summary: summarize(outcomes),
        albums,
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
