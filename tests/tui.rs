//! TUI rendering tests using ratatui's in-memory `TestBackend`.
//!
//! The live event loop needs a real terminal; `render` is exercised
//! directly against a fake backend buffer instead.

use llmrace::tui::Tui;
use ratatui::{backend::TestBackend, Terminal};
use std::sync::Arc;

fn draw(tui: &Tui, w: u16, h: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
    terminal.draw(|f| tui.render(f)).unwrap();
    let buffer = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..buffer.area.height {
        for x in 0..buffer.area.width {
            out.push_str(buffer[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

fn upd(
    provider: &str,
    model: &str,
    tokens: u64,
    finished: bool,
    error: Option<&str>,
) -> llmrace::bench::LaneUpdate {
    llmrace::bench::LaneUpdate {
        provider: Arc::from(provider),
        variant: None,
        model: Some(Arc::from(model)),
        tokens,
        elapsed_ms: 250.0,
        ttfb_ms: Some(12.0),
        finished,
        error: error.map(str::to_string),
        server_ms: None,
        last_token: None,
        ratelimit: Some("2999".into()),
        summary: None,
    }
}

#[test]
fn renders_streaming_lane() {
    let lanes = vec![(Arc::from("mock"), None, "mock-1".to_string())];
    let mut tui = Tui::new(lanes, "prompt".into(), 2);
    tui.update(upd("mock", "mock-1", 14, false, None));
    let buf = draw(&tui, 100, 12);
    assert!(buf.contains("MOCK"), "lane title: {buf}");
    assert!(buf.contains("streaming"), "{buf}");
    assert!(buf.contains("14 tok"), "{buf}");
    assert!(buf.contains("mock-1"), "{buf}");
}

#[test]
fn renders_finished_lane_with_time_and_ratelimit() {
    let lanes = vec![(Arc::from("mock"), None, "mock-1".to_string())];
    let mut tui = Tui::new(lanes, "p".into(), 2);
    tui.update(upd("mock", "mock-1", 24, true, None));
    let buf = draw(&tui, 100, 12);
    assert!(buf.contains("250 ms"), "finish time: {buf}");
    assert!(buf.contains("ratelimit"), "{buf}");
    assert!(buf.contains("2999"), "{buf}");
}

#[test]
fn renders_lane_error() {
    let lanes = vec![(Arc::from("mock"), None, "mock-1".to_string())];
    let mut tui = Tui::new(lanes, "p".into(), 2);
    tui.update(upd(
        "mock",
        "mock-1",
        0,
        true,
        Some("HTTP 401 unauthorized"),
    ));
    let buf = draw(&tui, 100, 12);
    assert!(buf.contains("HTTP 401"), "{buf}");
}

#[test]
fn duplicate_providers_show_model_in_title() {
    let lanes = vec![
        (Arc::from("openai"), None, "gpt-4o-mini".to_string()),
        (Arc::from("openai"), None, "gpt-4.1".to_string()),
    ];
    let mut tui = Tui::new(lanes, "p".into(), 2);
    tui.update(upd("openai", "gpt-4o-mini", 5, false, None));
    tui.update(upd("openai", "gpt-4.1", 9, false, None));
    let buf = draw(&tui, 120, 20);
    assert!(buf.contains("gpt-4o-mini"), "{buf}");
    assert!(buf.contains("gpt-4.1"), "{buf}");
    assert_eq!(
        tui.lane_progress("openai", None, Some("gpt-4.1")),
        Some((9, false))
    );
}

#[test]
fn transient_error_clears_on_recovery() {
    let lanes = vec![(Arc::from("mock"), None, "mock-1".to_string())];
    let mut tui = Tui::new(lanes, "p".into(), 2);
    tui.update(upd(
        "mock",
        "mock-1",
        3,
        false,
        Some("round failed, retrying"),
    ));
    let mid = draw(&tui, 100, 12);
    assert!(mid.contains("retrying"), "{mid}");
    // tokens flow again on the next round — error must clear
    tui.update(upd("mock", "mock-1", 7, false, None));
    let after = draw(&tui, 100, 12);
    assert!(!after.contains("retrying"), "{after}");
    assert!(after.contains("streaming"), "{after}");
    // lane ultimately finishes clean
    tui.update(upd("mock", "mock-1", 24, true, None));
    let done = draw(&tui, 100, 12);
    assert!(done.contains("250 ms"), "{done}");
}

#[test]
fn long_prompt_is_truncated_in_header() {
    let long = "word ".repeat(40);
    let tui = Tui::new(vec![(Arc::from("mock"), None, "m".into())], long, 1);
    let buf = draw(&tui, 90, 10);
    assert!(buf.contains('…'), "ellipsis expected: {buf}");
}

#[test]
fn long_ttfb_shows_thinking_state() {
    let lanes = vec![(Arc::from("gpt5"), None, "gpt-5-nano".to_string())];
    let mut tui = Tui::new(lanes, "p".into(), 2);
    // 2s elapsed, no first token yet
    tui.update(llmrace::bench::LaneUpdate {
        provider: Arc::from("gpt5"),
        variant: None,
        model: Some(Arc::from("gpt-5-nano")),
        tokens: 0,
        elapsed_ms: 2_000.0,
        ttfb_ms: None,
        finished: false,
        error: None,
        server_ms: None,
        last_token: None,
        ratelimit: None,
        summary: None,
    });
    let buf = draw(&tui, 100, 12);
    assert!(buf.contains("thinking"), "{buf}");
    assert!(buf.contains("2.0s"), "{buf}");
    assert!(!buf.contains("streaming"), "{buf}");

    // short waits and tokened lanes keep the streaming label
    let mut early = Tui::new(vec![(Arc::from("m"), None, "m".into())], "p".into(), 2);
    early.update(upd("m", "m", 0, false, None)); // elapsed 250ms
    let buf2 = draw(&early, 100, 12);
    assert!(buf2.contains("streaming"), "{buf2}");
}

#[test]
fn finished_reasoning_lane_shows_brain() {
    let lanes = vec![(Arc::from("openai"), None, "gpt-5-nano".to_string())];
    let mut tui = Tui::new(lanes, "p".into(), 2);
    tui.update(upd("openai", "gpt-5-nano", 24, true, None));
    let buf = draw(&tui, 100, 12);
    assert!(buf.contains('🧠'), "reasoning lane must flag: {buf}");

    let classic = Tui::new(
        vec![(Arc::from("openai"), None, "gpt-4o-mini".to_string())],
        "p".into(),
        2,
    );
    let buf2 = draw(&classic, 100, 12);
    assert!(!buf2.contains('🧠'), "{buf2}");
}

#[test]
fn post_race_summary_renders_verdict_podium_value_scatter_and_slo_sanitized() {
    use llmrace::bench::{LaneSummary, RunMetrics};
    use llmrace::cost::{PriceBook, TokenRates};
    use llmrace::gates::SloPolicy;

    let mut book = PriceBook::new();
    book.insert(
        "fast/m1",
        TokenRates {
            input: 1.0,
            output: 2.0,
            cache_read: None,
            cache_write: None,
            cache_write_1h: None,
        },
    );
    book.insert(
        "accurate/m2",
        TokenRates {
            input: 0.5,
            output: 1.0,
            cache_read: None,
            cache_write: None,
            cache_write_1h: None,
        },
    );

    let make_summary =
        |name: &str, model: &str, ttfb: f64, total: f64, tok: u64, passed: usize| LaneSummary {
            name: name.into(),
            model: model.into(),
            concurrency: 1,
            price_book: Some(book.clone()),
            runs: (0..4)
                .map(|i| RunMetrics {
                    ttfb_ms: ttfb,
                    total_ms: total + i as f64 * 2.0,
                    tokens: tok,
                    prompt_tokens: 100,
                    task_ok: Some(i < passed),
                    ..RunMetrics::default()
                })
                .collect(),
            ..LaneSummary::default()
        };

    let s_fast = make_summary("fast", "m1", 80.0, 240.0, 120, 2);
    let s_acc = make_summary("accurate", "m2", 140.0, 360.0, 100, 4);

    let mut tui = Tui::new(
        vec![
            (Arc::from("fast"), None, "m1".into()),
            (Arc::from("accurate"), None, "m2".into()),
        ],
        "coding".into(),
        4,
    )
    .with_price_book(Some(&book))
    .with_slo(Some(SloPolicy {
        min_task_pass_rate: Some(0.9),
        ..Default::default()
    }));

    let mut u1 = upd("fast", "m1", 120, true, None);
    u1.summary = Some(Arc::new(s_fast));
    tui.update(u1);
    let mut u2 = upd("accurate", "m2", 100, true, None);
    u2.summary = Some(Arc::new(s_acc));
    tui.update(u2);

    let screen = draw(&tui, 140, 42);
    assert!(screen.contains("Verdict:"), "missing verdict: {screen}");
    assert!(
        screen.contains("Podium (Balanced)"),
        "missing podium: {screen}"
    );
    assert!(screen.contains("Best Goodput"), "{screen}");
    assert!(screen.contains("Top Accuracy"), "{screen}");
    assert!(screen.contains("Best $/pass"), "{screen}");
    assert!(screen.contains("TTFT vs Goodput"), "{screen}");
    assert!(
        screen.contains("SLO FAILED"),
        "missing SLO banner: {screen}"
    );
    assert!(screen.contains("pass 4/4"), "{screen}");
    assert!(screen.contains("pass 2/4"), "{screen}");

    // Interactive weight preset cycling (w)
    assert_eq!(tui.active_weight_label(), "Balanced");
    tui.cycle_weights();
    assert_eq!(tui.active_weight_label(), "Speed");
    let speed_screen = draw(&tui, 140, 42);
    assert!(speed_screen.contains("Podium (Speed)"), "{speed_screen}");

    // Interactive scatter plot toggle (p) switches to $/pass vs Accuracy
    assert_eq!(tui.scatter_mode_label(), "TTFT");
    assert!(tui.toggle_scatter_mode());
    assert_eq!(tui.scatter_mode_label(), "$/pass");
    let value_screen = draw(&tui, 140, 42);
    assert!(
        value_screen.contains("$/pass vs Accuracy"),
        "missing value scatter: {value_screen}"
    );
    assert!(!value_screen.contains("NaN"), "{value_screen}");

    // Untrusted control + BiDi chars in LaneSummary never leak into cells.
    let evil_name = "evil\x1b]52;c;abc\x07\u{202e}";
    let mut evil_tui = Tui::new(
        vec![
            (Arc::from(evil_name), None, "m\u{202e}1".into()),
            (Arc::from("clean"), None, "m2".into()),
        ],
        "p".into(),
        2,
    );
    let s_evil = make_summary(evil_name, "m\u{202e}1", 50.0, 150.0, 90, 2);
    let s_clean = make_summary("clean", "m2", 100.0, 250.0, 80, 2);
    let mut ue = upd(evil_name, "m\u{202e}1", 90, true, None);
    ue.summary = Some(Arc::new(s_evil));
    evil_tui.update(ue);
    let mut uc = upd("clean", "m2", 80, true, None);
    uc.summary = Some(Arc::new(s_clean));
    evil_tui.update(uc);

    let mut terminal = Terminal::new(TestBackend::new(140, 42)).unwrap();
    terminal.draw(|f| evil_tui.render(f)).unwrap();
    for cell in terminal.backend().buffer().content() {
        assert!(
            !cell
                .symbol()
                .chars()
                .any(|c| c.is_control() || c == '\u{202e}'),
            "unsafe char leaked into post-race TUI cell: {:?}",
            cell.symbol()
        );
    }
}

#[test]
fn tui_handles_failed_summary_sweeps_custom_weights_invalid_slo_and_non_finite_floats() {
    use llmrace::bench::{LaneSummary, RunMetrics};
    use llmrace::gates::SloPolicy;
    use llmrace::score::Weights;

    let ok_summary = |name: &str, variant: Option<&str>, ttfb: f64, total: f64| LaneSummary {
        name: name.into(),
        model: "m1".into(),
        variant: variant.map(str::to_string),
        concurrency: 1,
        runs: vec![
            RunMetrics {
                ttfb_ms: ttfb,
                total_ms: total,
                tokens: 100,
                ..RunMetrics::default()
            },
            RunMetrics {
                ttfb_ms: ttfb + 5.0,
                total_ms: total + 10.0,
                tokens: 100,
                ..RunMetrics::default()
            },
        ],
        ..LaneSummary::default()
    };

    // 1. Failed summary sent with error=None must still reconcile to failed
    //    and never win Lowest TTFT = 0 ms.
    let failed_summary = LaneSummary {
        name: "dead".into(),
        model: "m1".into(),
        error: Some("503 upstream".into()),
        ..LaneSummary::default()
    };
    let mut tui = Tui::new(
        vec![
            (Arc::from("dead"), None, "m1".into()),
            (Arc::from("alive"), None, "m1".into()),
        ],
        "p".into(),
        2,
    );
    let mut u_dead = upd("dead", "m1", 0, true, None);
    u_dead.elapsed_ms = 50.0;
    u_dead.summary = Some(Arc::new(failed_summary));
    tui.update(u_dead);
    let mut u_alive = upd("alive", "m1", 100, true, None);
    u_alive.summary = Some(Arc::new(ok_summary("alive", None, 120.0, 300.0)));
    tui.update(u_alive);
    let screen = draw(&tui, 140, 36);
    assert!(screen.contains("503 upstream"), "{screen}");
    assert!(screen.contains("122 ms"), "{screen}");
    assert!(!screen.contains("0 ms\n"), "{screen}");
    // Unpriced / ungraded race must not switch to $/pass scatter.
    assert!(!tui.toggle_scatter_mode());
    assert_eq!(tui.scatter_mode_label(), "TTFT");

    // 2. Multi-variant sweep must never flash a single-variant Podium mid-race or post-race.
    let mut sweep = Tui::new(
        vec![
            (Arc::from("a"), Some(Arc::from("short")), "m1".into()),
            (Arc::from("b"), Some(Arc::from("short")), "m1".into()),
            (Arc::from("a"), Some(Arc::from("long")), "m1".into()),
        ],
        "sweep".into(),
        2,
    );
    for prov in ["a", "b"] {
        let mut u = upd(prov, "m1", 100, true, None);
        u.variant = Some(Arc::from("short"));
        u.summary = Some(Arc::new(ok_summary(prov, Some("short"), 80.0, 220.0)));
        sweep.update(u);
    }
    let mid_sweep = draw(&sweep, 140, 36);
    assert!(
        !mid_sweep.contains("Podium ("),
        "sweep must not show single-variant podium mid-race: {mid_sweep}"
    );
    assert!(mid_sweep.contains("Standings by goodput"), "{mid_sweep}");

    // 3. Custom weights with zero effective weight on unpriced race stays cycleable via w,
    //    and NaN custom weights fall back to Balanced.
    let cost_only = Weights {
        ttfb: 0.0,
        tps: 0.0,
        p95: 0.0,
        cost: 100.0,
        task: 0.0,
        cost_per_pass: 0.0,
    };
    let mut custom = Tui::new(
        vec![
            (Arc::from("a"), None, "m1".into()),
            (Arc::from("b"), None, "m1".into()),
        ],
        "p".into(),
        2,
    )
    .with_weights(cost_only);
    assert_eq!(custom.active_weight_label(), "Custom");
    for (prov, total) in [("a", 200.0), ("b", 300.0)] {
        let mut u = upd(prov, "m1", 100, true, None);
        u.summary = Some(Arc::new(ok_summary(prov, None, 80.0, total)));
        custom.update(u);
    }
    let before_cycle = draw(&custom, 140, 36);
    assert!(
        before_cycle.contains("weights (Custom)"),
        "w hint must remain visible when custom weights drop out: {before_cycle}"
    );
    custom.cycle_weights();
    assert_eq!(custom.active_weight_label(), "Balanced");
    let after_cycle = draw(&custom, 140, 36);
    assert!(after_cycle.contains("Podium (Balanced)"), "{after_cycle}");

    let nan_tui =
        Tui::new(vec![(Arc::from("a"), None, "m1".into())], "p".into(), 1).with_weights(Weights {
            ttfb: f64::NAN,
            ..Weights::default()
        });
    assert_eq!(nan_tui.active_weight_label(), "Balanced");

    // 4. Invalid SLO policy fails closed with a banner, and NaN/Inf/f64::MAX inputs
    //    never render "NaN" or "inf".
    let mut hostile = Tui::new(
        vec![
            (Arc::from("a"), None, "m1".into()),
            (Arc::from("b"), None, "m1".into()),
        ],
        "p".into(),
        2,
    )
    .with_slo(Some(SloPolicy {
        max_error_rate: Some(2.0), // invalid (> 1.0)
        ..Default::default()
    }));
    let mut inf_stream = upd("a", "m1", 0, false, None);
    inf_stream.elapsed_ms = f64::INFINITY;
    inf_stream.ttfb_ms = Some(f64::NAN);
    inf_stream.server_ms = Some(f64::INFINITY);
    hostile.update(inf_stream);
    let mid_hostile = draw(&hostile, 140, 36);
    assert!(
        !mid_hostile.contains("NaN") && !mid_hostile.contains("inf"),
        "{mid_hostile}"
    );

    let mut huge = ok_summary("a", None, f64::MAX, f64::MAX);
    huge.runs[0].ttfb_ms = f64::INFINITY;
    let mut u_huge = upd("a", "m1", 100, true, None);
    u_huge.summary = Some(Arc::new(huge));
    hostile.update(u_huge);
    let mut u_ok = upd("b", "m1", 100, true, None);
    u_ok.summary = Some(Arc::new(ok_summary("b", None, 80.0, 220.0)));
    hostile.update(u_ok);

    let end_hostile = draw(&hostile, 140, 36);
    assert!(end_hostile.contains("SLO policy error"), "{end_hostile}");
    assert!(
        !end_hostile.contains("NaN") && !end_hostile.contains("inf ms"),
        "{end_hostile}"
    );
}
