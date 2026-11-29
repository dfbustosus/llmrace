//! Persistent run history and trend analysis.
//!
//! `--record` appends one JSON line per lane to `history.jsonl` under the
//! XDG data directory; `--trend` replays that history into per-provider
//! degradation views, including model-swap annotations.

use crate::stats::Sample;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// One persisted lane summary.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HistoryRecord {
    /// Unix timestamp (seconds) of the race.
    pub timestamp_unix: u64,
    /// Provider id.
    pub provider: String,
    /// Model benchmarked.
    pub model: String,
    /// Prompt variant label, when a sweep was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    /// Concurrency level of the rounds.
    pub concurrency: usize,
    /// Mean total latency in milliseconds.
    pub mean_total_ms: f64,
    /// p95 total latency in milliseconds.
    pub p95_total_ms: f64,
    /// Mean time-to-first-byte in milliseconds.
    pub mean_ttfb_ms: f64,
    /// Aggregate throughput in tokens per second.
    pub mean_tokens_per_sec: f64,
    /// p95 inter-token gap in milliseconds, when the run measured one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub itl_p95_ms: Option<f64>,
    /// Hidden reasoning tokens (usage minus visible), when usage was reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
    /// Estimated server-side thinking time in ms, when measurable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_ms_estimate: Option<f64>,
    /// Fraction of measured rounds that failed. Absent on records written
    /// before failed rounds were kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_rate: Option<f64>,
    /// Tokens/s times the success rate. Absent on older records; callers
    /// fall back to [`Self::mean_tokens_per_sec`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goodput_tokens_per_sec: Option<f64>,
    /// Extra attempts spent retrying measured rounds.
    #[serde(default)]
    pub retry_attempts: u64,
    /// Cost of one successful round, when the model had a price.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_per_run_usd: Option<f64>,
    /// Fraction of measured rounds that passed the task. Absent when the
    /// race had no task, and on records written before task success was gated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_pass_rate: Option<f64>,
    /// Hash of the request this lane ran. Absent on records written before
    /// the request id was stored. Trends compare only rows that share it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_sha256: Option<String>,
}

/// Default history file location: `$XDG_DATA_HOME/llmrace/history.jsonl`,
/// falling back to `~/.local/share/llmrace/history.jsonl` (and on Windows
/// `%LOCALAPPDATA%`, `%APPDATA%`, or `%USERPROFILE%\.local\share`).
pub fn history_path() -> PathBuf {
    #[cfg(windows)]
    let (localappdata, appdata, userprofile) = (
        std::env::var_os("LOCALAPPDATA"),
        std::env::var_os("APPDATA"),
        std::env::var_os("USERPROFILE"),
    );
    #[cfg(not(windows))]
    let (localappdata, appdata, userprofile) = (None, None, None);

    history_path_from(
        std::env::var_os("XDG_DATA_HOME"),
        std::env::var_os("HOME"),
        localappdata,
        appdata,
        userprofile,
    )
}

fn history_path_from(
    xdg_data_home: Option<std::ffi::OsString>,
    home: Option<std::ffi::OsString>,
    localappdata: Option<std::ffi::OsString>,
    appdata: Option<std::ffi::OsString>,
    userprofile: Option<std::ffi::OsString>,
) -> PathBuf {
    let non_empty = |v: Option<std::ffi::OsString>| v.filter(|s| !s.is_empty());
    let base = non_empty(xdg_data_home)
        .map(PathBuf::from)
        .or_else(|| non_empty(home).map(|h| PathBuf::from(h).join(".local").join("share")))
        .or_else(|| non_empty(localappdata).map(PathBuf::from))
        .or_else(|| non_empty(appdata).map(PathBuf::from))
        .or_else(|| non_empty(userprofile).map(|u| PathBuf::from(u).join(".local").join("share")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("llmrace").join("history.jsonl")
}

/// Default SQLite history database location: sibling of [`history_path`]
/// with the `.sqlite3` extension.
#[must_use]
pub fn sqlite_history_path() -> PathBuf {
    history_path().with_extension("sqlite3")
}

/// Appends records to `path` as JSON lines, creating parent directories.
///
/// ```
/// use llmrace::history::{append, load, HistoryRecord};
///
/// let dir = std::env::temp_dir().join("llmrace-doctest");
/// let path = dir.join("history.jsonl");
/// let record = HistoryRecord {
///     timestamp_unix: 1_700_000_000,
///     provider: "mock".into(),
///     model: "mock-1".into(),
///     variant: None,
///     concurrency: 1,
///     mean_total_ms: 290.0,
///     p95_total_ms: 295.0,
///     mean_ttfb_ms: 14.0,
///     mean_tokens_per_sec: 87.0,
///     itl_p95_ms: None,
///     reasoning_tokens: None,
///     thinking_ms_estimate: None,
///     failure_rate: None,
///     goodput_tokens_per_sec: None,
///     retry_attempts: 0,
///     cost_per_run_usd: None,
///     task_pass_rate: None,
///     request_sha256: None,
/// };
/// append(&path, &[record.clone()]).unwrap();
/// assert_eq!(load(&path), vec![record]);
/// # let _ = std::fs::remove_file(&path);
/// ```
pub fn append(path: &std::path::Path, records: &[HistoryRecord]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let mut batch = String::new();
    for r in records {
        let line = serde_json::to_string(r).map_err(io_other)?;
        batch.push_str(&line);
        batch.push('\n');
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    file.write_all(batch.as_bytes())
}

/// Loads records from `path`, skipping blank or corrupt lines.
pub fn load(path: &std::path::Path) -> Vec<HistoryRecord> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    raw.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn io_other(e: serde_json::Error) -> std::io::Error {
    std::io::Error::other(e.to_string())
}

/// Trend statistics for one provider over a time window.
#[derive(Debug, Clone, Default)]
pub struct ProviderTrend {
    /// Provider id.
    pub name: String,
    /// Most recent model used.
    pub current_model: String,
    /// All distinct models seen in the window, oldest first.
    pub models_seen: Vec<String>,
    /// Records in the window (chronological).
    pub records: Vec<HistoryRecord>,
    /// Median TTFB in the window, ms.
    pub ttfb_median: f64,
    /// Latest TTFB, ms.
    pub ttfb_latest: f64,
    /// Median tokens/s in the window.
    pub tps_median: f64,
    /// Latest tokens/s.
    pub tps_latest: f64,
    /// Median p95 latency in the window, ms.
    pub p95_median: f64,
    /// Median p95 inter-token gap in the window, ms; `None` when no
    /// recorded run measured ITL.
    pub itl_p95_median: Option<f64>,
    /// `true` when the window also held a row for a different request.
    /// The medians use only the request of the latest row.
    pub request_changed: bool,
}

impl ProviderTrend {
    /// TTFB change of the latest run versus the window median, in percent.
    pub fn ttfb_delta_pct(&self) -> f64 {
        pct_delta(self.ttfb_median, self.ttfb_latest)
    }

    /// Throughput change of the latest run versus the window median, in percent.
    pub fn tps_delta_pct(&self) -> f64 {
        pct_delta(self.tps_median, self.tps_latest)
    }

    /// `true` when the provider switched models within the window.
    pub fn model_swapped(&self) -> bool {
        self.models_seen.len() > 1
    }
}

fn pct_delta(base: f64, current: f64) -> f64 {
    if base.abs() < f64::EPSILON {
        return 0.0;
    }
    let pct = (current - base) / base * 100.0;
    pct.clamp(-9999.0, 9999.0)
}

/// Builds per-provider trends from history within the last `days` days.
///
/// `now_unix` is the reference "now" (seconds); providers listed in `filter`
/// are kept, an empty filter keeps everything. The final record per provider
/// defines "latest"; a provider must have at least two records in the window
/// to be included.
pub fn build_trends(
    records: &[HistoryRecord],
    days: u64,
    now_unix: u64,
    filter: &[String],
) -> Vec<ProviderTrend> {
    let cutoff = now_unix.saturating_sub(days.saturating_mul(86_400));
    let mut names: Vec<String> = Vec::new();
    for r in records.iter().filter(|r| r.timestamp_unix >= cutoff) {
        if !names.contains(&r.provider) {
            names.push(r.provider.clone());
        }
    }
    names.retain(|n| filter.is_empty() || filter.contains(n));

    let mut trends = Vec::new();
    for name in names {
        let window: Vec<HistoryRecord> = records
            .iter()
            .filter(|r| {
                r.provider == name
                    && r.timestamp_unix >= cutoff
                    && r.mean_tokens_per_sec > 0.0
                    && r.mean_ttfb_ms > 0.0
            })
            .cloned()
            .collect();
        let last_request = window.last().and_then(|r| r.request_sha256.clone());
        let request_changed = window.iter().any(|r| r.request_sha256 != last_request);
        let window: Vec<HistoryRecord> = window
            .into_iter()
            .filter(|r| r.request_sha256 == last_request)
            .collect();
        if window.len() < 2 {
            continue;
        }
        let mut models_seen: Vec<String> = Vec::new();
        for r in &window {
            if !models_seen.contains(&r.model) {
                models_seen.push(r.model.clone());
            }
        }
        let ttfb_median =
            Sample::from_values(window.iter().map(|r| r.mean_ttfb_ms).collect()).median();
        let tps_median =
            Sample::from_values(window.iter().map(|r| r.mean_tokens_per_sec).collect()).median();
        let p95_median =
            Sample::from_values(window.iter().map(|r| r.p95_total_ms).collect()).median();
        let itl_values: Vec<f64> = window.iter().filter_map(|r| r.itl_p95_ms).collect();
        let itl_p95_median =
            (!itl_values.is_empty()).then(|| Sample::from_values(itl_values).median());
        let last = window.last().cloned().unwrap_or_else(|| window[0].clone());
        trends.push(ProviderTrend {
            name,
            current_model: last.model,
            models_seen,
            records: window,
            ttfb_median,
            ttfb_latest: last.mean_ttfb_ms,
            tps_median,
            tps_latest: last.mean_tokens_per_sec,
            p95_median,
            itl_p95_median,
            request_changed,
        });
    }
    trends
}

/// Renders trends as a terminal table.
pub fn render_trend_table(trends: &[ProviderTrend], days: u64) -> String {
    let mut out = format!(
        "📈 llmrace trend — last {days} days\n{:<14} {:<24} {:>12} {:>10} {:>10} {:>10} {:>9} {}\n",
        "Provider", "Model", "TTFB med→now", "Δ%", "Tok/s", "Δp95%", "ITLp95", "Notes"
    );
    out.push_str(&"-".repeat(out.len()));
    out.push('\n');
    if trends.is_empty() {
        out.push_str("no history yet — run `llmrace ... --record` to start recording\n");
        return out;
    }
    for t in trends {
        let mut notes = Vec::new();
        if t.model_swapped() {
            notes.push(format!("model swap: {}", t.models_seen.join(" → ")));
        }
        if t.request_changed {
            notes.push("request changed".to_string());
        }
        let notes = notes.join("; ");
        let ttfb = format!(
            "{}→{}",
            crate::stats::fmt_ms(t.ttfb_median),
            crate::stats::fmt_ms(t.ttfb_latest)
        );
        let itl = t
            .itl_p95_median
            .map(|v| format!("{v:.0}ms"))
            .unwrap_or_else(|| "—".into());
        out.push_str(&format!(
            "{:<14} {:<24} {:>9} {:>+9.1} {:>10.1} {:>+9.1} {:>9} {}\n",
            t.name,
            crate::util::truncate(&t.current_model, 24),
            ttfb,
            t.ttfb_delta_pct(),
            t.tps_latest,
            pct_delta(
                t.p95_median,
                t.records.last().map(|r| r.p95_total_ms).unwrap_or(0.0)
            ),
            itl,
            notes
        ));
    }
    out
}

/// Converts a lane summary into a history record.
pub fn record_from_summary(s: &crate::bench::LaneSummary, timestamp_unix: u64) -> HistoryRecord {
    HistoryRecord {
        timestamp_unix,
        provider: s.name.clone(),
        model: s.model.clone(),
        variant: s.variant.clone(),
        concurrency: s.concurrency,
        mean_total_ms: s.mean_total_ms(),
        p95_total_ms: s.p95_total_ms(),
        mean_ttfb_ms: s.mean_ttfb_ms(),
        mean_tokens_per_sec: s.mean_tokens_per_sec(),
        itl_p95_ms: s.itl_p95_ms(),
        reasoning_tokens: (s.reasoning_tokens() > 0).then_some(s.reasoning_tokens()),
        thinking_ms_estimate: s.thinking_ms_estimate(),
        failure_rate: s.failure_rate(),
        goodput_tokens_per_sec: Some(s.goodput_tokens_per_sec()),
        retry_attempts: s.retry_attempts,
        cost_per_run_usd: s.cost_per_run_usd(),
        task_pass_rate: s.task_rate(),
        request_sha256: None,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn sample(ts: u64) -> HistoryRecord {
        HistoryRecord {
            timestamp_unix: ts,
            provider: "mock".into(),
            model: "m1".into(),
            variant: None,
            concurrency: 1,
            mean_total_ms: 100.0,
            p95_total_ms: 110.0,
            mean_ttfb_ms: 10.0,
            mean_tokens_per_sec: 50.0,
            itl_p95_ms: None,
            reasoning_tokens: None,
            thinking_ms_estimate: None,
            failure_rate: None,
            goodput_tokens_per_sec: None,
            retry_attempts: 0,
            cost_per_run_usd: None,
            task_pass_rate: None,
            request_sha256: None,
        }
    }

    #[test]
    fn build_trends_handles_large_days_without_overflow() {
        let records = vec![sample(10), sample(20)];
        let trends = build_trends(&records, u64::MAX, 100, &[]);
        assert_eq!(trends.len(), 1);
    }

    #[test]
    fn append_writes_batch_and_roundtrips() {
        let dir = std::env::temp_dir().join(format!("llmrace-history-test-{}", std::process::id()));
        let path = dir.join("batch.jsonl");
        let _ = std::fs::remove_file(&path);
        let records = vec![sample(1), sample(2)];
        append(&path, &records).unwrap();
        assert_eq!(load(&path), records);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sqlite_history_path_is_sibling_sqlite3_file() {
        let jsonl = history_path();
        let sqlite = sqlite_history_path();
        assert_eq!(sqlite.parent(), jsonl.parent());
        assert_eq!(
            sqlite.file_name().and_then(|n| n.to_str()),
            Some("history.sqlite3")
        );
    }

    #[test]
    fn history_path_from_honors_precedence_empty_vars_and_windows_fallbacks() {
        use std::ffi::OsString;
        let os = |s: &str| Some(OsString::from(s));

        assert_eq!(
            history_path_from(
                os("/xdg"),
                os("/home"),
                os("C:/Local"),
                os("C:/App"),
                os("C:/User")
            ),
            PathBuf::from("/xdg").join("llmrace").join("history.jsonl")
        );
        // Empty XDG_DATA_HOME falls through to HOME.
        assert_eq!(
            history_path_from(os(""), os("/home"), os("C:/Local"), None, None),
            PathBuf::from("/home")
                .join(".local")
                .join("share")
                .join("llmrace")
                .join("history.jsonl")
        );
        // Empty XDG and HOME fall through to LOCALAPPDATA.
        assert_eq!(
            history_path_from(os(""), os(""), os("C:/Local"), os("C:/App"), os("C:/User")),
            PathBuf::from("C:/Local")
                .join("llmrace")
                .join("history.jsonl")
        );
        // Empty LOCALAPPDATA falls through to APPDATA.
        assert_eq!(
            history_path_from(None, None, os(""), os("C:/App"), os("C:/User")),
            PathBuf::from("C:/App")
                .join("llmrace")
                .join("history.jsonl")
        );
        // Empty APPDATA falls through to USERPROFILE/.local/share.
        assert_eq!(
            history_path_from(None, None, None, os(""), os("C:/User")),
            PathBuf::from("C:/User")
                .join(".local")
                .join("share")
                .join("llmrace")
                .join("history.jsonl")
        );
        // All unset/empty falls back to current directory.
        assert_eq!(
            history_path_from(None, os(""), None, None, os("")),
            PathBuf::from(".").join("llmrace").join("history.jsonl")
        );
    }
}
