//! Read-only album review shared by PCM and native DSD. This layer sees
//! completed outcomes only and cannot change a per-track decision.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;

use serde::Serialize;

use crate::check::{Outcome, State};
use crate::i18n::Lang;
use crate::verdict::Verdict;

// Review heuristics only. Neither is a classifier threshold.
const MIN_ELIGIBLE: usize = 3;
const MAX_SPREAD_HZ: u32 = 200;

fn disc(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ["cd", "disc", "disk"].iter().any(|prefix| {
        lower.strip_prefix(prefix).is_some_and(|suffix| {
            let n = suffix.trim_start_matches(' ');
            n.bytes().all(|b| b.is_ascii_digit()) && n.bytes().any(|b| b != b'0')
        })
    })
}

// None is a distinct, unranked bucket for loose tracks. A relative parent
// of "" after folding a disc means the scan root is the multi-disc album.
fn key<'a>(root: &Path, file: &'a Path) -> Option<&'a Path> {
    let parent = file.strip_prefix(root).unwrap_or(file).parent()?;
    if parent.as_os_str().is_empty() {
        None
    } else if parent
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(disc)
    {
        parent.parent()
    } else {
        Some(parent)
    }
}

#[derive(Serialize)]
pub(crate) struct Album {
    path: Option<String>,
    total: usize,
    #[serde(flatten)]
    evidence: Evidence,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Evidence {
    Pcm(Box<Pcm>),
    Dsd { dsd_suspicious: Count },
}

#[derive(Serialize)]
struct Pcm {
    known_lossy: usize,
    low_cutoff: Count,
    same_cutoff: Count,
    cutoff_range_hz: Option<[u32; 2]>,
    narrowed: Count,
    transcode: Count,
    upsampled: Count,
}

#[derive(Serialize)]
struct Count {
    matched: usize,
    eligible: usize,
    excluded: usize,
    ratio: Option<f64>,
    limited: bool,
}

impl Count {
    fn new(matched: usize, eligible: usize, total: usize) -> Self {
        Self {
            matched,
            eligible,
            excluded: total - eligible,
            ratio: (eligible > 0).then(|| matched as f64 / eligible as f64),
            limited: eligible < MIN_ELIGIBLE,
        }
    }

    fn priority(&self) -> (bool, f64, usize) {
        (
            self.matched > 0 && !self.limited,
            self.ratio.unwrap_or(0.0),
            self.matched,
        )
    }

    fn display(&self, lang: Lang) -> String {
        let pct = match self.ratio {
            Some(r) => format!("{:.1}%", r * 100.0),
            None => "—".into(),
        };
        let marker = if self.limited { "*" } else { "" };
        format!(
            "{}/{}{} ({pct}, {} {})",
            self.matched,
            self.eligible,
            marker,
            lang.pick("排除", "excluded"),
            self.excluded
        )
    }
}

impl Evidence {
    // Rank by the strongest comparable signal without pooling different
    // detectors. Broad low-cutoff and narrowed tiers only break ties.
    fn priority(&self) -> ((bool, f64, usize), usize, usize) {
        match self {
            Self::Pcm(p) => {
                let best = [&p.same_cutoff, &p.transcode, &p.upsampled]
                    .into_iter()
                    .map(Count::priority)
                    .max_by(|a, b| a.partial_cmp(b).unwrap())
                    .unwrap();
                (best, p.low_cutoff.matched, p.narrowed.matched)
            }
            Self::Dsd { dsd_suspicious } => (dsd_suspicious.priority(), 0, 0),
        }
    }
}

fn review<'a, T>(
    root: &Path,
    tracks: impl Iterator<Item = (&'a Path, T)>,
    summarize: impl Fn(&[T]) -> Evidence,
) -> Vec<Album> {
    let mut groups = BTreeMap::new();
    for (path, track) in tracks {
        groups
            .entry(key(root, path))
            .or_insert_with(Vec::new)
            .push(track);
    }
    let mut albums: Vec<_> = groups
        .into_iter()
        .map(|(dir, rows)| Album {
            path: dir.map(|p| {
                if p.as_os_str().is_empty() {
                    ".".to_owned()
                } else {
                    p.display().to_string()
                }
            }),
            total: rows.len(),
            evidence: summarize(&rows),
        })
        .collect();
    albums.sort_by(|a, b| {
        a.path
            .is_none()
            .cmp(&b.path.is_none())
            .then_with(|| {
                b.evidence
                    .priority()
                    .partial_cmp(&a.evidence.priority())
                    .unwrap()
            })
            .then_with(|| a.path.cmp(&b.path))
    });
    albums
}

// Densest closed interval of width MAX_SPREAD_HZ. Ties keep the lower
// interval. Use the same whole-Hz measurements published in per-file JSON.
fn cluster(cutoffs: &mut [u32]) -> (usize, Option<[u32; 2]>) {
    cutoffs.sort_unstable();
    let (mut left, mut best, mut range) = (0, 0, None);
    for (right, &hz) in cutoffs.iter().enumerate() {
        while hz - cutoffs[left] > MAX_SPREAD_HZ {
            left += 1;
        }
        let n = right - left + 1;
        if n > best {
            best = n;
            range = Some([cutoffs[left], hz]);
        }
    }
    (best, range)
}

// The independent diagnostic may abstain. Never turn a bandwidth verdict
// or an already lossy input into compression-history evidence.
fn transcode_evidence(track: &Outcome) -> Option<bool> {
    if let Some(evidence) = &track.evidence {
        // An abstention never falls back to a weaker diagnostic.
        return evidence.history.decision.signal();
    }
    let State::Ok { features, .. } = &track.state else {
        return None;
    };
    features
        .diagnostics
        .as_ref()
        .and_then(|d| d.lossy_history.combined)
}

pub(crate) fn pcm(root: &Path, outcomes: &[Outcome]) -> Vec<Album> {
    review(
        root,
        outcomes.iter().map(|o| (o.path.as_path(), o)),
        |rows| {
            let mut low = Vec::new();
            let (mut standard, mut narrow, mut high, mut up, mut known) = (0, 0, 0, 0, 0);
            let (mut history, mut hits) = (0, 0);
            for row in rows {
                match &row.state {
                    State::Ok {
                        verdict, features, ..
                    } => {
                        if let Some(hit) = transcode_evidence(row) {
                            history += 1;
                            hits += usize::from(hit);
                        }
                        if row.info.sample_rate.is_some_and(|rate| rate > 48_000) {
                            high += 1;
                            up += usize::from(*verdict == Verdict::Upsampled);
                        } else {
                            standard += 1;
                            if *verdict == Verdict::Suspect {
                                low.push(features.cutoff_hz.round() as u32);
                            }
                            narrow += usize::from(*verdict == Verdict::Narrowed);
                        }
                    }
                    State::KnownLossy => known += 1,
                    _ => {}
                }
            }
            let (matched, cutoff_range_hz) = cluster(&mut low);
            let total = rows.len();
            Evidence::Pcm(Box::new(Pcm {
                known_lossy: known,
                low_cutoff: Count::new(low.len(), standard, total),
                same_cutoff: Count::new(matched, standard, total),
                cutoff_range_hz,
                narrowed: Count::new(narrow, standard, total),
                transcode: Count::new(hits, history, total),
                upsampled: Count::new(up, high, total),
            }))
        },
    )
}

pub(crate) fn dsd<'a>(
    root: &Path,
    tracks: impl Iterator<Item = (&'a Path, Option<bool>)>,
) -> Vec<Album> {
    review(root, tracks, |rows| {
        let eligible = rows.iter().flatten().count();
        let hits = rows.iter().filter(|v| **v == Some(true)).count();
        Evidence::Dsd {
            dsd_suspicious: Count::new(hits, eligible, rows.len()),
        }
    })
}

pub(crate) fn write_text(out: &mut String, albums: &[Album], lang: Lang) {
    let _ = writeln!(out, "\n== {} ==", lang.pick("专辑复核", "Album review"));
    let _ = writeln!(
        out,
        "{} {MIN_ELIGIBLE}",
        lang.pick(
            "命中/可判定（占比，排除数）  * 可判定曲目少于",
            "Matches/eligible (share, excluded)  * Eligible tracks below"
        )
    );
    for album in albums {
        let path = album
            .path
            .as_deref()
            .unwrap_or_else(|| lang.pick("根目录散曲（不排名）", "Loose tracks (unranked)"));
        let _ = writeln!(
            out,
            "  {path}  ({} {})",
            lang.pick("总计", "total"),
            album.total
        );
        match &album.evidence {
            Evidence::Pcm(p) => {
                let range = match p.cutoff_range_hz {
                    Some([lo, hi]) if lo == hi => format!(" {lo} Hz"),
                    Some([lo, hi]) => format!(" {lo}–{hi} Hz"),
                    None => String::new(),
                };
                let _ = writeln!(
                    out,
                    "    {}{} {}  {} {}  {} {}",
                    lang.pick("相近截止", "Similar cutoffs"),
                    range,
                    p.same_cutoff.display(lang),
                    lang.pick("低截止", "Low cutoff"),
                    p.low_cutoff.display(lang),
                    lang.pick("高频收窄", "Narrowed"),
                    p.narrowed.display(lang)
                );
                let _ = writeln!(
                    out,
                    "    {} {}  {} {}  {} {}",
                    lang.pick("转码迹象", "Transcode evidence"),
                    p.transcode.display(lang),
                    lang.pick("疑似升频", "Upsampled"),
                    p.upsampled.display(lang),
                    lang.pick("已知有损编码", "Known lossy codec"),
                    p.known_lossy
                );
            }
            Evidence::Dsd { dsd_suspicious } => {
                let _ = writeln!(
                    out,
                    "    {} {}",
                    lang.pick("DSD 可疑", "Suspicious DSD"),
                    dsd_suspicious.display(lang)
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_fold_only_numbered_leaf_discs_and_keep_loose_files_distinct() {
        let id = |file| key(Path::new("lib"), Path::new(file));
        assert_eq!(id("lib/song.wav"), None);
        assert_eq!(id("lib/CD1/song.wav"), Some(Path::new("")));
        for folder in ["CD1", "cd02", "Disc 3", "DISK 004"] {
            let path = format!("lib/Artist/A/{folder}/song.wav");
            assert_eq!(
                key(Path::new("lib"), Path::new(&path)),
                Some(Path::new("Artist/A"))
            );
        }
        for folder in ["CD", "CD0", "CD1-live", "CD1/bonus", "Discography"] {
            let path = format!("lib/{folder}/song.wav");
            assert_eq!(
                key(Path::new("lib"), Path::new(&path)),
                Some(Path::new(folder))
            );
        }
    }

    #[test]
    fn cluster_limits_total_spread_and_resolves_ties_at_the_lower_cutoff() {
        assert_eq!(cluster(&mut []), (0, None));
        assert_eq!(
            cluster(&mut [16_100, 16_000, 16_201, 16_200]),
            (3, Some([16_000, 16_200]))
        );
        assert_eq!(
            cluster(&mut [12_000, 15_000, 15_010, 15_020]),
            (3, Some([15_000, 15_020]))
        );
    }
}
