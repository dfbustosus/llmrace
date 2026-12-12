//! Monthly production cost & migration ROI projections (`--monthly-requests`).
//!
//! Pure domain calculations shared by terminal output, Markdown reports,
//! sticky GitHub PR comments, HTML reports, and shareable SVG race cards.

use super::lane_label;
use crate::bench::LaneSummary;

/// Maximum supported monthly request volume (1 trillion req/mo) to prevent
/// floating-point overflow when multiplying by per-request costs.
pub const MAX_MONTHLY_REQUESTS: u64 = 1_000_000_000_000;

/// Largest exact integer representable in `f64` (`2^53 - 1`); larger finite
/// USD values format in scientific notation rather than saturating `u64`.
const MAX_COMMA_USD: f64 = 9_007_199_254_740_991.0;

/// Upper bound on raw `--monthly-requests` string length before allocation.
const MAX_VOLUME_INPUT_BYTES: usize = 64;

/// One lane's projected monthly and annual spend at a target request volume.
#[derive(Debug, Clone, PartialEq)]
pub struct MonthlyRoiRow {
    /// Disambiguated lane label (`provider` or `provider/model`).
    pub name: String,
    /// Model identifier.
    pub model: String,
    /// Measured or estimated cost per single successful request in USD.
    pub cost_per_request_usd: f64,
    /// Projected monthly spend (`cost_per_request_usd * monthly_requests`).
    pub monthly_usd: f64,
    /// Projected annual spend (`monthly_usd * 12.0`).
    pub annual_usd: f64,
    /// Observed task pass rate in `[0.0, 1.0]`, when a workload/judge graded this lane.
    pub task_pass_rate: Option<f64>,
    /// Mean time to first token in milliseconds.
    pub mean_ttfb_ms: f64,
}

/// Aggregated monthly cost and savings summary across all priced successful lanes.
#[derive(Debug, Clone, PartialEq)]
pub struct MonthlyRoiSummary {
    /// Target monthly request volume.
    pub monthly_requests: u64,
    /// Priced successful lanes sorted cheapest-first.
    pub rows: Vec<MonthlyRoiRow>,
    /// Cheapest reliable lane achieving the highest observed task pass rate
    /// (or cheapest reliable lane overall when no lane is task-graded).
    pub cheapest: MonthlyRoiRow,
    /// Most expensive priced lane in the race.
    pub priciest: MonthlyRoiRow,
    /// Monthly USD saved moving from `priciest` to `cheapest` (non-negative;
    /// zero when lanes span multiple `--sweep` variants or all graded lanes fail).
    pub monthly_savings_usd: f64,
    /// Annual USD saved moving from `priciest` to `cheapest` (non-negative).
    pub annual_savings_usd: f64,
}

/// Parses a positive monthly request volume such as `1000000`, `1_000_000`,
/// `100k`, `1m`, `2.5M`, or `1b`, rejecting zero, negative, non-finite, or
/// out-of-range values above [`MAX_MONTHLY_REQUESTS`].
pub fn parse_monthly_requests(raw: &str) -> Result<u64, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("monthly requests cannot be empty".into());
    }
    if trimmed.len() > MAX_VOLUME_INPUT_BYTES {
        return Err(format!(
            "monthly request volume exceeds maximum input length of {MAX_VOLUME_INPUT_BYTES} bytes"
        ));
    }
    let cleaned: String = trimmed
        .chars()
        .filter(|c| !matches!(c, '_' | ','))
        .collect();
    if cleaned.is_empty() {
        return Err("monthly requests cannot be empty".into());
    }
    let lower = cleaned.to_ascii_lowercase();
    let (num_str, mult): (&str, f64) = if let Some(prefix) = lower.strip_suffix('k') {
        (prefix, 1_000.0)
    } else if let Some(prefix) = lower.strip_suffix('m') {
        (prefix, 1_000_000.0)
    } else if let Some(prefix) = lower.strip_suffix('b') {
        (prefix, 1_000_000_000.0)
    } else {
        (lower.as_str(), 1.0)
    };

    if num_str.is_empty() || num_str.starts_with('+') || num_str.starts_with('-') {
        return Err(format!(
            "invalid monthly request volume '{raw}' (expected e.g. 100k, 1m, 1000000)"
        ));
    }

    let value: u64 = if mult == 1.0 {
        num_str.parse::<u64>().map_err(|_| {
            format!(
                "invalid monthly request volume '{raw}' (expected positive integer or k/m/b shorthand)"
            )
        })?
    } else {
        let f: f64 = num_str.parse::<f64>().map_err(|_| {
            format!("invalid monthly request volume '{raw}' (expected e.g. 100k, 1m, 2.5m)")
        })?;
        if !f.is_finite() || f <= 0.0 {
            return Err(format!(
                "invalid monthly request volume '{raw}' (must be positive and finite)"
            ));
        }
        let scaled = (f * mult).round();
        if !scaled.is_finite() || scaled < 1.0 || scaled > MAX_MONTHLY_REQUESTS as f64 {
            return Err(format!(
                "monthly request volume '{raw}' must be between 1 and {MAX_MONTHLY_REQUESTS}"
            ));
        }
        scaled as u64
    };

    if value == 0 || value > MAX_MONTHLY_REQUESTS {
        return Err(format!(
            "monthly request volume must be between 1 and {MAX_MONTHLY_REQUESTS}"
        ));
    }
    Ok(value)
}

/// Formats a monthly request volume compactly (`1M`, `250K`, `1.5M`, `500`).
#[must_use]
#[allow(clippy::manual_is_multiple_of)] // MSRV 1.88 compatibility
pub fn format_volume(n: u64) -> String {
    const B: u64 = 1_000_000_000;
    const M: u64 = 1_000_000;
    const K: u64 = 1_000;
    if n >= B {
        if n % B == 0 {
            format!("{}B", n / B)
        } else {
            format!("{:.1}B", n as f64 / B as f64)
        }
    } else if n >= M {
        let tenths = ((n as f64 / M as f64) * 10.0).round();
        if tenths >= 10_000.0 {
            "1B".to_string()
        } else if n % M == 0 {
            format!("{}M", n / M)
        } else {
            format!("{:.1}M", tenths / 10.0)
        }
    } else if n >= K {
        let tenths = ((n as f64 / K as f64) * 10.0).round();
        if tenths >= 10_000.0 {
            "1M".to_string()
        } else if n % K == 0 {
            format!("{}K", n / K)
        } else {
            format!("{:.1}K", tenths / 10.0)
        }
    } else {
        n.to_string()
    }
}

/// Formats a projected monthly or annual USD amount with thousands separators.
///
/// Finite values above `2^53 - 1` format in scientific notation so extreme
/// untrusted token counts never silently saturate a `u64` cast.
#[must_use]
pub fn format_monthly_usd(usd: f64) -> String {
    if !usd.is_finite() || usd < 0.0 {
        return "\u{2014}".to_string();
    }
    if usd == 0.0 {
        return "$0.00".to_string();
    }
    if usd > MAX_COMMA_USD {
        format!("${usd:.2e}")
    } else if usd >= 100.0 {
        format!("${}", format_u64_commas(usd.round() as u64))
    } else if usd >= 1.0 {
        format!("${usd:.2}")
    } else {
        crate::cost::format_usd(usd)
    }
}

#[allow(clippy::manual_is_multiple_of)] // MSRV 1.88 compatibility
fn format_u64_commas(n: u64) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (idx, &b) in bytes.iter().enumerate() {
        if idx > 0 && (bytes.len() - idx) % 3 == 0 {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

/// Computes monthly production spend & migration ROI across priced successful lanes.
///
/// Uses per-request cost ([`LaneSummary::cost_per_request_usd`]) so concurrent
/// (`-c > 1`) and open-loop (`--rps`) runs project per-request spend accurately.
/// Returns `None` when `monthly_requests` is out of `1..=MAX_MONTHLY_REQUESTS`
/// or when no successful lane has a finite non-negative per-request cost.
///
/// Migration savings honor three integrity guards:
/// - **Variant parity**: lanes from different `--sweep` prompt variants are
///   never compared against each other for savings (the cost table still renders).
/// - **Quality parity**: when task grading is present, `cheapest` is chosen
///   from lanes achieving the highest observed pass rate, and savings are
///   suppressed if every graded lane failed (`0%` pass rate).
/// - **Reliability preference**: among equally accurate candidates, lanes with
///   the lowest observed failure rate are preferred over flaky lanes.
#[must_use]
pub fn monthly_roi(summaries: &[LaneSummary], monthly_requests: u64) -> Option<MonthlyRoiSummary> {
    if monthly_requests == 0 || monthly_requests > MAX_MONTHLY_REQUESTS {
        return None;
    }
    let vol = monthly_requests as f64;
    struct Candidate<'a> {
        row: MonthlyRoiRow,
        variant: Option<&'a str>,
        failure_rate: f64,
    }

    let mut candidates: Vec<Candidate<'_>> = summaries
        .iter()
        .filter(|s| s.successful())
        .filter_map(|s| {
            let cost = s.cost_per_request_usd()?;
            if !cost.is_finite() || cost < 0.0 {
                return None;
            }
            let monthly = cost * vol;
            let annual = monthly * 12.0;
            if !monthly.is_finite() || !annual.is_finite() {
                return None;
            }
            let base = lane_label(s, summaries);
            let name = match &s.variant {
                Some(v) => format!("{base} [{v}]"),
                None => base,
            };
            let fail_rate = s
                .failure_rate()
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(0.0);
            Some(Candidate {
                row: MonthlyRoiRow {
                    name,
                    model: s.model.clone(),
                    cost_per_request_usd: cost,
                    monthly_usd: monthly,
                    annual_usd: annual,
                    task_pass_rate: s
                        .task_pass()
                        .and_then(|(ok, n)| (n > 0).then_some(ok as f64 / n as f64)),
                    mean_ttfb_ms: if s.mean_ttfb_ms().is_finite() && s.mean_ttfb_ms() >= 0.0 {
                        s.mean_ttfb_ms()
                    } else {
                        0.0
                    },
                },
                variant: s.variant.as_deref(),
                failure_rate: fail_rate,
            })
        })
        .collect();

    if candidates.is_empty() {
        return None;
    }

    candidates.sort_by(|a, b| {
        a.row
            .monthly_usd
            .total_cmp(&b.row.monthly_usd)
            .then_with(|| a.failure_rate.total_cmp(&b.failure_rate))
            .then_with(|| a.row.mean_ttfb_ms.total_cmp(&b.row.mean_ttfb_ms))
            .then_with(|| a.row.name.cmp(&b.row.name))
    });

    let first_variant = candidates.first()?.variant;
    let single_variant = candidates.iter().all(|c| c.variant == first_variant);

    let best_pass = candidates
        .iter()
        .filter_map(|c| c.row.task_pass_rate)
        .fold(None::<f64>, |acc, v| Some(acc.map_or(v, |a| a.max(v))));

    let first_row = candidates.first()?.row.clone();
    let priciest = candidates.last()?.row.clone();

    // Select cheapest lane among top-accuracy, most-reliable candidates.
    let eligible: Vec<&Candidate<'_>> = match best_pass {
        Some(top) => candidates
            .iter()
            .filter(|c| c.row.task_pass_rate.is_some_and(|p| p + 1e-6 >= top))
            .collect(),
        None => candidates.iter().collect(),
    };
    let min_fail = eligible
        .iter()
        .map(|c| c.failure_rate)
        .fold(f64::INFINITY, f64::min);
    let cheapest = eligible
        .iter()
        .find(|c| c.failure_rate <= min_fail + 1e-6)
        .map(|c| c.row.clone())
        .unwrap_or(first_row);

    let suppress_savings = !single_variant || best_pass.is_some_and(|p| p <= 0.0);
    let (monthly_savings, annual_savings) = if suppress_savings {
        (0.0, 0.0)
    } else {
        let m = (priciest.monthly_usd - cheapest.monthly_usd).max(0.0);
        let a = (m * 12.0).max(0.0);
        if m.is_finite() && a.is_finite() {
            (m, a)
        } else {
            (0.0, 0.0)
        }
    };

    let rows: Vec<MonthlyRoiRow> = candidates.into_iter().map(|c| c.row).collect();
    Some(MonthlyRoiSummary {
        monthly_requests,
        rows,
        cheapest,
        priciest,
        monthly_savings_usd: monthly_savings,
        annual_savings_usd: annual_savings,
    })
}

impl MonthlyRoiSummary {
    /// One-line plain-text ROI callout when switching from the priciest priced
    /// lane to the cheapest quality-leading reliable lane yields strictly
    /// positive finite savings (suppressed across mixed `--sweep` variants or
    /// when every graded lane scored `0%`).
    #[must_use]
    pub fn headline(&self) -> Option<String> {
        if self.rows.len() < 2
            || (self.cheapest.name == self.priciest.name
                && self.cheapest.model == self.priciest.model)
            || !self.monthly_savings_usd.is_finite()
            || !self.annual_savings_usd.is_finite()
            || self.monthly_savings_usd <= 1e-9
            || self
                .cheapest
                .task_pass_rate
                .is_some_and(|r| !r.is_finite() || r <= 0.0)
        {
            return None;
        }
        let vol = format_volume(self.monthly_requests);
        let pass_suffix = self
            .cheapest
            .task_pass_rate
            .filter(|r| r.is_finite())
            .map(|r| format!(" at {:.0}% accuracy", r * 100.0))
            .unwrap_or_default();
        Some(format!(
            "ROI at {vol} req/mo: {} ({}/mo) saves {}/mo ({}/yr) vs {} ({}/mo){pass_suffix}",
            crate::util::sanitize_control_chars(&self.cheapest.name),
            format_monthly_usd(self.cheapest.monthly_usd),
            format_monthly_usd(self.monthly_savings_usd),
            format_monthly_usd(self.annual_savings_usd),
            crate::util::sanitize_control_chars(&self.priciest.name),
            format_monthly_usd(self.priciest.monthly_usd),
        ))
    }

    /// Renders the 5-column Markdown spend projection table shared by Markdown
    /// reports and sticky GitHub PR comments.
    pub(crate) fn markdown_table(&self) -> String {
        let mut out = String::from("| Lane | Model | Cost/req | Monthly | Annual |\n");
        out.push_str("|---|---|---:|---:|---:|\n");
        for row in &self.rows {
            out.push_str(&format!(
                "| {} | {} | {} | {} | {} |\n",
                crate::util::md_escape_cell(&row.name),
                crate::util::md_code_span(&row.model, true),
                crate::cost::format_usd(row.cost_per_request_usd),
                format_monthly_usd(row.monthly_usd),
                format_monthly_usd(row.annual_usd),
            ));
        }
        out
    }

    /// Renders a compact Markdown section with a table of monthly/annual spend
    /// and a savings callout.
    #[must_use]
    pub fn markdown_section(&self) -> String {
        let vol = format_volume(self.monthly_requests);
        let mut out = format!("\n## Monthly Cost & ROI ({vol} req/mo)\n\n");
        if let Some(line) = self.headline() {
            out.push_str(&format!("> {}\n\n", crate::util::md_escape_cell(&line)));
        }
        out.push_str(&self.markdown_table());
        out
    }

    /// Renders a compact HTML `<section>` for standalone HTML reports (`--html`).
    #[must_use]
    pub fn html_section(&self) -> String {
        let vol = format_volume(self.monthly_requests);
        let mut out = format!(
            "<section><h2>Monthly Cost &amp; ROI ({} req/mo)</h2>",
            crate::util::html_escape(&vol)
        );
        if let Some(line) = self.headline() {
            out.push_str(&format!(
                "<p style='color:#3fb950;font-weight:600'>{}</p>",
                crate::util::html_escape(&line)
            ));
        }
        out.push_str(
            "<table><tr><th>Lane</th><th>Model</th><th>Cost/req</th><th>Monthly</th><th>Annual</th></tr>",
        );
        for row in &self.rows {
            out.push_str(&format!(
                "<tr><td>{}</td><td><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td></tr>",
                crate::util::html_escape(&row.name),
                crate::util::html_escape(&row.model),
                crate::util::html_escape(&crate::cost::format_usd(row.cost_per_request_usd)),
                crate::util::html_escape(&format_monthly_usd(row.monthly_usd)),
                crate::util::html_escape(&format_monthly_usd(row.annual_usd)),
            ));
        }
        out.push_str("</table></section>");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::RunMetrics;

    fn priced_lane(
        name: &str,
        model: &str,
        input_rate: f64,
        output_rate: f64,
        prompt_tokens: u64,
        output_tokens: u64,
        task_ok: Option<bool>,
    ) -> LaneSummary {
        let mut book = crate::cost::PriceBook::new();
        book.insert(
            format!("{name}/{model}"),
            crate::cost::TokenRates {
                input: input_rate,
                output: output_rate,
                cache_read: None,
                cache_write: None,
                cache_write_1h: None,
            },
        );
        LaneSummary {
            name: name.into(),
            model: model.into(),
            concurrency: 1,
            price_book: Some(book),
            runs: vec![RunMetrics {
                ttfb_ms: 120.0,
                total_ms: 400.0,
                tokens: output_tokens,
                prompt_tokens,
                task_ok,
                ..RunMetrics::default()
            }],
            ..LaneSummary::default()
        }
    }

    #[test]
    fn parse_monthly_requests_handles_shorthand_and_rejects_bounds() {
        assert_eq!(parse_monthly_requests("1000000"), Ok(1_000_000));
        assert_eq!(parse_monthly_requests("1_000_000"), Ok(1_000_000));
        assert_eq!(parse_monthly_requests("100k"), Ok(100_000));
        assert_eq!(parse_monthly_requests("2.5M"), Ok(2_500_000));
        assert_eq!(parse_monthly_requests("1b"), Ok(1_000_000_000));
        assert!(parse_monthly_requests("0").is_err());
        assert!(parse_monthly_requests("-5m").is_err());
        assert!(parse_monthly_requests("abc").is_err());
        assert!(parse_monthly_requests("2000000000000").is_err());
        assert!(parse_monthly_requests(&"9".repeat(MAX_VOLUME_INPUT_BYTES + 1)).is_err());
    }

    #[test]
    fn monthly_roi_never_recommends_broken_zero_pass_lane_as_savings() {
        let broken_cheap =
            priced_lane("openai", "cheap-broken", 0.15, 0.60, 1000, 500, Some(false));
        let pass_mid = priced_lane("anthropic", "mid-pass", 0.80, 4.00, 1000, 500, Some(true));
        let pass_expensive = priced_lane(
            "anthropic",
            "expensive-pass",
            3.00,
            15.00,
            1000,
            500,
            Some(true),
        );

        let roi = monthly_roi(&[broken_cheap, pass_mid, pass_expensive], 1_000_000)
            .expect("priced lanes must yield ROI");
        assert_eq!(roi.cheapest.model, "mid-pass");
        assert_eq!(roi.priciest.model, "expensive-pass");
        assert!(roi.monthly_savings_usd > 0.0);
        let headline = roi.headline().expect("positive savings headline");
        assert!(headline.contains("1M req/mo"));
        assert!(headline.contains("100% accuracy"));
    }

    #[test]
    fn monthly_roi_suppresses_savings_when_all_graded_lanes_fail_or_variants_differ() {
        // 1. All graded lanes failed (0% accuracy) -> never claim savings at 0%.
        let bad_a = priced_lane("a", "m1", 0.2, 0.6, 1000, 500, Some(false));
        let bad_b = priced_lane("b", "m2", 5.0, 15.0, 1000, 500, Some(false));
        let zero_roi = monthly_roi(&[bad_a, bad_b], 1_000_000).expect("table still builds");
        assert_eq!(zero_roi.monthly_savings_usd, 0.0);
        assert!(zero_roi.headline().is_none());

        // 2. Mixed `--sweep` variants -> never compare short prompt vs long prompt.
        let mut short = priced_lane("openai", "m", 1.0, 2.0, 100, 50, None);
        short.variant = Some("short".into());
        let mut long = priced_lane("openai", "m", 1.0, 2.0, 5000, 1000, None);
        long.variant = Some("long".into());
        let sweep_roi = monthly_roi(&[short, long], 1_000_000).expect("table still builds");
        assert_eq!(sweep_roi.rows.len(), 2);
        assert_eq!(sweep_roi.monthly_savings_usd, 0.0);
        assert!(sweep_roi.headline().is_none());
    }

    #[test]
    fn monthly_roi_prefers_reliable_lane_and_normalizes_concurrency_per_request() {
        // Flaky cheap lane fails most rounds; reliable mid lane has 0 failures.
        let mut flaky = priced_lane("flaky", "m", 0.2, 0.6, 1000, 500, None);
        flaky.failures = vec![
            crate::bench::RoundFailure {
                task_checked: false,
                requests: Vec::new(),
                elapsed_ms: 100.0,
                class: crate::bench::FailureClass::Timeout,
                attempts: 1,
                message: "timeout".into(),
                prompt_id: String::new(),
            };
            4
        ];
        let reliable = priced_lane("reliable", "m", 0.8, 2.0, 1000, 500, None);
        let pricey = priced_lane("pricey", "m", 5.0, 15.0, 1000, 500, None);

        let roi = monthly_roi(&[flaky, reliable, pricey], 1_000_000).expect("roi");
        assert_eq!(roi.cheapest.name, "reliable");
        assert_eq!(roi.priciest.name, "pricey");

        // Concurrency 4 aggregates 4 requests per round -> per-request monthly
        // cost must match concurrency 1, not inflate 4x.
        let c1 = priced_lane("p", "m", 1.0, 2.0, 1000, 500, None);
        let mut c4 = priced_lane("p", "m", 1.0, 2.0, 4000, 2000, None);
        c4.concurrency = 4;
        let roi_c1 = monthly_roi(&[c1], 1_000_000).expect("c1 roi");
        let roi_c4 = monthly_roi(&[c4], 1_000_000).expect("c4 roi");
        assert!((roi_c1.cheapest.monthly_usd - roi_c4.cheapest.monthly_usd).abs() < 1e-6);
    }

    #[test]
    fn headline_rejects_nan_and_format_usd_avoids_u64_saturation() {
        let row = MonthlyRoiRow {
            name: "a".into(),
            model: "m".into(),
            cost_per_request_usd: 0.001,
            monthly_usd: 1000.0,
            annual_usd: 12000.0,
            task_pass_rate: None,
            mean_ttfb_ms: 50.0,
        };
        let mut row2 = row.clone();
        row2.name = "b".into();
        let bad = MonthlyRoiSummary {
            monthly_requests: 1_000_000,
            rows: vec![row.clone(), row2.clone()],
            cheapest: row,
            priciest: row2,
            monthly_savings_usd: f64::NAN,
            annual_savings_usd: f64::INFINITY,
        };
        assert!(bad.headline().is_none());

        assert_eq!(format_volume(500), "500");
        assert_eq!(format_volume(100_000), "100K");
        assert_eq!(format_volume(999_950), "1M");
        assert_eq!(format_volume(1_000_000), "1M");
        assert_eq!(format_volume(1_500_000), "1.5M");
        assert_eq!(format_volume(999_950_000), "1B");
        assert_eq!(format_monthly_usd(0.0), "$0.00");
        assert_eq!(format_monthly_usd(12.345), "$12.35");
        assert_eq!(format_monthly_usd(1932.4), "$1,932");
        assert_eq!(format_monthly_usd(f64::NAN), "\u{2014}");
        let huge = format_monthly_usd(1e25);
        assert!(huge.contains("e25"), "expected scientific notation: {huge}");
        let max_f = format_monthly_usd(f64::MAX);
        assert!(max_f.starts_with('$') && max_f.contains('e'), "{max_f}");
    }
}
