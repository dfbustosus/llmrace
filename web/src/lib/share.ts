import type { ProviderReport, RaceReport, Weights } from '../types';
import { MAX_MONTHLY_VOLUME } from './roi';
import { DEFAULT_WEIGHTS, finiteNum, laneSuccessful, stripControl } from './scoring';

export const SHARE_HASH_PREFIX = '#share=v1.';
export const MAX_SHARE_HASH_CHARS = 12_288;
export const MAX_SHARE_LANES = 16;
export const PUBLIC_PLAYGROUND_URL = 'https://dfbustosus.github.io/llmrace/studio/';

const BASE64URL_RE = /^[A-Za-z0-9_-]+$/;
const MAX_SAFE_METRIC = 1e15;

interface CompactSharePayload {
  v: 1;
  ver?: string;
  r?: number;
  mt?: number;
  sha?: string;
  tag?: string;
  vol?: number | null;
  w?: Weights;
  verd?: string;
  sig?: RaceReport['significance'];
  lanes: ProviderReport[];
}

export interface DecodedShareState {
  report: RaceReport;
  weights: Weights;
  hardwareTag: string;
  monthlyVolume: number | null;
}

function bytesToBase64Url(bytes: Uint8Array): string {
  let binary = '';
  for (let i = 0; i < bytes.length; i += 1) {
    binary += String.fromCharCode(bytes[i]);
  }
  return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/g, '');
}

function base64UrlToBytes(input: string): Uint8Array | null {
  if (!input || !BASE64URL_RE.test(input)) return null;
  const padded = input.replace(/-/g, '+').replace(/_/g, '/');
  const padLen = (4 - (padded.length % 4)) % 4;
  try {
    const binary = atob(padded + '='.repeat(padLen));
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i += 1) {
      bytes[i] = binary.charCodeAt(i);
    }
    return bytes;
  } catch {
    return null;
  }
}

const NONNEG_METRIC_FIELDS: ReadonlyArray<keyof ProviderReport> = [
  'concurrency',
  'measured_rounds',
  'measured_requests',
  'failed_requests',
  'mean_total_ms',
  'p50_total_ms',
  'p95_total_ms',
  'request_total_p99_ms',
  'mean_ttfb_ms',
  'ttfb_p50_ms',
  'ttfb_p95_ms',
  'cold_ttfb_ms',
  'warm_ttfb_ms',
  'itl_p95_ms',
  'mean_tokens_per_sec',
  'goodput_tokens_per_sec',
  'cost_per_run_usd',
  'cost_per_pass_usd',
  'reasoning_tokens',
  'thinking_ms_estimate',
  'stutters',
];

const UNIT_RATE_FIELDS: ReadonlyArray<keyof ProviderReport> = [
  'cache_hit_rate',
  'task_pass_rate',
  'tool_selection_rate',
  'judge_pass_rate',
  'judge_score',
  'failure_rate',
];

function boundedMetric(raw: unknown, allowNegative: boolean): number | null {
  const n = finiteNum(raw);
  if (n === null) return null;
  if (!allowNegative && n < 0) return null;
  if (Math.abs(n) > MAX_SAFE_METRIC) return null;
  return Number(n.toPrecision(6));
}

function boundedRate(raw: unknown): number | null {
  const n = finiteNum(raw);
  if (n === null || n < 0 || n > 1) return null;
  return Number(n.toPrecision(6));
}

/**
 * Symmetric strict allowlist used on BOTH encode and decode:
 * - Constructs a fresh object with only allowlisted metric fields (never `...spread`).
 * - Never copies raw prompts, response previews, tool args, judge rationales,
 *   `failures`, `runs`, `prompts`, or `error` strings (preserving failed-lane
 *   status strictly via `successful: false` so provider error bodies can never
 *   leak keys, org IDs, or internal hostnames into public URLs).
 */
function allowlistLane(raw: unknown): ProviderReport | null {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
  const lane = raw as Record<string, unknown>;
  const out: ProviderReport = {
    provider:
      typeof lane.provider === 'string' && stripControl(lane.provider).trim()
        ? stripControl(lane.provider).trim().slice(0, 48)
        : 'unknown',
    model: typeof lane.model === 'string' ? stripControl(lane.model).trim().slice(0, 64) : '',
  };
  if (typeof lane.variant === 'string' && stripControl(lane.variant).trim()) {
    out.variant = stripControl(lane.variant).trim().slice(0, 32);
  }

  const hasErrorText = typeof lane.error === 'string' && lane.error.trim().length > 0;
  if (lane.successful === false || hasErrorText) {
    out.successful = false;
  } else if (lane.successful === true) {
    out.successful = true;
  }

  for (const key of NONNEG_METRIC_FIELDS) {
    const val = boundedMetric(lane[key], false);
    if (val !== null) {
      (out as unknown as Record<string, number>)[key] = val;
    }
  }
  const savings = boundedMetric(lane.cache_savings_usd, true);
  if (savings !== null) {
    out.cache_savings_usd = savings;
  }
  for (const key of UNIT_RATE_FIELDS) {
    const val = boundedRate(lane[key]);
    if (val !== null) {
      (out as unknown as Record<string, number>)[key] = val;
    }
  }
  if (Array.isArray(lane.ci95_total_ms) && lane.ci95_total_ms.length === 2) {
    const lo = boundedMetric(lane.ci95_total_ms[0], false);
    const hi = boundedMetric(lane.ci95_total_ms[1], false);
    if (lo !== null && hi !== null && lo <= hi) {
      out.ci95_total_ms = [lo, hi];
    }
  }
  if (Array.isArray(lane.task_pass) && lane.task_pass.length === 2) {
    const ok = boundedMetric(lane.task_pass[0], false);
    const total = boundedMetric(lane.task_pass[1], false);
    if (ok !== null && total !== null && ok <= total && total <= 100_000) {
      out.task_pass = [Math.round(ok), Math.round(total)];
    }
  }
  // If original report lane was unsuccessful without an explicit boolean flag,
  // stamp `successful: false` so failed lanes stay marked failed without `error`.
  if (out.successful === undefined && !laneSuccessful(out)) {
    out.successful = false;
  }
  return out;
}

function sanitizeWeights(raw: unknown): Weights {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return DEFAULT_WEIGHTS;
  const obj = raw as Record<string, unknown>;
  const pick = (k: keyof Weights): number => {
    const v = finiteNum(obj[k]);
    return v !== null && v >= 0 && v <= 1000 ? v : 0;
  };
  const w: Weights = {
    ttfb: pick('ttfb'),
    tps: pick('tps'),
    p95: pick('p95'),
    task: pick('task'),
    cost: pick('cost'),
    cost_per_pass: pick('cost_per_pass'),
  };
  const sum = w.ttfb + w.tps + w.p95 + w.task + w.cost + w.cost_per_pass;
  return sum > 0 ? w : DEFAULT_WEIGHTS;
}

function sanitizeMonthlyVolume(raw: unknown): number | null {
  const n = finiteNum(raw);
  if (n === null) return null;
  const rounded = Math.round(n);
  return rounded >= 1 && rounded <= MAX_MONTHLY_VOLUME ? rounded : null;
}

function sanitizeSignificance(raw: unknown): RaceReport['significance'] {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
  const obj = raw as Record<string, unknown>;
  const pVal = boundedRate(obj.p_value);
  const delta = boundedMetric(obj.delta_ms, true);
  if (pVal === null || delta === null) return null;
  return {
    a: typeof obj.a === 'string' ? stripControl(obj.a).trim().slice(0, 48) || 'leader' : 'leader',
    b:
      typeof obj.b === 'string'
        ? stripControl(obj.b).trim().slice(0, 48) || 'runner-up'
        : 'runner-up',
    delta_ms: delta,
    p_value: Number(pVal.toPrecision(5)),
    significant: Boolean(obj.significant),
  };
}

/**
 * Encodes a strictly allowlisted, zero-PII benchmark summary into a compact
 * URL hash fragment (`#share=v1.<base64url>`). Raw prompt texts, response
 * previews, tool arguments, judge rationales, and provider error messages are
 * intentionally omitted.
 */
export function encodeShareHash(
  report: RaceReport,
  weights: Weights,
  hardwareTag: string,
  monthlyVolume: number | null,
): string {
  const lanes = (report.providers || [])
    .slice(0, MAX_SHARE_LANES)
    .map(allowlistLane)
    .filter((l): l is ProviderReport => l !== null);
  if (lanes.length === 0) {
    throw new Error('Cannot create share link for an empty report');
  }
  const cleanTag = stripControl(hardwareTag).trim().slice(0, 80);
  const cleanVol = sanitizeMonthlyVolume(monthlyVolume);
  const cleanRuns = boundedMetric(report.runs, false);
  const cleanMaxTok = boundedMetric(report.max_tokens, false);
  const payload: CompactSharePayload = {
    v: 1,
    ver: typeof report.version === 'string' ? stripControl(report.version).slice(0, 24) : undefined,
    r: cleanRuns !== null && cleanRuns >= 1 ? Math.round(cleanRuns) : undefined,
    mt: cleanMaxTok !== null && cleanMaxTok >= 1 ? Math.round(cleanMaxTok) : undefined,
    sha:
      typeof report.request_sha256 === 'string'
        ? stripControl(report.request_sha256).slice(0, 16)
        : undefined,
    tag: cleanTag || undefined,
    vol: cleanVol,
    w: sanitizeWeights(weights),
    verd:
      typeof report.verdict === 'string' ? stripControl(report.verdict).slice(0, 220) : undefined,
    sig: sanitizeSignificance(report.significance),
    lanes,
  };

  const bytes = new TextEncoder().encode(JSON.stringify(payload));
  const hash = `${SHARE_HASH_PREFIX}${bytesToBase64Url(bytes)}`;
  if (hash.length > MAX_SHARE_HASH_CHARS) {
    throw new Error('Benchmark summary exceeds 12 KiB share-link limit — download race.json instead');
  }
  return hash;
}

function isLocalHostname(hostname: string): boolean {
  const host = hostname.toLowerCase();
  return (
    host === 'localhost' ||
    host.endsWith('.localhost') ||
    host === '[::1]' ||
    host === '::1' ||
    host === '[::]' ||
    host === '0.0.0.0' ||
    /^127\.\d{1,3}\.\d{1,3}\.\d{1,3}$/.test(host)
  );
}

/**
 * Builds an interactive permalink. Links copied from any local/loopback
 * Studio session automatically point to the public GitHub Pages Playground so
 * recipients can open them directly without installing anything.
 */
export function buildShareUrl(
  report: RaceReport,
  weights: Weights,
  hardwareTag: string,
  monthlyVolume: number | null,
  currentHref?: string,
): string {
  const hash = encodeShareHash(report, weights, hardwareTag, monthlyVolume);
  let base = PUBLIC_PLAYGROUND_URL;
  if (currentHref) {
    try {
      const parsed = new URL(currentHref);
      if (parsed.protocol === 'https:' && !isLocalHostname(parsed.hostname)) {
        base = `${parsed.origin}${parsed.pathname}`;
      }
    } catch {
      base = PUBLIC_PLAYGROUND_URL;
    }
  }
  return `${base}${hash}`;
}

/**
 * Fail-closed decoder for `#share=v1.<base64url>` hashes. Enforces the exact
 * same strict field allowlist, string caps, and numeric bounds as encoding and
 * returns `null` on any malformed, oversized, non-UTF-8, or invalid input.
 */
export function decodeShareHash(hash: string): DecodedShareState | null {
  if (
    typeof hash !== 'string' ||
    !hash.startsWith(SHARE_HASH_PREFIX) ||
    hash.length > MAX_SHARE_HASH_CHARS
  ) {
    return null;
  }
  const encoded = hash.slice(SHARE_HASH_PREFIX.length);
  const bytes = base64UrlToBytes(encoded);
  if (!bytes || bytes.length === 0 || bytes.length > MAX_SHARE_HASH_CHARS) {
    return null;
  }
  let parsed: unknown;
  try {
    const text = new TextDecoder('utf-8', { fatal: true }).decode(bytes);
    parsed = JSON.parse(text);
  } catch {
    return null;
  }
  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
    return null;
  }
  const obj = parsed as Record<string, unknown>;
  if (obj.v !== 1 || !Array.isArray(obj.lanes) || obj.lanes.length === 0) {
    return null;
  }

  const cleanLanes = obj.lanes
    .slice(0, MAX_SHARE_LANES)
    .map(allowlistLane)
    .filter((l): l is ProviderReport => l !== null);
  if (cleanLanes.length === 0) {
    return null;
  }

  const cleanRuns = boundedMetric(obj.r, false);
  const cleanMaxTok = boundedMetric(obj.mt, false);
  const report: RaceReport = {
    tool: 'llmrace',
    version: typeof obj.ver === 'string' ? stripControl(obj.ver).slice(0, 24) : undefined,
    runs: cleanRuns !== null && cleanRuns >= 1 ? Math.round(cleanRuns) : undefined,
    max_tokens: cleanMaxTok !== null && cleanMaxTok >= 1 ? Math.round(cleanMaxTok) : undefined,
    request_sha256: typeof obj.sha === 'string' ? stripControl(obj.sha).slice(0, 16) : undefined,
    verdict: typeof obj.verd === 'string' ? stripControl(obj.verd).slice(0, 220) : undefined,
    significance: sanitizeSignificance(obj.sig),
    providers: cleanLanes,
  };

  return {
    report,
    weights: sanitizeWeights(obj.w),
    hardwareTag: typeof obj.tag === 'string' ? stripControl(obj.tag).trim().slice(0, 80) : '',
    monthlyVolume: sanitizeMonthlyVolume(obj.vol),
  };
}
