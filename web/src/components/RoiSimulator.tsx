import { ArrowRight, Calculator, TrendingDown } from 'lucide-react';
import { useMemo, useState } from 'react';
import {
  finiteNum,
  fmtMs,
  fmtUsd,
  laneDisplayName,
  laneSuccessful,
  laneTaskRate,
} from '../lib/scoring';
import type { RaceReport } from '../types';

interface RoiSimulatorProps {
  report: RaceReport;
}

const VOLUMES = [
  { label: '10k', value: 10_000 },
  { label: '100k', value: 100_000 },
  { label: '1M', value: 1_000_000 },
  { label: '10M', value: 10_000_000 },
];

export function RoiSimulator({ report }: RoiSimulatorProps) {
  const [volume, setVolume] = useState(1_000_000);
  const [baselineIdx, setBaselineIdx] = useState<number | null>(null);

  const priced = useMemo(
    () =>
      report.providers
        .filter((p) => laneSuccessful(p) && finiteNum(p.cost_per_run_usd) !== null)
        .map((p) => ({
          label: laneDisplayName(p, report.providers),
          model: p.model,
          costPerRun: finiteNum(p.cost_per_run_usd) ?? 0,
          ttfb: finiteNum(p.mean_ttfb_ms) ?? 0,
          passRate: laneTaskRate(p),
        }))
        .sort((a, b) => a.costPerRun - b.costPerRun),
    [report.providers],
  );

  if (priced.length === 0) return null;

  // Default current production baseline to the priciest lane, challenger to the
  // cheapest lane matching or exceeding its pass rate.
  const effectiveBaseIdx =
    baselineIdx !== null && baselineIdx < priced.length ? baselineIdx : priced.length - 1;
  const baseline = priced[effectiveBaseIdx];
  const basePass = baseline.passRate ?? 0;
  const challenger =
    priced.find((item) => (item.passRate ?? 0) >= basePass) ?? priced[0];

  const baseMonthly = baseline.costPerRun * volume;
  const chalMonthly = challenger.costPerRun * volume;
  const monthlySavings = baseMonthly - chalMonthly;
  const annualSavings = monthlySavings * 12;
  const ttfbRatio = challenger.ttfb > 0 ? baseline.ttfb / challenger.ttfb : 1;
  const maxMonthly = Math.max(0.0001, ...priced.map((p) => p.costPerRun * volume));

  return (
    <section className="panel-surface rounded-xl p-4 flex flex-col gap-3">
      <div className="flex items-center justify-between gap-3 flex-wrap">
        <span className="inline-flex items-center gap-1.5 text-xs font-semibold uppercase tracking-wider text-primary">
          <Calculator className="w-3.5 h-3.5 text-emerald-400" />
          Production Cost &amp; Migration ROI Simulator
        </span>

        <div className="flex items-center gap-2 flex-wrap">
          <div className="flex items-center gap-1">
            <span className="text-[11px] text-muted">Current baseline:</span>
            <select
              value={effectiveBaseIdx}
              onChange={(e) => setBaselineIdx(parseInt(e.target.value, 10))}
              className="rounded-md panel-elevated px-2 py-1 text-[11px] font-mono text-primary"
            >
              {priced.map((p, idx) => (
                <option key={`${p.label}-${p.model}`} value={idx}>
                  {p.label} ({p.model})
                </option>
              ))}
            </select>
          </div>

          <div className="flex items-center gap-1 p-0.5 rounded-lg panel-elevated">
            {VOLUMES.map((v) => (
              <button
                key={v.label}
                type="button"
                onClick={() => setVolume(v.value)}
                className={`px-2 py-0.5 rounded text-[11px] font-mono cursor-pointer ${
                  volume === v.value
                    ? 'bg-blue-500/20 text-blue-400 font-semibold'
                    : 'text-secondary hover:text-primary'
                }`}
              >
                {v.label}/mo
              </button>
            ))}
          </div>
        </div>
      </div>

      {priced.length >= 2 && monthlySavings > 0.01 && challenger !== baseline ? (
        <div className="rounded-lg bg-emerald-500/[0.09] border border-emerald-500/30 p-3 flex items-center justify-between gap-4 flex-wrap">
          <div className="flex items-center gap-2.5 text-xs">
            <TrendingDown className="w-4 h-4 text-emerald-400 shrink-0" />
            <div className="text-primary">
              Migrating <span className="font-mono font-semibold">{baseline.label}</span>{' '}
              <ArrowRight className="w-3 h-3 inline text-muted" />{' '}
              <span className="font-mono font-semibold text-emerald-400">{challenger.label}</span>{' '}
              at <span className="font-mono">{volume.toLocaleString()}</span> req/mo saves{' '}
              <span className="font-mono font-bold text-emerald-400">
                {fmtUsd(monthlySavings)}/mo
              </span>{' '}
              ({fmtUsd(annualSavings)}/yr)
              {ttfbRatio >= 1.15 ? ` with ${ttfbRatio.toFixed(1)}x faster TTFT` : ''}
              {challenger.passRate !== null
                ? ` at ${Math.round(challenger.passRate * 100)}% task accuracy.`
                : '.'}
            </div>
          </div>
          <div className="text-right font-mono tabular-nums shrink-0">
            <div className="text-sm font-bold text-emerald-400">-{fmtUsd(annualSavings)}/yr</div>
            <div className="text-[10px] text-muted">
              {fmtUsd(baseMonthly)} → {fmtUsd(chalMonthly)}/mo
            </div>
          </div>
        </div>
      ) : (
        <div className="rounded-lg panel-elevated px-3 py-2 text-xs text-secondary">
          At <span className="font-mono text-primary">{volume.toLocaleString()}</span> requests/mo,{' '}
          <span className="font-mono text-primary">{baseline.label}</span> projects{' '}
          <span className="font-mono font-semibold text-primary">{fmtUsd(baseMonthly)}/mo</span>.
        </div>
      )}

      <div className="flex flex-col gap-1.5">
        {priced.map((row) => {
          const monthly = row.costPerRun * volume;
          const pct = Math.max(3, (monthly / maxMonthly) * 100);
          const isBest = row === challenger;
          return (
            <div
              key={`roi-${row.label}-${row.model}`}
              className="grid grid-cols-[164px_1fr_110px] items-center gap-3 text-xs font-mono"
            >
              <div className="truncate text-primary" title={`${row.label} (${row.model})`}>
                {row.label}
                <span className="text-muted text-[10px]">
                  {' '}
                  · {fmtMs(row.ttfb)}
                </span>
              </div>
              <div className="h-2.5 rounded-full bg-[var(--surface-2)] overflow-hidden">
                <div
                  className={`h-full rounded-full ${isBest ? 'bg-emerald-500' : 'bg-blue-500/75'}`}
                  style={{ width: `${pct.toFixed(1)}%` }}
                />
              </div>
              <div
                className={`text-right tabular-nums font-semibold ${
                  isBest ? 'text-emerald-400' : 'text-secondary'
                }`}
              >
                {fmtUsd(monthly)}/mo
              </div>
            </div>
          );
        })}
      </div>
    </section>
  );
}
