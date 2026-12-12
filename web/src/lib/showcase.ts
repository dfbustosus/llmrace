import type {
  LaneLiveState,
  LanePreviews,
  RaceCompleteEnvelope,
  RaceReport,
} from '../types';

/**
 * Realistic curated 4-model benchmark showcase grounded in real `coding` preset
 * shapes so first-time users without API keys experience live streaming
 * telemetry, Pareto tradeoffs, 95% CIs, $/pass spread, and prompt diffs.
 * Explicitly labeled as a simulated showcase in the UI.
 */
export const SHOWCASE_REPORT: RaceReport = {
  tool: 'llmrace',
  version: '1.52.0',
  prompt: 'preset:coding',
  runs: 4,
  max_tokens: 256,
  request_sha256: 'c48e1a9d7f204b1288a901e34b72e110c66e904d2f0e3a81e7b31a928f14c0ab',
  verdict:
    'Verdict: groq leads on goodput — 274.6 tok/s, 312 ms mean, TTFT 138 ms, 4/4 prompts passed — 2.1x faster than anthropic in mean latency; the mean-latency difference is significant (p=0.002).',
  significance: {
    a: 'groq',
    b: 'anthropic',
    delta_ms: -346.4,
    p_value: 0.0021,
    significant: true,
  },
  slo_breaches: [],
  workload: [
    'coding-v1-sql-cte',
    'coding-v1-http-429',
    'coding-v1-bigo-bsearch',
    'coding-v1-rust-mut',
  ],
  providers: [
    {
      provider: 'groq',
      model: 'llama-3.3-70b-versatile',
      successful: true,
      concurrency: 1,
      mean_total_ms: 312.4,
      ci95_total_ms: [284.0, 340.8],
      p50_total_ms: 308.0,
      p95_total_ms: 368.0,
      request_total_p99_ms: 382.0,
      mean_ttfb_ms: 138.0,
      ttfb_p50_ms: 134.0,
      ttfb_p95_ms: 168.0,
      itl_p95_ms: 8.4,
      mean_tokens_per_sec: 274.6,
      goodput_tokens_per_sec: 274.6,
      cost_per_run_usd: 0.000084,
      cost_per_pass_usd: 0.000084,
      cache_hit_rate: null,
      reasoning_tokens: 0,
      thinking_ms_estimate: null,
      task_pass: [4, 4],
      task_pass_rate: 1.0,
      judge_pass_rate: 1.0,
      judge_score: 0.96,
      failure_rate: 0.0,
      stutters: 0,
      failures: [],
      prompts: [
        { id: 'coding-v1-sql-cte', rounds: 1, failed_rounds: 0, mean_total_ms: 368, mean_ttfb_ms: 142, mean_tokens_per_sec: 286.4, task_pass: [1, 1], task_pass_rate: 1.0 },
        { id: 'coding-v1-http-429', rounds: 1, failed_rounds: 0, mean_total_ms: 284, mean_ttfb_ms: 132, mean_tokens_per_sec: 268.2, task_pass: [1, 1], task_pass_rate: 1.0 },
        { id: 'coding-v1-bigo-bsearch', rounds: 1, failed_rounds: 0, mean_total_ms: 308, mean_ttfb_ms: 140, mean_tokens_per_sec: 274.0, task_pass: [1, 1], task_pass_rate: 1.0 },
        { id: 'coding-v1-rust-mut', rounds: 1, failed_rounds: 0, mean_total_ms: 289, mean_ttfb_ms: 138, mean_tokens_per_sec: 269.8, task_pass: [1, 1], task_pass_rate: 1.0 },
      ],
    },
    {
      provider: 'anthropic',
      model: 'claude-haiku-4-5',
      successful: true,
      concurrency: 1,
      mean_total_ms: 658.8,
      ci95_total_ms: [612.0, 705.6],
      p50_total_ms: 651.0,
      p95_total_ms: 742.0,
      request_total_p99_ms: 764.0,
      mean_ttfb_ms: 342.0,
      ttfb_p50_ms: 336.0,
      ttfb_p95_ms: 396.0,
      cold_ttfb_ms: 418.0,
      warm_ttfb_ms: 286.0,
      itl_p95_ms: 14.2,
      mean_tokens_per_sec: 148.2,
      goodput_tokens_per_sec: 148.2,
      cost_per_run_usd: 0.000245,
      cost_per_pass_usd: 0.000245,
      cache_hit_rate: 0.72,
      cache_savings_usd: 0.00009,
      reasoning_tokens: 0,
      thinking_ms_estimate: null,
      task_pass: [4, 4],
      task_pass_rate: 1.0,
      judge_pass_rate: 1.0,
      judge_score: 0.99,
      failure_rate: 0.0,
      stutters: 0,
      failures: [],
      prompts: [
        { id: 'coding-v1-sql-cte', rounds: 1, failed_rounds: 0, mean_total_ms: 742, mean_ttfb_ms: 396, mean_tokens_per_sec: 152.1, task_pass: [1, 1], task_pass_rate: 1.0 },
        { id: 'coding-v1-http-429', rounds: 1, failed_rounds: 0, mean_total_ms: 618, mean_ttfb_ms: 324, mean_tokens_per_sec: 144.8, task_pass: [1, 1], task_pass_rate: 1.0 },
        { id: 'coding-v1-bigo-bsearch', rounds: 1, failed_rounds: 0, mean_total_ms: 651, mean_ttfb_ms: 336, mean_tokens_per_sec: 149.4, task_pass: [1, 1], task_pass_rate: 1.0 },
        { id: 'coding-v1-rust-mut', rounds: 1, failed_rounds: 0, mean_total_ms: 624, mean_ttfb_ms: 312, mean_tokens_per_sec: 146.5, task_pass: [1, 1], task_pass_rate: 1.0 },
      ],
    },
    {
      provider: 'openai',
      model: 'gpt-4.1-mini',
      successful: true,
      concurrency: 1,
      mean_total_ms: 784.2,
      ci95_total_ms: [730.0, 838.4],
      p50_total_ms: 778.0,
      p95_total_ms: 882.0,
      request_total_p99_ms: 912.0,
      mean_ttfb_ms: 288.0,
      ttfb_p50_ms: 282.0,
      ttfb_p95_ms: 344.0,
      cold_ttfb_ms: 348.0,
      warm_ttfb_ms: 244.0,
      itl_p95_ms: 19.6,
      mean_tokens_per_sec: 109.4,
      goodput_tokens_per_sec: 109.4,
      cost_per_run_usd: 0.000112,
      cost_per_pass_usd: 0.000112,
      cache_hit_rate: 0.64,
      reasoning_tokens: 0,
      thinking_ms_estimate: null,
      task_pass: [4, 4],
      task_pass_rate: 1.0,
      judge_pass_rate: 1.0,
      judge_score: 0.97,
      failure_rate: 0.0,
      stutters: 1,
      failures: [],
      prompts: [
        { id: 'coding-v1-sql-cte', rounds: 1, failed_rounds: 0, mean_total_ms: 882, mean_ttfb_ms: 344, mean_tokens_per_sec: 112.4, task_pass: [1, 1], task_pass_rate: 1.0 },
        { id: 'coding-v1-http-429', rounds: 1, failed_rounds: 0, mean_total_ms: 746, mean_ttfb_ms: 274, mean_tokens_per_sec: 106.8, task_pass: [1, 1], task_pass_rate: 1.0 },
        { id: 'coding-v1-bigo-bsearch', rounds: 1, failed_rounds: 0, mean_total_ms: 778, mean_ttfb_ms: 282, mean_tokens_per_sec: 110.2, task_pass: [1, 1], task_pass_rate: 1.0 },
        { id: 'coding-v1-rust-mut', rounds: 1, failed_rounds: 0, mean_total_ms: 731, mean_ttfb_ms: 252, mean_tokens_per_sec: 108.2, task_pass: [1, 1], task_pass_rate: 1.0 },
      ],
    },
    {
      provider: 'deepseek',
      model: 'deepseek-reasoner',
      successful: true,
      concurrency: 1,
      mean_total_ms: 1492.0,
      ci95_total_ms: [1345.0, 1639.0],
      p50_total_ms: 1468.0,
      p95_total_ms: 1740.0,
      request_total_p99_ms: 1812.0,
      mean_ttfb_ms: 486.0,
      ttfb_p50_ms: 472.0,
      ttfb_p95_ms: 562.0,
      itl_p95_ms: 26.8,
      mean_tokens_per_sec: 76.4,
      goodput_tokens_per_sec: 76.4,
      cost_per_run_usd: 0.000042,
      cost_per_pass_usd: 0.000056,
      cache_hit_rate: 0.58,
      reasoning_tokens: 142,
      thinking_ms_estimate: 618.0,
      task_pass: [3, 4],
      task_pass_rate: 0.75,
      judge_pass_rate: 0.75,
      judge_score: 0.84,
      failure_rate: 0.0,
      stutters: 2,
      failures: [],
      prompts: [
        { id: 'coding-v1-sql-cte', rounds: 1, failed_rounds: 0, mean_total_ms: 1740, mean_ttfb_ms: 562, mean_tokens_per_sec: 79.1, task_pass: [0, 1], task_pass_rate: 0.0 },
        { id: 'coding-v1-http-429', rounds: 1, failed_rounds: 0, mean_total_ms: 1388, mean_ttfb_ms: 454, mean_tokens_per_sec: 74.2, task_pass: [1, 1], task_pass_rate: 1.0 },
        { id: 'coding-v1-bigo-bsearch', rounds: 1, failed_rounds: 0, mean_total_ms: 1468, mean_ttfb_ms: 472, mean_tokens_per_sec: 77.6, task_pass: [1, 1], task_pass_rate: 1.0 },
        { id: 'coding-v1-rust-mut', rounds: 1, failed_rounds: 0, mean_total_ms: 1372, mean_ttfb_ms: 456, mean_tokens_per_sec: 74.7, task_pass: [1, 1], task_pass_rate: 1.0 },
      ],
    },
  ],
};

export const SHOWCASE_PREVIEWS: LanePreviews[] = [
  {
    provider: 'groq',
    model: 'llama-3.3-70b-versatile',
    rounds: [
      {
        round: 1,
        prompt_id: 'coding-v1-sql-cte',
        ttfb_ms: 142,
        total_ms: 368,
        stutters: 0,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 0.96,
        judge_reason: 'Valid PostgreSQL CTE selecting active user ids and exact count(*).',
        text: 'WITH active_users AS (\n  SELECT id FROM users WHERE active = true\n)\nSELECT count(*) FROM active_users;',
      },
      {
        round: 2,
        prompt_id: 'coding-v1-http-429',
        ttfb_ms: 132,
        total_ms: 284,
        stutters: 0,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 1.0,
        judge_reason: 'Exact numeric status code match.',
        text: '429',
      },
      {
        round: 3,
        prompt_id: 'coding-v1-bigo-bsearch',
        ttfb_ms: 140,
        total_ms: 308,
        stutters: 0,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 1.0,
        judge_reason: 'Concise Big-O notation.',
        text: 'O(log n)',
      },
      {
        round: 4,
        prompt_id: 'coding-v1-rust-mut',
        ttfb_ms: 138,
        total_ms: 289,
        stutters: 0,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 1.0,
        judge_reason: 'Exact Rust mutability keyword.',
        text: 'mut',
      },
    ],
  },
  {
    provider: 'anthropic',
    model: 'claude-haiku-4-5',
    rounds: [
      {
        round: 1,
        prompt_id: 'coding-v1-sql-cte',
        ttfb_ms: 396,
        total_ms: 742,
        stutters: 0,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 0.99,
        judge_reason: 'Clean CTE with zero extraneous prose or markdown fences.',
        text: 'WITH active_users AS (\n  SELECT id\n  FROM users\n  WHERE active = true\n)\nSELECT count(*)\nFROM active_users;',
      },
      {
        round: 2,
        prompt_id: 'coding-v1-http-429',
        ttfb_ms: 324,
        total_ms: 618,
        stutters: 0,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 1.0,
        judge_reason: 'Exact numeric status code match.',
        text: '429',
      },
      {
        round: 3,
        prompt_id: 'coding-v1-bigo-bsearch',
        ttfb_ms: 336,
        total_ms: 651,
        stutters: 0,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 1.0,
        judge_reason: 'Exact complexity notation.',
        text: 'O(log n)',
      },
      {
        round: 4,
        prompt_id: 'coding-v1-rust-mut',
        ttfb_ms: 312,
        total_ms: 624,
        stutters: 0,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 1.0,
        judge_reason: 'Exact keyword.',
        text: 'mut',
      },
    ],
  },
  {
    provider: 'openai',
    model: 'gpt-4.1-mini',
    rounds: [
      {
        round: 1,
        prompt_id: 'coding-v1-sql-cte',
        ttfb_ms: 344,
        total_ms: 882,
        stutters: 1,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 0.97,
        judge_reason: 'Correct PostgreSQL CTE; 1 minor inter-token stutter (>250ms).',
        text: 'WITH active_users AS (SELECT id FROM users WHERE active = true) SELECT count(*) FROM active_users;',
      },
      {
        round: 2,
        prompt_id: 'coding-v1-http-429',
        ttfb_ms: 274,
        total_ms: 746,
        stutters: 0,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 1.0,
        judge_reason: 'Exact match.',
        text: '429',
      },
      {
        round: 3,
        prompt_id: 'coding-v1-bigo-bsearch',
        ttfb_ms: 282,
        total_ms: 778,
        stutters: 0,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 1.0,
        judge_reason: 'Exact match.',
        text: 'O(log n)',
      },
      {
        round: 4,
        prompt_id: 'coding-v1-rust-mut',
        ttfb_ms: 252,
        total_ms: 731,
        stutters: 0,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 1.0,
        judge_reason: 'Exact match.',
        text: 'mut',
      },
    ],
  },
  {
    provider: 'deepseek',
    model: 'deepseek-reasoner',
    rounds: [
      {
        round: 1,
        prompt_id: 'coding-v1-sql-cte',
        ttfb_ms: 562,
        total_ms: 1740,
        stutters: 2,
        task_ok: false,
        tool_name: null,
        tool_args: null,
        judge_pass: false,
        judge_score: 0.35,
        judge_reason: 'Wrapped SQL inside markdown code fence and omitted CTE name active_users.',
        text: '```sql\nSELECT count(*) FROM users WHERE active = true;\n```',
      },
      {
        round: 2,
        prompt_id: 'coding-v1-http-429',
        ttfb_ms: 454,
        total_ms: 1388,
        stutters: 0,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 1.0,
        judge_reason: 'Exact status code after hidden reasoning.',
        text: '429',
      },
      {
        round: 3,
        prompt_id: 'coding-v1-bigo-bsearch',
        ttfb_ms: 472,
        total_ms: 1468,
        stutters: 0,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 1.0,
        judge_reason: 'Exact notation.',
        text: 'O(log n)',
      },
      {
        round: 4,
        prompt_id: 'coding-v1-rust-mut',
        ttfb_ms: 456,
        total_ms: 1372,
        stutters: 0,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 1.0,
        judge_reason: 'Exact keyword.',
        text: 'mut',
      },
    ],
  },
];

/** Synthetic prior baseline with a deliberate latency regression on `openai` for 1-click Regression Diff preview. */
export const SHOWCASE_BASELINE: RaceReport = {
  ...SHOWCASE_REPORT,
  providers: SHOWCASE_REPORT.providers.map((p) => {
    if (p.provider === 'openai') {
      return {
        ...p,
        mean_ttfb_ms: 210.0,
        mean_total_ms: 615.0,
        p95_total_ms: 690.0,
        goodput_tokens_per_sec: 142.0,
      };
    }
    if (p.provider === 'deepseek') {
      return {
        ...p,
        task_pass: [4, 4],
        task_pass_rate: 1.0,
      };
    }
    return { ...p };
  }),
};

/**
 * Animates a realistic 2.2s multi-lane F1 telemetry race before emitting the
 * full showcase report so first-time users immediately feel live streaming.
 */
export function runShowcaseSimulation(
  onTick: (lanes: LaneLiveState[]) => void,
  onComplete: (envelope: RaceCompleteEnvelope) => void,
): () => void {
  const configs = [
    {
      provider: 'groq',
      model: 'llama-3.3-70b-versatile',
      ttfbMs: 138,
      totalMs: 680,
      peakTps: 278,
      sampleText: 'WITH active_users AS (\n  SELECT id FROM users WHERE active = true\n)\nSELECT count(*) FROM active_users;',
    },
    {
      provider: 'anthropic',
      model: 'claude-haiku-4-5',
      ttfbMs: 342,
      totalMs: 1220,
      peakTps: 150,
      sampleText: 'WITH active_users AS (\n  SELECT id\n  FROM users\n  WHERE active = true\n)\nSELECT count(*)\nFROM active_users;',
    },
    {
      provider: 'openai',
      model: 'gpt-4.1-mini',
      ttfbMs: 288,
      totalMs: 1460,
      peakTps: 112,
      sampleText: 'WITH active_users AS (SELECT id FROM users WHERE active = true) SELECT count(*) FROM active_users;',
    },
    {
      provider: 'deepseek',
      model: 'deepseek-reasoner',
      ttfbMs: 486,
      totalMs: 1920,
      peakTps: 77,
      sampleText: '```sql\nSELECT count(*) FROM users WHERE active = true;\n```',
    },
  ];

  const start = performance.now();
  const histories = configs.map(() => [] as number[]);
  let stopped = false;

  const timer = window.setInterval(() => {
    if (stopped) return;
    const elapsed = performance.now() - start;
    let allDone = true;

    const lanes: LaneLiveState[] = configs.map((cfg, idx) => {
      const done = elapsed >= cfg.totalMs;
      if (!done) allDone = false;
      const clamped = Math.min(elapsed, cfg.totalMs);
      const started = clamped >= cfg.ttfbMs;
      const genRatio = started
        ? Math.min(1, (clamped - cfg.ttfbMs) / Math.max(1, cfg.totalMs - cfg.ttfbMs))
        : 0;
      const jitter = 0.92 + Math.sin(elapsed / 95 + idx * 1.7) * 0.08;
      const curTps = started ? cfg.peakTps * (0.7 + 0.3 * genRatio) * jitter : 0;
      if (started) {
        histories[idx].push(Number(curTps.toFixed(1)));
        if (histories[idx].length > 28) histories[idx].shift();
      }
      const previewLen = Math.floor(genRatio * cfg.sampleText.length);
      return {
        provider: cfg.provider,
        model: cfg.model,
        tokens: Math.round(genRatio * 34),
        elapsed_ms: clamped,
        ttfb_ms: started ? cfg.ttfbMs : null,
        server_ms: null,
        live_tps: curTps,
        rounds_done: done ? 4 : Math.min(3, Math.floor(genRatio * 4)),
        expected_rounds: 4,
        finished: done,
        error: null,
        ratelimit: null,
        preview: cfg.sampleText.slice(0, previewLen),
        tps_history: [...histories[idx]],
      };
    });

    onTick(lanes);

    if (allDone) {
      window.clearInterval(timer);
      onComplete({
        id: 'showcase',
        status: 'complete',
        created_unix: Math.floor(Date.now() / 1000),
        report: SHOWCASE_REPORT,
        previews: SHOWCASE_PREVIEWS,
      });
    }
  }, 60);

  return () => {
    stopped = true;
    window.clearInterval(timer);
  };
}
