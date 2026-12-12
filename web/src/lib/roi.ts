import type { ProviderReport, RaceReport } from '../types';
import {
  finiteNum,
  fmtUsd,
  laneDisplayName,
  laneSuccessful,
  laneTaskRate,
  stripControl,
} from './scoring';

export const MAX_MONTHLY_VOLUME = 1_000_000_000_000;

export const STUDIO_ROI_VOLUMES: ReadonlyArray<{ label: string; value: number }> = [
  { label: '10k', value: 10_000 },
  { label: '100k', value: 100_000 },
  { label: '1M', value: 1_000_000 },
  { label: '10M', value: 10_000_000 },
];

export interface StudioRoiRow {
  name: string;
  model: string;
  variant: string;
  costPerRequestUsd: number;
  monthlyUsd: number;
  annualUsd: number;
  ttfbMs: number;
  passRate: number | null;
  failureRate: number;
}

export interface StudioRoiSummary {
  monthlyVolume: number;
  rows: StudioRoiRow[];
  cheapest: StudioRoiRow;
  priciest: StudioRoiRow;
  monthlySavingsUsd: number;
  annualSavingsUsd: number;
  singleVariant: boolean;
  headline: string | null;
}

/**
 * Formats a monthly request volume compactly (`1M`, `250K`, `1.5M`, `500`),
 * matching Rust `src/report/roi.rs::format_volume` boundary rollovers so
 * `999_950` renders `"1M"` instead of `"1000.0K"`.
 */
export function formatVolumeShort(vol: number): string {
  const n = Math.round(vol);
  const B = 1_000_000_000;
  const M = 1_000_000;
  const K = 1_000;
  if (n >= B) {
    return n % B === 0 ? `${n / B}B` : `${(n / B).toFixed(1)}B`;
  }
  if (n >= M) {
    const tenths = Math.round((n / M) * 10);
    if (tenths >= 10_000) return '1B';
    return n % M === 0 ? `${n / M}M` : `${(tenths / 10).toFixed(1)}M`;
  }
  if (n >= K) {
    const tenths = Math.round((n / K) * 10);
    if (tenths >= 10_000) return '1M';
    return n % K === 0 ? `${n / K}K` : `${(tenths / 10).toFixed(1)}K`;
  }
  return String(n);
}

/**
 * Normalizes a lane's per-round cost to per-request USD, matching Rust
 * `LaneSummary::cost_per_request_usd()` (accounts for open-loop `--rps`
 * requests per round when present, otherwise concurrency >= 1).
 */
export function perRequestCostUsd(lane: ProviderReport): number | null {
  const perRound = finiteNum(lane.cost_per_run_usd);
  if (perRound === null || perRound < 0) return null;

  const measuredReqs = finiteNum(lane.measured_requests);
  const failedReqs = finiteNum(lane.failed_requests) ?? 0;
  const measuredRounds = finiteNum(lane.measured_rounds);
  let reqsPerRound = 1;
  if (
    measuredReqs !== null &&
    measuredRounds !== null &&
    measuredRounds > 0 &&
    measuredReqs > failedReqs
  ) {
    reqsPerRound = (measuredReqs - Math.max(0, failedReqs)) / measuredRounds;
  } else {
    const conc = finiteNum(lane.concurrency);
    if (conc !== null && conc >= 1) {
      reqsPerRound = conc;
    }
  }
  if (!Number.isFinite(reqsPerRound) || reqsPerRound <= 0) return null;
  const perReq = perRound / reqsPerRound;
  return Number.isFinite(perReq) && perReq >= 0 ? perReq : null;
}

/**
 * Single source of truth for Studio ROI projections (shared by `RoiSimulator`
 * and `buildStudioRaceCardSvg`), mirroring Rust `src/report/roi.rs::monthly_roi`.
 */
export function computeMonthlyRoi(
  report: RaceReport,
  monthlyVolume: number | null | undefined,
): StudioRoiSummary | null {
  const vol = finiteNum(monthlyVolume);
  if (vol === null || vol < 1 || vol > MAX_MONTHLY_VOLUME) return null;
  const roundedVol = Math.round(vol);

  const rows: StudioRoiRow[] = [];
  for (const p of report.providers || []) {
    if (!laneSuccessful(p)) continue;
    const costPerRequestUsd = perRequestCostUsd(p);
    if (costPerRequestUsd === null) continue;
    const monthlyUsd = costPerRequestUsd * roundedVol;
    const annualUsd = monthlyUsd * 12;
    if (!Number.isFinite(monthlyUsd) || !Number.isFinite(annualUsd)) continue;

    const baseName = laneDisplayName(p, report.providers);
    const variant = typeof p.variant === 'string' ? stripControl(p.variant).trim() : '';
    const name = variant ? `${baseName} [${variant}]` : baseName;
    const rawFail = finiteNum(p.failure_rate);
    const failureRate = rawFail !== null && rawFail >= 0 ? Math.min(1, rawFail) : 0;
    const rawTtfb = finiteNum(p.mean_ttfb_ms);
    const ttfbMs = rawTtfb !== null && rawTtfb >= 0 ? rawTtfb : 0;
    const rawPass = laneTaskRate(p);
    const passRate = rawPass !== null && rawPass >= 0 && rawPass <= 1 ? rawPass : null;

    rows.push({
      name,
      model: stripControl(p.model || ''),
      variant,
      costPerRequestUsd,
      monthlyUsd,
      annualUsd,
      ttfbMs,
      passRate,
      failureRate,
    });
  }

  if (rows.length === 0) return null;

  rows.sort(
    (a, b) =>
      a.monthlyUsd - b.monthlyUsd ||
      a.failureRate - b.failureRate ||
      a.ttfbMs - b.ttfbMs ||
      a.name.localeCompare(b.name),
  );

  const firstVariant = rows[0].variant;
  const singleVariant = rows.every((r) => r.variant === firstVariant);
  const passRates = rows.map((r) => r.passRate).filter((v): v is number => v !== null);
  const bestPass = passRates.length > 0 ? Math.max(...passRates) : null;

  const eligible =
    bestPass !== null
      ? rows.filter((r) => r.passRate !== null && r.passRate + 1e-6 >= bestPass)
      : rows;
  const minFail = Math.min(...eligible.map((r) => r.failureRate));
  const cheapest = eligible.find((r) => r.failureRate <= minFail + 1e-6) ?? rows[0];
  const priciest = rows[rows.length - 1];

  const suppressSavings =
    rows.length < 2 ||
    !singleVariant ||
    (bestPass !== null && bestPass <= 0) ||
    (cheapest.name === priciest.name && cheapest.model === priciest.model);

  const rawMonthlySavings = suppressSavings ? 0 : Math.max(0, priciest.monthlyUsd - cheapest.monthlyUsd);
  const rawAnnualSavings = rawMonthlySavings * 12;
  const validSavings =
    Number.isFinite(rawMonthlySavings) &&
    Number.isFinite(rawAnnualSavings) &&
    rawMonthlySavings > 1e-9;

  const monthlySavingsUsd = validSavings ? rawMonthlySavings : 0;
  const annualSavingsUsd = validSavings ? rawAnnualSavings : 0;

  let headline: string | null = null;
  if (validSavings && !(cheapest.passRate !== null && cheapest.passRate <= 0)) {
    const passSuffix =
      cheapest.passRate !== null ? ` at ${Math.round(cheapest.passRate * 100)}% accuracy` : '';
    headline = `ROI at ${formatVolumeShort(roundedVol)} req/mo: ${stripControl(cheapest.name)} (${fmtUsd(cheapest.monthlyUsd)}/mo) saves ${fmtUsd(monthlySavingsUsd)}/mo (${fmtUsd(annualSavingsUsd)}/yr) vs ${stripControl(priciest.name)} (${fmtUsd(priciest.monthlyUsd)}/mo)${passSuffix}`;
  }

  return {
    monthlyVolume: roundedVol,
    rows,
    cheapest,
    priciest,
    monthlySavingsUsd,
    annualSavingsUsd,
    singleVariant,
    headline,
  };
}

export function computeStudioRoiHeadline(
  report: RaceReport,
  monthlyVolume: number | null | undefined,
): string | null {
  return computeMonthlyRoi(report, monthlyVolume)?.headline ?? null;
}
