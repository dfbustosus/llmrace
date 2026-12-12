export interface ProviderMeta {
  id: string;
  display_name: string;
  default_model: string;
  wire: string;
  available: boolean;
  opt_in: boolean;
  experimental: boolean;
  custom: boolean;
  local: boolean;
  local_running: boolean;
  api_key_env: string | null;
}

export interface PresetMeta {
  id: string;
  version: number;
  prompt_count: number;
  description: string;
}

export interface StudioMeta {
  version: string;
  hardware: string;
  storage: string;
  default_prompt: string;
  providers: ProviderMeta[];
  presets: PresetMeta[];
  config_warning: string | null;
  limits: {
    max_providers: number;
    max_runs: number;
    max_warmup: number;
    max_concurrency: number;
    max_tokens: number;
    max_thinking_budget: number;
    max_total_calls: number;
  };
}

export interface LaneSelection {
  id: string;
  provider: string;
  model: string;
}

export interface Weights {
  ttfb: number;
  tps: number;
  p95: number;
  task: number;
  cost: number;
  cost_per_pass: number;
}

export interface SloPolicyInput {
  max_ttfb_p95_ms?: number;
  max_total_p95_ms?: number;
  min_goodput_tps?: number;
  max_error_rate?: number;
  min_task_pass_rate?: number;
  max_cost_per_pass_usd?: number;
}

export interface StartRacePayload {
  providers: Array<{ provider: string; model?: string }>;
  preset?: string;
  prompt?: string;
  system?: string;
  runs: number;
  warmup: number;
  warmup_mode: 'same-prompt' | 'probe';
  concurrency: number;
  max_tokens: number;
  timeout_secs?: number;
  retries?: number;
  reproducible: boolean;
  reasoning_effort?: string;
  thinking_budget?: number;
  prompt_cache?: string;
  slo?: SloPolicyInput;
  judge?: string;
  rubric?: string;
  record: boolean;
}

export interface LaneLiveState {
  provider: string;
  model: string;
  tokens: number;
  elapsed_ms: number;
  ttfb_ms: number | null;
  server_ms: number | null;
  live_tps: number;
  rounds_done: number;
  expected_rounds: number;
  finished: boolean;
  error: string | null;
  ratelimit: string | null;
  preview: string;
  tps_history?: number[];
}

export interface SignificanceInfo {
  a: string;
  b: string;
  delta_ms: number;
  p_value: number;
  significant: boolean;
}

export interface SloBreach {
  provider: string;
  model: string;
  metric: string;
  threshold: number;
  observed: number | null;
  detail: string;
}

export interface PromptMetric {
  id: string;
  rounds: number;
  failed_rounds: number;
  mean_total_ms: number;
  mean_ttfb_ms: number;
  mean_tokens_per_sec: number;
  task_pass?: [number, number] | null;
  task_pass_rate?: number | null;
}

export interface RunMetric {
  prompt_id?: string;
  total_ms: number;
  ttfb_ms: number;
  tokens: number;
  visible_tokens?: number;
  reasoning_tokens?: number | null;
  stutters?: number;
  task_ok?: boolean | null;
  tool_name?: string | null;
  tool_args?: string;
  judge_pass?: boolean | null;
  judge_score?: number | null;
  judge_reason?: string | null;
}

export interface ProviderReport {
  provider: string;
  model: string;
  variant?: string | null;
  successful?: boolean;
  error?: string | null;
  concurrency?: number;
  measured_rounds?: number | null;
  measured_requests?: number | null;
  failed_requests?: number | null;
  mean_total_ms?: number | null;
  ci95_total_ms?: [number, number] | null;
  p50_total_ms?: number | null;
  p95_total_ms?: number | null;
  request_total_p99_ms?: number | null;
  mean_ttfb_ms?: number | null;
  ttfb_p50_ms?: number | null;
  ttfb_p95_ms?: number | null;
  cold_ttfb_ms?: number | null;
  warm_ttfb_ms?: number | null;
  itl_p95_ms?: number | null;
  mean_tokens_per_sec?: number | null;
  goodput_tokens_per_sec?: number | null;
  cost_per_run_usd?: number | null;
  cost_per_pass_usd?: number | null;
  cache_hit_rate?: number | null;
  cache_savings_usd?: number | null;
  reasoning_tokens?: number | null;
  thinking_ms_estimate?: number | null;
  task_pass?: [number, number] | null;
  task_pass_rate?: number | null;
  tool_selection_rate?: number | null;
  judge_pass_rate?: number | null;
  judge_score?: number | null;
  failure_rate?: number | null;
  stutters?: number | null;
  failures?: unknown[];
  runs?: RunMetric[];
  prompts?: PromptMetric[];
}

export interface RaceReport {
  tool?: string;
  version?: string;
  prompt?: string;
  runs?: number;
  max_tokens?: number;
  request_sha256?: string;
  experiment_sha256?: string;
  verdict?: string;
  significance?: SignificanceInfo | null;
  slo_breaches?: SloBreach[] | null;
  workload?: string[];
  providers: ProviderReport[];
}

export interface RoundPreview {
  round: number;
  prompt_id: string;
  ttfb_ms: number;
  total_ms: number;
  stutters: number;
  task_ok: boolean | null;
  tool_name: string | null;
  tool_args: string | null;
  judge_pass: boolean | null;
  judge_score: number | null;
  judge_reason: string | null;
  text: string | null;
}

export interface LanePreviews {
  provider: string;
  model: string;
  rounds: RoundPreview[];
}

export interface RaceCompleteEnvelope {
  id: string;
  status: string;
  created_unix: number;
  report: RaceReport;
  previews: LanePreviews[];
  record_warning?: string;
}

export interface HistoryRecord {
  timestamp_unix: number;
  provider: string;
  model: string;
  variant?: string | null;
  concurrency: number;
  mean_total_ms: number;
  p95_total_ms: number;
  mean_ttfb_ms: number;
  mean_tokens_per_sec: number;
  goodput_tokens_per_sec?: number | null;
  cost_per_run_usd?: number | null;
  task_pass_rate?: number | null;
  failure_rate?: number | null;
}

export interface HistoryProfile {
  provider: string;
  model: string;
  races: number;
  median_latency_ms: number;
  median_ttfb_ms: number;
  median_tokens_per_sec: number;
  median_goodput: number | null;
  latency_cv: number;
  cost_per_run_usd: number | null;
  median_failure_rate: number | null;
  median_task_pass: number | null;
}

export interface HistoryResponse {
  storage: string;
  total_count: number;
  records: HistoryRecord[];
  profiles: HistoryProfile[];
  litellm_yaml: string;
}

export type ActiveTab = 'workbench' | 'compare' | 'history';
