import type { ProviderReport, RaceReport, Weights } from '../types';

export const DEFAULT_WEIGHTS: Weights = {
  ttfb: 30,
  tps: 40,
  p95: 30,
  task: 40,
  cost: 0,
  cost_per_pass: 0,
};

export const LANE_COLORS = [
  '#3b82f6',
  '#10b981',
  '#f59e0b',
  '#8b5cf6',
  '#06b6d4',
  '#ec4899',
  '#84cc16',
  '#f97316',
];

export function stripControl(value: unknown): string {
  if (value === null || value === undefined) return '';
  return String(value).replace(
    /[\x00-\x1f\x7f-\x9f\u2028\u2029\u202a-\u202e\u2066-\u2069\ufffe\uffff]/g,
    '',
  );
}

export function finiteNum(value: unknown): number | null {
  return typeof value === 'number' && Number.isFinite(value) ? value : null;
}

export function fmtMs(value: unknown): string {
  const n = finiteNum(value);
  if (n === null) return '—';
  if (n < 1) return '<1 ms';
  return `${Math.round(n).toLocaleString()} ms`;
}

export function fmtUsd(value: unknown): string {
  const n = finiteNum(value);
  if (n === null) return '—';
  if (n === 0) return '$0.00';
  if (n >= 100) return `$${n.toLocaleString(undefined, { maximumFractionDigits: 0 })}`;
  if (n >= 1) return `$${n.toFixed(2)}`;
  if (n >= 0.01) return `$${n.toFixed(4)}`;
  return `$${n.toFixed(6)}`;
}

export function laneDisplayName(lane: ProviderReport, all: ProviderReport[]): string {
  const prov = stripControl(lane.provider || 'unknown');
  const model = stripControl(lane.model || '');
  const duplicates = all.filter((item) => stripControl(item.provider) === prov).length;
  return duplicates > 1 && model ? `${prov}/${model}` : prov;
}

export function laneGoodput(lane: ProviderReport): number {
  const g = finiteNum(lane.goodput_tokens_per_sec);
  if (g !== null) return g;
  const t = finiteNum(lane.mean_tokens_per_sec);
  return t !== null ? t : 0;
}

export function laneIdentityKey(lane: {
  provider?: unknown;
  model?: unknown;
  variant?: unknown;
}): string {
  const v = typeof lane.variant === 'string' ? lane.variant : '';
  return `${stripControl(lane.provider)}\0${stripControl(lane.model)}\0${stripControl(v)}`;
}

export function laneTaskRate(lane: ProviderReport): number | null {
  const r = finiteNum(lane.task_pass_rate);
  if (r !== null) return r;
  const tp = lane.task_pass;
  if (Array.isArray(tp) && tp.length === 2) {
    const passed = finiteNum(tp[0]);
    const total = finiteNum(tp[1]);
    if (passed !== null && total !== null && total > 0) {
      return passed / total;
    }
  }
  return null;
}

export function fmtTaskPass(lane: ProviderReport): string {
  const tp = lane.task_pass;
  if (Array.isArray(tp) && tp.length === 2) {
    const passed = finiteNum(tp[0]);
    const total = finiteNum(tp[1]);
    if (passed !== null && total !== null && total > 0) {
      return `${Math.round(passed)}/${Math.round(total)}`;
    }
  }
  const rate = laneTaskRate(lane);
  return rate !== null ? `${Math.round(rate * 100)}%` : '—';
}

/** Validates and normalizes an untrusted parsed race.json object to prevent render-time type confusion. */
export function sanitizeReport(raw: unknown, maxLanes = 256): RaceReport {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
    throw new Error('Expected a valid llmrace JSON report object.');
  }
  const obj = raw as Record<string, unknown>;
  if (!Array.isArray(obj.providers)) {
    throw new Error('Expected a valid llmrace JSON report containing a "providers" array.');
  }
  if (obj.providers.length > maxLanes) {
    throw new Error(`Report exceeds ${maxLanes}-lane browser limit.`);
  }
  const cleanProviders: ProviderReport[] = [];
  for (const item of obj.providers) {
    if (!item || typeof item !== 'object' || Array.isArray(item)) continue;
    const p = item as Record<string, unknown>;
    const rawCi = p.ci95_total_ms;
    const ci: [number, number] | null =
      Array.isArray(rawCi) &&
      rawCi.length === 2 &&
      finiteNum(rawCi[0]) !== null &&
      finiteNum(rawCi[1]) !== null
        ? [rawCi[0] as number, rawCi[1] as number]
        : null;
    const rawTp = p.task_pass;
    const tp: [number, number] | null =
      Array.isArray(rawTp) &&
      rawTp.length === 2 &&
      finiteNum(rawTp[0]) !== null &&
      finiteNum(rawTp[1]) !== null
        ? [rawTp[0] as number, rawTp[1] as number]
        : null;

    cleanProviders.push({
      ...(p as unknown as ProviderReport),
      provider: typeof p.provider === 'string' ? stripControl(p.provider) : 'unknown',
      model: typeof p.model === 'string' ? stripControl(p.model) : '',
      variant: typeof p.variant === 'string' ? stripControl(p.variant) : null,
      error: typeof p.error === 'string' ? stripControl(p.error) : null,
      ci95_total_ms: ci,
      task_pass: tp,
      failures: Array.isArray(p.failures) ? p.failures : [],
      runs: Array.isArray(p.runs) ? p.runs : undefined,
      prompts: Array.isArray(p.prompts) ? p.prompts : undefined,
    });
  }
  if (cleanProviders.length === 0) {
    throw new Error('Report contains no valid provider objects.');
  }

  let cleanSig: RaceReport['significance'] = null;
  if (obj.significance && typeof obj.significance === 'object' && !Array.isArray(obj.significance)) {
    const s = obj.significance as Record<string, unknown>;
    const pVal = finiteNum(s.p_value);
    const deltaMs = finiteNum(s.delta_ms);
    if (pVal !== null && deltaMs !== null) {
      cleanSig = {
        a: typeof s.a === 'string' ? stripControl(s.a) : 'leader',
        b: typeof s.b === 'string' ? stripControl(s.b) : 'runner-up',
        delta_ms: deltaMs,
        p_value: pVal,
        significant: Boolean(s.significant),
      };
    }
  }

  return {
    ...(obj as unknown as RaceReport),
    verdict: typeof obj.verdict === 'string' ? stripControl(obj.verdict) : undefined,
    request_sha256:
      typeof obj.request_sha256 === 'string' ? stripControl(obj.request_sha256) : undefined,
    experiment_sha256:
      typeof obj.experiment_sha256 === 'string' ? stripControl(obj.experiment_sha256) : undefined,
    runs: finiteNum(obj.runs) ?? undefined,
    max_tokens: finiteNum(obj.max_tokens) ?? undefined,
    significance: cleanSig,
    slo_breaches: Array.isArray(obj.slo_breaches) ? obj.slo_breaches : null,
    providers: cleanProviders,
  };
}

export function laneSuccessful(lane: ProviderReport): boolean {
  if (typeof lane.successful === 'boolean' && !lane.successful) return false;
  if (lane.error && (!Array.isArray(lane.runs) || lane.runs.length === 0)) return false;
  const ttfb = finiteNum(lane.mean_ttfb_ms);
  return ttfb !== null && laneGoodput(lane) > 0;
}

export interface ScoredLane {
  name: string;
  provider: string;
  model: string;
  variant: string;
  score: number;
  goodput: number;
  ttfb: number;
  p95: number;
  passRate: number | null;
  costPerPass: number | null;
}

/** Exact client-side parity with `src/score.rs::applied_weights` and `score_group`. */
export function scoreLanes(providers: ProviderReport[], w: Weights): ScoredLane[] {
  const lanes = providers.filter(
    (p) => laneSuccessful(p) && laneGoodput(p) > 0 && (finiteNum(p.mean_ttfb_ms) ?? 0) > 0,
  );
  if (lanes.length < 2) return [];

  let bestTtfb = Infinity;
  let bestTps = 0;
  let bestP95 = Infinity;
  for (const lane of lanes) {
    const ttfb = finiteNum(lane.mean_ttfb_ms) ?? Infinity;
    const tps = laneGoodput(lane);
    const p95 = finiteNum(lane.p95_total_ms) ?? Infinity;
    if (ttfb < bestTtfb) bestTtfb = ttfb;
    if (tps > bestTps) bestTps = tps;
    if (p95 < bestP95) bestP95 = p95;
  }
  if (
    !Number.isFinite(bestTtfb) ||
    bestTtfb <= 0 ||
    !Number.isFinite(bestTps) ||
    bestTps <= 0 ||
    !Number.isFinite(bestP95) ||
    bestP95 <= 0
  ) {
    return [];
  }

  const costs = lanes.map((p) => finiteNum(p.cost_per_run_usd));
  const allPriced = costs.every((c): c is number => c !== null && c > 0);
  const allPricedNonNeg = costs.every((c): c is number => c !== null && c >= 0);
  const costW = allPriced ? w.cost : 0;
  const bestCost = allPriced ? Math.min(...(costs as number[])) : Infinity;

  const tasks = lanes.map(laneTaskRate);
  const allTasked = tasks.every((t): t is number => t !== null);
  const taskW = allTasked ? w.task : 0;
  const bestTask = allTasked ? Math.max(...(tasks as number[]), 0) : 0;

  const cppW = allPricedNonNeg && allTasked ? w.cost_per_pass : 0;
  const cpps = lanes.map((p) => finiteNum(p.cost_per_pass_usd));
  const anyCppPass = cpps.some((c) => c !== null);
  const anyFreeCpp = cpps.some((c) => c === 0);
  const posCpps = cpps.filter((c): c is number => c !== null && c > 0);
  const bestPosCpp = posCpps.length > 0 ? Math.min(...posCpps) : Infinity;

  const total = w.ttfb + w.tps + w.p95 + w.cost + w.task + w.cost_per_pass;
  const effectiveTotal = total - (w.cost - costW) - (w.task - taskW) - (w.cost_per_pass - cppW);
  if (!Number.isFinite(effectiveTotal) || effectiveTotal <= 0) return [];

  let worstCppRatio = 1.0;
  for (const v of cpps) {
    if (v === null) continue;
    let r = 1.0;
    if (v > 0 && Number.isFinite(bestPosCpp)) {
      r = v / bestPosCpp;
      if (anyFreeCpp) r = 1.0 + r;
    }
    if (r > worstCppRatio) worstCppRatio = r;
  }
  const zeroPassPenalty = Math.max(worstCppRatio * 2.0, 100.0);

  const scored = lanes.map((lane, idx) => {
    const ttfb = finiteNum(lane.mean_ttfb_ms) ?? bestTtfb;
    const gp = laneGoodput(lane);
    const p95 = finiteNum(lane.p95_total_ms) ?? bestP95;
    let penalty =
      w.ttfb * (ttfb / bestTtfb) + w.tps * (bestTps / gp) + w.p95 * (p95 / bestP95);

    if (costW > 0 && Number.isFinite(bestCost) && bestCost > 0) {
      penalty += costW * ((costs[idx] ?? bestCost) / bestCost);
    }
    if (taskW > 0) {
      const rate = tasks[idx] ?? 0;
      const ratio = bestTask <= 1e-9 ? 1.0 : rate <= 1e-9 ? bestTask / 1e-2 : bestTask / rate;
      penalty += taskW * ratio;
    }
    if (cppW > 0) {
      let ratio = 1.0;
      if (anyCppPass) {
        const v = cpps[idx];
        if (v === null) ratio = zeroPassPenalty;
        else if (v <= 0) ratio = 1.0;
        else if (Number.isFinite(bestPosCpp)) {
          ratio = anyFreeCpp ? 1.0 + v / bestPosCpp : v / bestPosCpp;
        }
      }
      penalty += cppW * ratio;
    }

    const score = Number.isFinite(penalty) && penalty > 0 ? (100.0 * effectiveTotal) / penalty : 0;
    return {
      name: laneDisplayName(lane, lanes),
      provider: stripControl(lane.provider),
      model: stripControl(lane.model),
      variant: typeof lane.variant === 'string' ? stripControl(lane.variant) : '',
      score,
      goodput: gp,
      ttfb,
      p95,
      passRate: tasks[idx],
      costPerPass: cpps[idx],
    };
  });

  scored.sort((a, b) => b.score - a.score);
  return scored;
}

export interface ScoredGroup {
  variant: string;
  lanes: ScoredLane[];
}

export function scoreGroups(providers: ProviderReport[], weights: Weights): ScoredGroup[] {
  const byVariant = new Map<string, ProviderReport[]>();
  for (const lane of providers) {
    const key = typeof lane.variant === 'string' && lane.variant.length > 0 ? lane.variant : '';
    const list = byVariant.get(key);
    if (list) list.push(lane);
    else byVariant.set(key, [lane]);
  }
  const out: ScoredGroup[] = [];
  for (const [variant, lanes] of byVariant.entries()) {
    const scored = scoreLanes(lanes, weights);
    if (scored.length > 0) out.push({ variant, lanes: scored });
  }
  return out;
}

export interface ParetoPoint {
  x: number;
  y: number;
  label: string;
  model: string;
  frontier: boolean;
  lane: ProviderReport;
}

export function computeParetoPoints(
  providers: ProviderReport[],
  mode: 'speed' | 'value',
): ParetoPoint[] {
  const pts: ParetoPoint[] = [];
  for (const lane of providers) {
    if (!laneSuccessful(lane)) continue;
    if (mode === 'speed') {
      const x = finiteNum(lane.mean_ttfb_ms);
      const y = laneGoodput(lane);
      if (x !== null && y > 0) {
        pts.push({
          x,
          y,
          label: laneDisplayName(lane, providers),
          model: stripControl(lane.model),
          frontier: false,
          lane,
        });
      }
    } else {
      const x = finiteNum(lane.cost_per_pass_usd);
      const y = laneTaskRate(lane);
      if (x !== null && y !== null) {
        pts.push({
          x,
          y: y * 100,
          label: laneDisplayName(lane, providers),
          model: stripControl(lane.model),
          frontier: false,
          lane,
        });
      }
    }
  }
  for (const a of pts) {
    a.frontier = !pts.some(
      (b) => b !== a && b.x <= a.x && b.y >= a.y && (b.x < a.x || b.y > a.y),
    );
  }
  return pts;
}

export interface RegressionRow {
  key: string;
  provider: string;
  model: string;
  baseTtfb: number | null;
  candTtfb: number | null;
  deltaTtfbPct: number | null;
  baseP95: number | null;
  candP95: number | null;
  deltaP95Pct: number | null;
  baseGoodput: number | null;
  candGoodput: number | null;
  deltaGoodputPct: number | null;
  basePass: number | null;
  candPass: number | null;
  deltaPassPts: number | null;
  regressed: boolean;
  reasons: string[];
}

export interface RegressionSummary {
  requestHashMatch: boolean | null;
  rows: RegressionRow[];
  passed: boolean;
  regressedCount: number;
}

export function compareReports(
  baseline: RaceReport,
  candidate: RaceReport,
  maxRegressionPct: number,
): RegressionSummary {
  const countByProvVariant = (list: ProviderReport[]) => {
    const counts = new Map<string, number>();
    for (const p of list) {
      const k = `${stripControl(p.provider)}\0${stripControl(p.variant ?? '')}`;
      counts.set(k, (counts.get(k) ?? 0) + 1);
    }
    return counts;
  };
  const baseCounts = countByProvVariant(baseline.providers);
  const candCounts = countByProvVariant(candidate.providers);

  // Match `src/regression.rs`: key by `(provider, variant)` when unique so same-provider
  // model upgrades diff directly, falling back to `(provider, model, variant)` when duplicated.
  const laneKey = (p: ProviderReport) => {
    const prov = stripControl(p.provider);
    const variant = stripControl(p.variant ?? '');
    const pv = `${prov}\0${variant}`;
    const dup = (baseCounts.get(pv) ?? 0) > 1 || (candCounts.get(pv) ?? 0) > 1;
    const model = stripControl(p.model);
    if (dup) return variant ? `${prov}/${model} [${variant}]` : `${prov}/${model}`;
    return variant ? `${prov} [${variant}]` : prov;
  };

  const baseMap = new Map<string, ProviderReport>();
  for (const p of baseline.providers) {
    baseMap.set(laneKey(p), p);
  }
  const candMap = new Map<string, ProviderReport>();
  for (const p of candidate.providers) {
    candMap.set(laneKey(p), p);
  }

  const allKeys = new Set<string>([...baseMap.keys(), ...candMap.keys()]);
  const rows: RegressionRow[] = [];

  for (const key of allKeys) {
    const b = baseMap.get(key);
    const c = candMap.get(key);
    const provider = stripControl(c?.provider ?? b?.provider ?? 'unknown');
    const model = stripControl(c?.model ?? b?.model ?? '');
    const baseTtfb = b ? finiteNum(b.mean_ttfb_ms) : null;
    const candTtfb = c ? finiteNum(c.mean_ttfb_ms) : null;
    const deltaTtfbPct =
      baseTtfb !== null && baseTtfb > 0 && candTtfb !== null
        ? ((candTtfb - baseTtfb) / baseTtfb) * 100
        : null;

    const baseP95 = b ? finiteNum(b.p95_total_ms) : null;
    const candP95 = c ? finiteNum(c.p95_total_ms) : null;
    const deltaP95Pct =
      baseP95 !== null && baseP95 > 0 && candP95 !== null
        ? ((candP95 - baseP95) / baseP95) * 100
        : null;

    const baseGoodput = b ? laneGoodput(b) : null;
    const candGoodput = c ? laneGoodput(c) : null;
    const deltaGoodputPct =
      baseGoodput !== null && baseGoodput > 0 && candGoodput !== null
        ? ((candGoodput - baseGoodput) / baseGoodput) * 100
        : null;

    const basePass = b ? laneTaskRate(b) : null;
    const candPass = c ? laneTaskRate(c) : null;
    const deltaPassPts =
      basePass !== null && candPass !== null ? (candPass - basePass) * 100 : null;

    const reasons: string[] = [];
    if (b && !c) reasons.push('missing in candidate');
    if (c && !laneSuccessful(c)) reasons.push('lane failed');
    if (deltaTtfbPct !== null && deltaTtfbPct > maxRegressionPct) {
      reasons.push(`TTFT +${deltaTtfbPct.toFixed(1)}%`);
    }
    if (deltaP95Pct !== null && deltaP95Pct > maxRegressionPct) {
      reasons.push(`p95 +${deltaP95Pct.toFixed(1)}%`);
    }
    if (deltaGoodputPct !== null && deltaGoodputPct < -maxRegressionPct) {
      reasons.push(`goodput ${deltaGoodputPct.toFixed(1)}%`);
    }
    if (deltaPassPts !== null && deltaPassPts < -0.5) {
      reasons.push(`pass rate ${deltaPassPts.toFixed(1)}pp`);
    }

    rows.push({
      key,
      provider,
      model,
      baseTtfb,
      candTtfb,
      deltaTtfbPct,
      baseP95,
      candP95,
      deltaP95Pct,
      baseGoodput,
      candGoodput,
      deltaGoodputPct,
      basePass,
      candPass,
      deltaPassPts,
      regressed: reasons.length > 0,
      reasons,
    });
  }

  const requestHashMatch =
    baseline.request_sha256 && candidate.request_sha256
      ? baseline.request_sha256 === candidate.request_sha256
      : null;

  const regressedCount = rows.filter((r) => r.regressed).length;
  return {
    requestHashMatch,
    rows,
    passed: regressedCount === 0 && requestHashMatch !== false,
    regressedCount,
  };
}
