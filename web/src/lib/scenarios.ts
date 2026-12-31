import type {
  HistoryResponse,
  LaneLiveState,
  LanePreviews,
  RaceCompleteEnvelope,
  RaceReport,
} from '../types';
import { finiteNum, laneGoodput, laneSuccessful } from './scoring';
import { SHOWCASE_PREVIEWS, SHOWCASE_REPORT } from './showcase';

export type ShowcaseScenarioId = 'coding' | 'reasoning' | 'local-apple-silicon';

export interface ShowcaseScenario {
  id: ShowcaseScenarioId;
  shortLabel: string;
  title: string;
  tagline: string;
  hardwareTag: string;
  presetId: string;
  report: RaceReport;
  previews: LanePreviews[];
}

const REASONING_REPORT: RaceReport = {
  tool: 'llmrace',
  version: '1.62.0',
  prompt: 'preset:reasoning',
  runs: 4,
  max_tokens: 1024,
  request_sha256: '7e91f2a4b80c5d3190f442a1e6c8832b7a90e5d1f3a6b2c8e4d1f902a7c4e1b0',
  verdict:
    'Verdict: gemini leads on goodput — 146.8 tok/s, 1,180 ms mean (642 ms thinking est.), 4/4 passed — 2.1x faster than anthropic in mean latency; significant (p=0.004).',
  significance: {
    a: 'gemini',
    b: 'openai',
    delta_ms: -760.0,
    p_value: 0.0042,
    significant: true,
  },
  slo_breaches: [],
  workload: [
    'reasoning-v1-knights',
    'reasoning-v1-bayes',
    'reasoning-v1-comb',
    'reasoning-v1-invariant',
  ],
  providers: [
    {
      provider: 'gemini',
      model: 'gemini-2.5-flash',
      successful: true,
      concurrency: 1,
      mean_total_ms: 1180.0,
      ci95_total_ms: [1082.0, 1278.0],
      p50_total_ms: 1164.0,
      p95_total_ms: 1340.0,
      request_total_p99_ms: 1385.0,
      mean_ttfb_ms: 294.0,
      ttfb_p50_ms: 288.0,
      ttfb_p95_ms: 342.0,
      itl_p95_ms: 12.1,
      mean_tokens_per_sec: 146.8,
      goodput_tokens_per_sec: 146.8,
      cost_per_run_usd: 0.00018,
      cost_per_pass_usd: 0.00018,
      cache_hit_rate: 0.68,
      reasoning_tokens: 248,
      thinking_ms_estimate: 642.0,
      task_pass: [4, 4],
      task_pass_rate: 1.0,
      judge_pass_rate: 1.0,
      judge_score: 0.96,
      failure_rate: 0.0,
      stutters: 0,
      failures: [],
    },
    {
      provider: 'openai',
      model: 'o3-mini',
      successful: true,
      concurrency: 1,
      mean_total_ms: 1940.0,
      ci95_total_ms: [1790.0, 2090.0],
      p50_total_ms: 1915.0,
      p95_total_ms: 2210.0,
      request_total_p99_ms: 2280.0,
      mean_ttfb_ms: 412.0,
      ttfb_p50_ms: 398.0,
      ttfb_p95_ms: 478.0,
      itl_p95_ms: 18.4,
      mean_tokens_per_sec: 112.4,
      goodput_tokens_per_sec: 112.4,
      cost_per_run_usd: 0.00142,
      cost_per_pass_usd: 0.00142,
      cache_hit_rate: 0.54,
      reasoning_tokens: 512,
      thinking_ms_estimate: 1184.0,
      task_pass: [4, 4],
      task_pass_rate: 1.0,
      judge_pass_rate: 1.0,
      judge_score: 0.99,
      failure_rate: 0.0,
      stutters: 1,
      failures: [],
    },
    {
      provider: 'anthropic',
      model: 'claude-sonnet-4',
      successful: true,
      concurrency: 1,
      mean_total_ms: 2460.0,
      ci95_total_ms: [2280.0, 2640.0],
      p50_total_ms: 2410.0,
      p95_total_ms: 2790.0,
      request_total_p99_ms: 2890.0,
      mean_ttfb_ms: 520.0,
      ttfb_p50_ms: 505.0,
      ttfb_p95_ms: 598.0,
      itl_p95_ms: 21.0,
      mean_tokens_per_sec: 84.6,
      goodput_tokens_per_sec: 84.6,
      cost_per_run_usd: 0.00385,
      cost_per_pass_usd: 0.00385,
      cache_hit_rate: 0.76,
      reasoning_tokens: 618,
      thinking_ms_estimate: 1420.0,
      task_pass: [4, 4],
      task_pass_rate: 1.0,
      judge_pass_rate: 1.0,
      judge_score: 0.99,
      failure_rate: 0.0,
      stutters: 0,
      failures: [],
    },
    {
      provider: 'deepseek',
      model: 'deepseek-reasoner',
      successful: true,
      concurrency: 1,
      mean_total_ms: 3310.0,
      ci95_total_ms: [3020.0, 3600.0],
      p50_total_ms: 3250.0,
      p95_total_ms: 3780.0,
      request_total_p99_ms: 3920.0,
      mean_ttfb_ms: 684.0,
      ttfb_p50_ms: 660.0,
      ttfb_p95_ms: 790.0,
      itl_p95_ms: 29.5,
      mean_tokens_per_sec: 61.2,
      goodput_tokens_per_sec: 61.2,
      cost_per_run_usd: 0.00052,
      cost_per_pass_usd: 0.000693,
      cache_hit_rate: 0.62,
      reasoning_tokens: 840,
      thinking_ms_estimate: 2140.0,
      task_pass: [3, 4],
      task_pass_rate: 0.75,
      judge_pass_rate: 0.75,
      judge_score: 0.86,
      failure_rate: 0.0,
      stutters: 2,
      failures: [],
    },
  ],
};

const REASONING_PREVIEWS: LanePreviews[] = [
  {
    provider: 'gemini',
    model: 'gemini-2.5-flash',
    rounds: [
      {
        round: 1,
        prompt_id: 'reasoning-v1-knights',
        ttfb_ms: 288,
        total_ms: 1140,
        stutters: 0,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 0.96,
        judge_reason: 'Correctly identified A as knave and B as knight in minimal output tokens.',
        text: 'A is a knave, B is a knight.',
      },
      {
        round: 2,
        prompt_id: 'reasoning-v1-bayes',
        ttfb_ms: 302,
        total_ms: 1210,
        stutters: 0,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 0.97,
        judge_reason: 'Exact posterior probability 16.5% (99 / 599).',
        text: '16.5% (99/599)',
      },
    ],
  },
  {
    provider: 'openai',
    model: 'o3-mini',
    rounds: [
      {
        round: 1,
        prompt_id: 'reasoning-v1-knights',
        ttfb_ms: 404,
        total_ms: 1890,
        stutters: 0,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 0.99,
        judge_reason: 'Exact logical deduction.',
        text: 'A is a knave, B is a knight.',
      },
      {
        round: 2,
        prompt_id: 'reasoning-v1-bayes',
        ttfb_ms: 420,
        total_ms: 1990,
        stutters: 1,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 0.99,
        judge_reason: 'Exact Bayesian posterior with clean fraction.',
        text: '99/599 ≈ 16.53%',
      },
    ],
  },
  {
    provider: 'anthropic',
    model: 'claude-sonnet-4',
    rounds: [
      {
        round: 1,
        prompt_id: 'reasoning-v1-knights',
        ttfb_ms: 512,
        total_ms: 2390,
        stutters: 0,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 0.99,
        judge_reason: 'Crisp exact answer.',
        text: 'A is a knave, B is a knight.',
      },
      {
        round: 2,
        prompt_id: 'reasoning-v1-bayes',
        ttfb_ms: 528,
        total_ms: 2530,
        stutters: 0,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 0.99,
        judge_reason: 'Exact posterior probability.',
        text: '16.53% (99/599)',
      },
    ],
  },
  {
    provider: 'deepseek',
    model: 'deepseek-reasoner',
    rounds: [
      {
        round: 1,
        prompt_id: 'reasoning-v1-knights',
        ttfb_ms: 660,
        total_ms: 3180,
        stutters: 1,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 0.95,
        judge_reason: 'Correct deduction after extended thinking trace.',
        text: 'A is a knave and B is a knight.',
      },
      {
        round: 2,
        prompt_id: 'reasoning-v1-bayes',
        ttfb_ms: 710,
        total_ms: 3440,
        stutters: 1,
        task_ok: false,
        tool_name: null,
        tool_args: null,
        judge_pass: false,
        judge_score: 0.42,
        judge_reason: 'Dropped base-rate prior denominator and reported 50%.',
        text: 'Approximately 50%.',
      },
    ],
  },
];

const LOCAL_APPLE_SILICON_REPORT: RaceReport = {
  tool: 'llmrace',
  version: '1.62.0',
  prompt: 'preset:coding',
  runs: 5,
  max_tokens: 256,
  request_sha256: 'c48e1a9d7f204b1288a901e34b72e110c66e904d2f0e3a81e7b31a928f14c0ab',
  verdict:
    'Verdict: mlx leads on goodput — 68.4 tok/s, 612 ms mean, TTFT 84 ms, 4/4 passed ($0.00 local) — 1.37x faster than ollama on Apple M4 Max (p=0.001).',
  significance: {
    a: 'mlx',
    b: 'llamacpp',
    delta_ms: -154.0,
    p_value: 0.0014,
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
      provider: 'mlx',
      model: 'Qwen2.5-Coder-32B-Instruct-4bit',
      successful: true,
      concurrency: 1,
      mean_total_ms: 612.0,
      ci95_total_ms: [586.0, 638.0],
      p50_total_ms: 608.0,
      p95_total_ms: 658.0,
      request_total_p99_ms: 672.0,
      mean_ttfb_ms: 84.0,
      ttfb_p50_ms: 81.0,
      ttfb_p95_ms: 96.0,
      cold_ttfb_ms: 112.0,
      warm_ttfb_ms: 74.0,
      itl_p95_ms: 15.2,
      mean_tokens_per_sec: 68.4,
      goodput_tokens_per_sec: 68.4,
      cost_per_run_usd: 0.0,
      cost_per_pass_usd: 0.0,
      cache_hit_rate: 0.85,
      reasoning_tokens: 0,
      thinking_ms_estimate: null,
      task_pass: [4, 4],
      task_pass_rate: 1.0,
      judge_pass_rate: 1.0,
      judge_score: 0.98,
      failure_rate: 0.0,
      stutters: 0,
      failures: [],
    },
    {
      provider: 'llamacpp',
      model: 'Qwen2.5-Coder-32B-Q4_K_M',
      successful: true,
      concurrency: 1,
      mean_total_ms: 766.0,
      ci95_total_ms: [734.0, 798.0],
      p50_total_ms: 760.0,
      p95_total_ms: 824.0,
      request_total_p99_ms: 845.0,
      mean_ttfb_ms: 118.0,
      ttfb_p50_ms: 114.0,
      ttfb_p95_ms: 136.0,
      cold_ttfb_ms: 162.0,
      warm_ttfb_ms: 102.0,
      itl_p95_ms: 19.1,
      mean_tokens_per_sec: 54.2,
      goodput_tokens_per_sec: 54.2,
      cost_per_run_usd: 0.0,
      cost_per_pass_usd: 0.0,
      cache_hit_rate: 0.80,
      reasoning_tokens: 0,
      thinking_ms_estimate: null,
      task_pass: [4, 4],
      task_pass_rate: 1.0,
      judge_pass_rate: 1.0,
      judge_score: 0.97,
      failure_rate: 0.0,
      stutters: 0,
      failures: [],
    },
    {
      provider: 'ollama',
      model: 'qwen2.5-coder:32b',
      successful: true,
      concurrency: 1,
      mean_total_ms: 842.0,
      ci95_total_ms: [804.0, 880.0],
      p50_total_ms: 836.0,
      p95_total_ms: 912.0,
      request_total_p99_ms: 940.0,
      mean_ttfb_ms: 146.0,
      ttfb_p50_ms: 140.0,
      ttfb_p95_ms: 174.0,
      cold_ttfb_ms: 214.0,
      warm_ttfb_ms: 128.0,
      itl_p95_ms: 21.8,
      mean_tokens_per_sec: 49.8,
      goodput_tokens_per_sec: 49.8,
      cost_per_run_usd: 0.0,
      cost_per_pass_usd: 0.0,
      cache_hit_rate: 0.74,
      reasoning_tokens: 0,
      thinking_ms_estimate: null,
      task_pass: [4, 4],
      task_pass_rate: 1.0,
      judge_pass_rate: 1.0,
      judge_score: 0.97,
      failure_rate: 0.0,
      stutters: 1,
      failures: [],
    },
    {
      provider: 'lmstudio',
      model: 'qwen2.5-coder-32b-instruct',
      successful: true,
      concurrency: 1,
      mean_total_ms: 914.0,
      ci95_total_ms: [868.0, 960.0],
      p50_total_ms: 905.0,
      p95_total_ms: 992.0,
      request_total_p99_ms: 1025.0,
      mean_ttfb_ms: 168.0,
      ttfb_p50_ms: 162.0,
      ttfb_p95_ms: 198.0,
      itl_p95_ms: 24.4,
      mean_tokens_per_sec: 46.1,
      goodput_tokens_per_sec: 46.1,
      cost_per_run_usd: 0.0,
      cost_per_pass_usd: 0.0,
      cache_hit_rate: 0.62,
      reasoning_tokens: 0,
      thinking_ms_estimate: null,
      task_pass: [4, 4],
      task_pass_rate: 1.0,
      judge_pass_rate: 1.0,
      judge_score: 0.96,
      failure_rate: 0.0,
      stutters: 1,
      failures: [],
    },
  ],
};

const LOCAL_APPLE_SILICON_PREVIEWS: LanePreviews[] = [
  {
    provider: 'mlx',
    model: 'Qwen2.5-Coder-32B-Instruct-4bit',
    rounds: [
      {
        round: 1,
        prompt_id: 'coding-v1-sql-cte',
        ttfb_ms: 82,
        total_ms: 604,
        stutters: 0,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 0.98,
        judge_reason: 'Clean PostgreSQL CTE running 100% locally on Apple Metal unified memory.',
        text: 'WITH active_users AS (\n  SELECT id FROM users WHERE active = true\n)\nSELECT count(*) FROM active_users;',
      },
    ],
  },
  {
    provider: 'llamacpp',
    model: 'Qwen2.5-Coder-32B-Q4_K_M',
    rounds: [
      {
        round: 1,
        prompt_id: 'coding-v1-sql-cte',
        ttfb_ms: 114,
        total_ms: 758,
        stutters: 0,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 0.97,
        judge_reason: 'Valid SQL CTE with zero stutters.',
        text: 'WITH active_users AS (\n  SELECT id FROM users WHERE active = true\n)\nSELECT count(*) FROM active_users;',
      },
    ],
  },
  {
    provider: 'ollama',
    model: 'qwen2.5-coder:32b',
    rounds: [
      {
        round: 1,
        prompt_id: 'coding-v1-sql-cte',
        ttfb_ms: 142,
        total_ms: 836,
        stutters: 1,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 0.97,
        judge_reason: 'Valid SQL CTE; minor KV-cache warm-up delay on round 1.',
        text: 'WITH active_users AS (\n  SELECT id FROM users WHERE active = true\n)\nSELECT count(*) FROM active_users;',
      },
    ],
  },
  {
    provider: 'lmstudio',
    model: 'qwen2.5-coder-32b-instruct',
    rounds: [
      {
        round: 1,
        prompt_id: 'coding-v1-sql-cte',
        ttfb_ms: 164,
        total_ms: 908,
        stutters: 1,
        task_ok: true,
        tool_name: null,
        tool_args: null,
        judge_pass: true,
        judge_score: 0.96,
        judge_reason: 'Valid SQL CTE.',
        text: 'WITH active_users AS (SELECT id FROM users WHERE active = true) SELECT count(*) FROM active_users;',
      },
    ],
  },
];

export const SHOWCASE_SCENARIOS: Record<ShowcaseScenarioId, ShowcaseScenario> = {
  coding: {
    id: 'coding',
    shortLabel: 'Coding',
    title: 'Frontier Coding Shootout',
    tagline: 'Groq vs Anthropic vs OpenAI vs DeepSeek on $/pass & SQL/Rust grading',
    hardwareTag: 'Simulated example · 4-model cloud',
    presetId: 'coding',
    report: SHOWCASE_REPORT,
    previews: SHOWCASE_PREVIEWS,
  },
  reasoning: {
    id: 'reasoning',
    shortLabel: 'Reasoning',
    title: 'Reasoning & Thinking Split',
    tagline: 'Hidden thinking-token latency vs visible decode across o3-mini, Sonnet, Gemini & DeepSeek',
    hardwareTag: 'Simulated example · reasoning',
    presetId: 'reasoning',
    report: REASONING_REPORT,
    previews: REASONING_PREVIEWS,
  },
  'local-apple-silicon': {
    id: 'local-apple-silicon',
    shortLabel: 'Apple Silicon',
    title: 'Local MLX vs Ollama vs llama.cpp',
    tagline: 'Zero-cost local Qwen2.5-Coder-32B shootout on Apple M4 Max · 64GB',
    hardwareTag: 'Simulated example · Apple M4 Max',
    presetId: 'coding',
    report: LOCAL_APPLE_SILICON_REPORT,
    previews: LOCAL_APPLE_SILICON_PREVIEWS,
  },
};

export const SHOWCASE_SCENARIO_LIST: ShowcaseScenario[] = [
  SHOWCASE_SCENARIOS.coding,
  SHOWCASE_SCENARIOS.reasoning,
  SHOWCASE_SCENARIOS['local-apple-silicon'],
];

export function isScenarioId(raw: string): raw is ShowcaseScenarioId {
  return raw === 'coding' || raw === 'reasoning' || raw === 'local-apple-silicon';
}

/** Realistic 7-day sample history + LiteLLM router YAML for the standalone Browser Playground. */
export const SHOWCASE_HISTORY: HistoryResponse = {
  storage: 'sample',
  total_count: 12,
  records: [
    { timestamp_unix: 1765000000, provider: 'groq', model: 'llama-3.3-70b-versatile', concurrency: 1, mean_total_ms: 326, mean_ttfb_ms: 144, p95_total_ms: 382, mean_tokens_per_sec: 268.4, goodput_tokens_per_sec: 268.4, cost_per_run_usd: 0.000084, task_pass_rate: 1.0, failure_rate: 0 },
    { timestamp_unix: 1765000000, provider: 'anthropic', model: 'claude-haiku-4-5', concurrency: 1, mean_total_ms: 682, mean_ttfb_ms: 356, p95_total_ms: 760, mean_tokens_per_sec: 144.2, goodput_tokens_per_sec: 144.2, cost_per_run_usd: 0.000245, task_pass_rate: 1.0, failure_rate: 0 },
    { timestamp_unix: 1765000000, provider: 'openai', model: 'gpt-4.1-mini', concurrency: 1, mean_total_ms: 634, mean_ttfb_ms: 224, p95_total_ms: 712, mean_tokens_per_sec: 136.0, goodput_tokens_per_sec: 136.0, cost_per_run_usd: 0.000112, task_pass_rate: 1.0, failure_rate: 0 },
    { timestamp_unix: 1765172800, provider: 'groq', model: 'llama-3.3-70b-versatile', concurrency: 1, mean_total_ms: 320, mean_ttfb_ms: 140, p95_total_ms: 374, mean_tokens_per_sec: 271.2, goodput_tokens_per_sec: 271.2, cost_per_run_usd: 0.000084, task_pass_rate: 1.0, failure_rate: 0 },
    { timestamp_unix: 1765172800, provider: 'anthropic', model: 'claude-haiku-4-5', concurrency: 1, mean_total_ms: 672, mean_ttfb_ms: 348, p95_total_ms: 750, mean_tokens_per_sec: 146.5, goodput_tokens_per_sec: 146.5, cost_per_run_usd: 0.000245, task_pass_rate: 1.0, failure_rate: 0 },
    { timestamp_unix: 1765172800, provider: 'openai', model: 'gpt-4.1-mini', concurrency: 1, mean_total_ms: 694, mean_ttfb_ms: 248, p95_total_ms: 778, mean_tokens_per_sec: 124.8, goodput_tokens_per_sec: 124.8, cost_per_run_usd: 0.000112, task_pass_rate: 1.0, failure_rate: 0 },
    { timestamp_unix: 1765345600, provider: 'groq', model: 'llama-3.3-70b-versatile', concurrency: 1, mean_total_ms: 316, mean_ttfb_ms: 139, p95_total_ms: 370, mean_tokens_per_sec: 273.0, goodput_tokens_per_sec: 273.0, cost_per_run_usd: 0.000084, task_pass_rate: 1.0, failure_rate: 0 },
    { timestamp_unix: 1765345600, provider: 'anthropic', model: 'claude-haiku-4-5', concurrency: 1, mean_total_ms: 664, mean_ttfb_ms: 344, p95_total_ms: 745, mean_tokens_per_sec: 147.8, goodput_tokens_per_sec: 147.8, cost_per_run_usd: 0.000245, task_pass_rate: 1.0, failure_rate: 0 },
    { timestamp_unix: 1765345600, provider: 'openai', model: 'gpt-4.1-mini', concurrency: 1, mean_total_ms: 756, mean_ttfb_ms: 276, p95_total_ms: 854, mean_tokens_per_sec: 114.2, goodput_tokens_per_sec: 114.2, cost_per_run_usd: 0.000112, task_pass_rate: 1.0, failure_rate: 0 },
    { timestamp_unix: 1765518400, provider: 'groq', model: 'llama-3.3-70b-versatile', concurrency: 1, mean_total_ms: 312, mean_ttfb_ms: 138, p95_total_ms: 368, mean_tokens_per_sec: 274.6, goodput_tokens_per_sec: 274.6, cost_per_run_usd: 0.000084, task_pass_rate: 1.0, failure_rate: 0 },
    { timestamp_unix: 1765518400, provider: 'anthropic', model: 'claude-haiku-4-5', concurrency: 1, mean_total_ms: 659, mean_ttfb_ms: 342, p95_total_ms: 742, mean_tokens_per_sec: 148.2, goodput_tokens_per_sec: 148.2, cost_per_run_usd: 0.000245, task_pass_rate: 1.0, failure_rate: 0 },
    { timestamp_unix: 1765518400, provider: 'openai', model: 'gpt-4.1-mini', concurrency: 1, mean_total_ms: 784, mean_ttfb_ms: 288, p95_total_ms: 882, mean_tokens_per_sec: 109.4, goodput_tokens_per_sec: 109.4, cost_per_run_usd: 0.000112, task_pass_rate: 1.0, failure_rate: 0 },
  ],
  profiles: [
    {
      provider: 'groq',
      model: 'llama-3.3-70b-versatile',
      races: 4,
      median_latency_ms: 318,
      median_ttfb_ms: 140,
      median_tokens_per_sec: 272.1,
      median_goodput: 272.1,
      latency_cv: 0.02,
      cost_per_run_usd: 0.000084,
      median_failure_rate: 0.0,
      median_task_pass: 1.0,
    },
    {
      provider: 'anthropic',
      model: 'claude-haiku-4-5',
      races: 4,
      median_latency_ms: 668,
      median_ttfb_ms: 346,
      median_tokens_per_sec: 147.1,
      median_goodput: 147.1,
      latency_cv: 0.02,
      cost_per_run_usd: 0.000245,
      median_failure_rate: 0.0,
      median_task_pass: 1.0,
    },
    {
      provider: 'openai',
      model: 'gpt-4.1-mini',
      races: 4,
      median_latency_ms: 725,
      median_ttfb_ms: 262,
      median_tokens_per_sec: 119.5,
      median_goodput: 119.5,
      latency_cv: 0.09,
      cost_per_run_usd: 0.000112,
      median_failure_rate: 0.0,
      median_task_pass: 1.0,
    },
  ],
  litellm_yaml: [
    '# Generated by llmrace --recommend --export litellm (zero raw secrets)',
    'model_list:',
    '  - model_name: production-primary',
    '    litellm_params:',
    '      model: groq/llama-3.3-70b-versatile',
    '      api_key: os.environ/GROQ_API_KEY',
    '  - model_name: production-fallback-1',
    '    litellm_params:',
    '      model: anthropic/claude-haiku-4-5',
    '      api_key: os.environ/ANTHROPIC_API_KEY',
    '  - model_name: production-fallback-2',
    '    litellm_params:',
    '      model: openai/gpt-4.1-mini',
    '      api_key: os.environ/OPENAI_API_KEY',
    'router_settings:',
    '  routing_strategy: latency-based-routing',
    '  fallbacks:',
    '    - production-primary: [production-fallback-1, production-fallback-2]',
    '',
  ].join('\n'),
};

/**
 * Materializes deterministic completed lane telemetry (dual-phase TTFT/decode
 * proportions and optional steady throughput sparklines) from a finished
 * RaceReport so Playground and `#share=v1.` views display the telemetry timing
 * tower on load without fabricating NaNs on untrusted inputs.
 */
/**
 * Track widths in percent for time to first token and generation.
 *
 * While lanes stream, the bar shows round progress. Once every lane is done,
 * pass the slowest lane's time so bar lengths compare latency across lanes.
 */
export function trackShares(
  lane: LaneLiveState,
  slowestMs: number | null,
): { ttfb: number; gen: number } {
  const elapsed = Math.max(0, finiteNum(lane.elapsed_ms) ?? 0);
  let width = 100;
  if (!lane.finished && !lane.error) {
    const rounds = ((lane.rounds_done || 0) / Math.max(1, lane.expected_rounds || 1)) * 78;
    width = Math.min(96, Math.max(6, rounds + Math.min(20, (lane.tokens || 0) / 4)));
  } else if (lane.finished && slowestMs !== null && slowestMs > 0 && elapsed > 0) {
    width = Math.min(100, Math.max(1, (elapsed / slowestMs) * 100));
  }
  const ttfbMs = Math.max(0, finiteNum(lane.ttfb_ms) ?? 0);
  const ttfb = elapsed > 0 ? Math.min(1, ttfbMs / elapsed) * width : 0;
  return { ttfb, gen: width - ttfb };
}

export function buildCompletedLiveLanes(
  report: RaceReport,
  options: { includeSparklines?: boolean } = {},
): LaneLiveState[] {
  const includeSparklines = options.includeSparklines ?? true;
  const rounds =
    Number.isSafeInteger(report.runs) && (report.runs ?? 0) > 0 ? (report.runs as number) : 4;
  return (report.providers || []).map((p, idx) => {
    const ok = laneSuccessful(p);
    const tps = ok ? Math.max(0, laneGoodput(p)) : 0;
    const rawTotal = finiteNum(p.mean_total_ms);
    const totalMs = ok && rawTotal !== null ? Math.max(0, rawTotal) : 0;
    const rawTtfb = finiteNum(p.mean_ttfb_ms);
    const ttfbMs = ok && rawTtfb !== null ? Math.max(0, rawTtfb) : null;
    const decodeSec = Math.max(0.05, (totalMs - (ttfbMs ?? 0)) / 1000);
    const tokens = ok && tps > 0 ? Math.max(12, Math.round(tps * decodeSec)) : 0;
    const sparkline =
      !includeSparklines || !ok || tps <= 0
        ? []
        : Array.from({ length: 16 }, (_, step) => {
            const ramp = step < 3 ? 0.72 + step * 0.1 : 1;
            const ripple = 0.96 + Math.sin(step * 0.9 + idx * 1.4) * 0.04;
            return Number((tps * ramp * ripple).toFixed(1));
          });
    return {
      provider: p.provider,
      model: p.model,
      tokens,
      elapsed_ms: totalMs,
      ttfb_ms: ttfbMs,
      server_ms: null,
      live_tps: tps,
      rounds_done: ok ? rounds : 0,
      expected_rounds: rounds,
      finished: ok,
      error: ok ? null : (typeof p.error === 'string' && p.error ? p.error : 'Failed'),
      ratelimit: null,
      preview: '',
      tps_history: sparkline,
    };
  });
}

/**
 * Animates a realistic ~2s multi-lane telemetry shootout for any curated scenario
 * so both local zero-key users and GitHub Pages Playground visitors see live bars.
 */
export function runScenarioSimulation(
  scenarioId: ShowcaseScenarioId,
  onTick: (lanes: LaneLiveState[]) => void,
  onComplete: (envelope: RaceCompleteEnvelope) => void,
): () => void {
  const scenario = SHOWCASE_SCENARIOS[scenarioId];
  const maxMean = Math.max(1, ...scenario.report.providers.map((p) => p.mean_total_ms ?? 500));

  const configs = scenario.report.providers.map((p, idx) => {
    const preview = scenario.previews[idx]?.rounds[0]?.text ?? 'Generating structured output...';
    const scaledTotal = Math.max(580, Math.min(1950, ((p.mean_total_ms ?? 800) / maxMean) * 1880));
    const ttfbRatio = (p.mean_ttfb_ms ?? 180) / Math.max(1, p.mean_total_ms ?? 800);
    return {
      provider: p.provider,
      model: p.model,
      ttfbMs: Math.round(Math.max(85, Math.min(540, scaledTotal * ttfbRatio))),
      totalMs: Math.round(scaledTotal),
      peakTps: p.goodput_tokens_per_sec ?? p.mean_tokens_per_sec ?? 60,
      sampleText: preview,
    };
  });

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
        id: `showcase-${scenario.id}`,
        status: 'complete',
        created_unix: Math.floor(Date.now() / 1000),
        report: scenario.report,
        previews: scenario.previews,
      });
    }
  }, 60);

  return () => {
    stopped = true;
    window.clearInterval(timer);
  };
}
