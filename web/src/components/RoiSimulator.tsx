import { ArrowRight, Calculator, TrendingDown } from 'lucide-react';
import { useMemo, useState } from 'react';
import { computeMonthlyRoi, STUDIO_ROI_VOLUMES } from '../lib/roi';
import { fmtMs, fmtUsd } from '../lib/scoring';
import type { RaceReport } from '../types';

interface RoiSimulatorProps {
  report: RaceReport;
  volume?: number;
  onChangeVolume?: (volume: number) => void;
}

export function RoiSimulator({ report, volume: controlledVolume, onChangeVolume }: RoiSimulatorProps) {
  const [localVolume, setLocalVolume] = useState(1_000_000);
  const volume = controlledVolume ?? localVolume;
  const setVolume = (next: number) => {
    setLocalVolume(next);
    onChangeVolume?.(next);
  };
  const [baselineIdx, setBaselineIdx] = useState<number | null>(null);

  const roi = useMemo(() => computeMonthlyRoi(report, volume), [report, volume]);
  if (!roi || roi.rows.length === 0) return null;

  const priced = roi.rows;
  const effectiveBaseIdx =
    baselineIdx !== null && baselineIdx < priced.length ? baselineIdx : priced.length - 1;
  const baseline = priced[effectiveBaseIdx];

  // Mirror Rust quality & reliability honesty when comparing a chosen baseline:
  // never recommend a 0%-pass lane or compare across mixed `--sweep` variants.
  const anyGraded = priced.some((r) => r.passRate !== null);
  const bestPass = anyGraded ? Math.max(...priced.map((r) => r.passRate ?? 0)) : null;
  const basePass = baseline.passRate ?? 0;
  const eligible = priced.filter((item) =>
    anyGraded ? (item.passRate ?? 0) + 1e-6 >= Math.max(basePass, 1e-6) : true,
  );
  const minFail =
    eligible.length > 0 ? Math.min(...eligible.map((r) => r.failureRate)) : baseline.failureRate;
  const challenger =
    eligible.find((item) => item.failureRate <= minFail + 1e-6) ?? roi.cheapest;

  const suppressSavings =
    !roi.singleVariant || (bestPass !== null && bestPass <= 0) || challenger === baseline;
  const baseMonthly = baseline.monthlyUsd;
  const chalMonthly = challenger.monthlyUsd;
  const monthlySavings = suppressSavings ? 0 : Math.max(0, baseMonthly - chalMonthly);
  const annualSavings = monthlySavings * 12;
  const ttfbRatio =
    challenger.ttfbMs > 0 && baseline.ttfbMs > 0 ? baseline.ttfbMs / challenger.ttfbMs : 1;
  const maxMonthly = Math.max(0.0001, ...priced.map((p) => p.monthlyUsd));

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
                <option key={`${p.name}-${p.model}-${idx}`} value={idx}>
                  {p.name} ({p.model})
                </option>
              ))}
            </select>
          </div>

          <div className="flex items-center gap-1 p-0.5 rounded-lg panel-elevated">
            {STUDIO_ROI_VOLUMES.map((v) => (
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

      {priced.length >= 2 &&
      Number.isFinite(monthlySavings) &&
      Number.isFinite(annualSavings) &&
      monthlySavings > 0.01 &&
      !suppressSavings ? (
        <div className="rounded-lg bg-emerald-500/[0.09] border border-emerald-500/30 p-3 flex items-center justify-between gap-4 flex-wrap">
          <div className="flex items-center gap-2.5 text-xs">
            <TrendingDown className="w-4 h-4 text-emerald-400 shrink-0" />
            <div className="text-primary">
              Migrating <span className="font-mono font-semibold">{baseline.name}</span>{' '}
              <ArrowRight className="w-3 h-3 inline text-muted" />{' '}
              <span className="font-mono font-semibold text-emerald-400">{challenger.name}</span>{' '}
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
          {!roi.singleVariant
            ? 'Lanes span multiple prompt variants — per-lane spend is shown below without cross-variant savings.'
            : bestPass !== null && bestPass <= 0
              ? 'No lane passed the graded task — migration savings are suppressed until accuracy > 0%.'
              : (
                  <>
                    At <span className="font-mono text-primary">{volume.toLocaleString()}</span>{' '}
                    requests/mo, <span className="font-mono text-primary">{baseline.name}</span>{' '}
                    projects{' '}
                    <span className="font-mono font-semibold text-primary">
                      {fmtUsd(baseMonthly)}/mo
                    </span>
                    .
                  </>
                )}
        </div>
      )}

      <div className="flex flex-col gap-1.5">
        {priced.map((row, idx) => {
          const pct = Number.isFinite(row.monthlyUsd / maxMonthly)
            ? Math.min(100, Math.max(3, (row.monthlyUsd / maxMonthly) * 100))
            : 3;
          const isBest = !suppressSavings && row === challenger;
          return (
            <div
              key={`roi-${row.name}-${row.model}-${idx}`}
              className="grid grid-cols-[164px_1fr_110px] items-center gap-3 text-xs font-mono"
            >
              <div className="truncate text-primary" title={`${row.name} (${row.model})`}>
                {row.name}
                <span className="text-muted text-[10px]"> · {fmtMs(row.ttfbMs)}</span>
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
                {fmtUsd(row.monthlyUsd)}/mo
              </div>
            </div>
          );
        })}
      </div>
    </section>
  );
}
