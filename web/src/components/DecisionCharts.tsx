import { BarChart3, Crosshair, SlidersHorizontal } from 'lucide-react';
import { useState } from 'react';
import {
  computeParetoPoints,
  DEFAULT_WEIGHTS,
  finiteNum,
  fmtMs,
  fmtUsd,
  LANE_COLORS,
  laneDisplayName,
  laneSuccessful,
  scoreGroups,
  type ParetoPoint,
} from '../lib/scoring';
import type { RaceReport, Weights } from '../types';

interface DecisionChartsProps {
  report: RaceReport;
  weights: Weights;
  onChangeWeights: (weights: Weights) => void;
}

const SLIDER_SPECS: Array<{ key: keyof Weights; label: string }> = [
  { key: 'ttfb', label: 'TTFT' },
  { key: 'tps', label: 'Goodput' },
  { key: 'p95', label: 'p95 Latency' },
  { key: 'task', label: 'Accuracy' },
  { key: 'cost', label: 'Cost / run' },
  { key: 'cost_per_pass', label: '$/pass' },
];

export function DecisionCharts({ report, weights, onChangeWeights }: DecisionChartsProps) {
  const [paretoMode, setParetoMode] = useState<'speed' | 'value'>('speed');
  const [hovered, setHovered] = useState<{ pt: ParetoPoint; sx: number; sy: number } | null>(null);

  const groups = scoreGroups(report.providers, weights);
  const paretoPts = computeParetoPoints(report.providers, paretoMode);
  const okLanes = report.providers
    .filter(laneSuccessful)
    .sort((a, b) => (finiteNum(a.mean_total_ms) ?? Infinity) - (finiteNum(b.mean_total_ms) ?? Infinity));

  const maxLatencyMs = Math.max(
    1,
    ...okLanes.map((l) => {
      const ciHi =
        Array.isArray(l.ci95_total_ms) && l.ci95_total_ms.length === 2
          ? finiteNum(l.ci95_total_ms[1]) ?? 0
          : 0;
      return Math.max(finiteNum(l.p95_total_ms) ?? 0, finiteNum(l.mean_total_ms) ?? 0, ciHi);
    }),
  );

  // Pareto SVG layout
  const W = 540;
  const H = 264;
  const PAD_L = 56;
  const PAD_R = 24;
  const PAD_T = 22;
  const PAD_B = 40;

  const minX = paretoPts.length > 0 ? Math.min(...paretoPts.map((p) => p.x)) * 0.86 : 0;
  const maxX = paretoPts.length > 0 ? Math.max(...paretoPts.map((p) => p.x)) * 1.12 || 1 : 1;
  const minY = paretoPts.length > 0 ? Math.min(0, Math.min(...paretoPts.map((p) => p.y)) * 0.9) : 0;
  const maxY = paretoPts.length > 0 ? Math.max(...paretoPts.map((p) => p.y)) * 1.14 || 1 : 1;
  const spanX = Math.max(maxX - minX, 1e-6);
  const spanY = Math.max(maxY - minY, 1e-6);
  const sx = (x: number) => PAD_L + ((x - minX) / spanX) * (W - PAD_L - PAD_R);
  const sy = (y: number) => H - PAD_B - ((y - minY) / spanY) * (H - PAD_T - PAD_B);

  const frontierLine = paretoPts
    .filter((p) => p.frontier)
    .sort((a, b) => a.x - b.x)
    .map((p) => `${sx(p.x).toFixed(1)},${sy(p.y).toFixed(1)}`)
    .join(' ');

  return (
    <section className="grid grid-cols-1 xl:grid-cols-12 gap-3">
      {/* Left 5 cols: Multi-Objective Podium & Weight Sliders */}
      <div className="xl:col-span-5 panel-surface rounded-xl p-4 flex flex-col gap-3.5">
        <div className="flex items-center justify-between gap-2 flex-wrap">
          <span className="inline-flex items-center gap-1.5 text-xs font-semibold uppercase tracking-wider text-primary">
            <SlidersHorizontal className="w-3.5 h-3.5 text-blue-400" />
            Decision Weights &amp; Podium
          </span>
          <div className="flex items-center gap-1">
            {[
              { label: 'Default', w: DEFAULT_WEIGHTS },
              {
                label: 'Speed',
                w: { ttfb: 40, tps: 45, p95: 15, task: 0, cost: 0, cost_per_pass: 0 },
              },
              {
                label: '$/pass',
                w: { ttfb: 15, tps: 20, p95: 10, task: 25, cost: 0, cost_per_pass: 40 },
              },
            ].map((preset) => (
              <button
                key={preset.label}
                type="button"
                onClick={() => onChangeWeights(preset.w)}
                className="px-2 py-0.5 rounded text-[11px] font-medium panel-elevated hover:border-blue-500/50 text-secondary hover:text-primary cursor-pointer"
              >
                {preset.label}
              </button>
            ))}
          </div>
        </div>

        {/* Live Ranked Podium */}
        <div className="flex flex-col gap-2">
          {groups.length === 0 ? (
            <div className="text-xs text-muted py-3 text-center panel-elevated rounded-lg">
              Need at least 2 successful lanes for composite podium scoring
            </div>
          ) : (
            groups.map((group) => (
              <div key={group.variant || 'default'} className="flex flex-col gap-1.5">
                {group.variant && (
                  <div className="text-[10px] font-mono uppercase tracking-wider text-blue-400">
                    Variant: {group.variant}
                  </div>
                )}
                {group.lanes.map((lane, idx) => (
                  <div
                    key={`${group.variant}-${lane.name}-${lane.model}`}
                    className={`flex items-center justify-between gap-3 px-3 py-2 rounded-lg border ${
                      idx === 0
                        ? 'bg-emerald-500/[0.08] border-emerald-500/35'
                        : 'panel-elevated border-subtle'
                    }`}
                  >
                    <div className="flex items-center gap-2.5 min-w-0 flex-1">
                      <span
                        className={`w-5 h-5 rounded text-[11px] font-mono font-bold flex items-center justify-center shrink-0 ${
                          idx === 0
                            ? 'bg-emerald-500/20 text-emerald-400'
                            : idx === 1
                              ? 'bg-sky-500/15 text-sky-400'
                              : 'bg-[var(--surface-3)] text-muted'
                        }`}
                      >
                        {idx + 1}
                      </span>
                      <div className="min-w-0 flex-1">
                        <div className="flex items-center gap-1.5 min-w-0">
                          <span className="text-xs font-mono font-semibold text-primary truncate">
                            {lane.name}
                          </span>
                          <span className="text-[10.5px] font-mono text-muted truncate">
                            {lane.model}
                          </span>
                        </div>
                        <div className="flex items-center gap-2 text-[10.5px] font-mono tabular-nums text-secondary mt-0.5">
                          <span>{lane.goodput.toFixed(0)} tok/s</span>
                          <span className="text-muted">·</span>
                          <span className="text-amber-400/90">TTFT {fmtMs(lane.ttfb)}</span>
                        </div>
                      </div>
                    </div>
                    <div className="text-right shrink-0">
                      <div
                        className={`text-sm font-mono font-bold tabular-nums ${
                          idx === 0 ? 'text-emerald-400' : 'text-sky-400'
                        }`}
                      >
                        {lane.score.toFixed(1)}
                      </div>
                      <div className="text-[10px] font-mono text-muted">/ 100</div>
                    </div>
                  </div>
                ))}
              </div>
            ))
          )}
        </div>

        {/* Sliders */}
        <div className="pt-2 border-t border-subtle grid grid-cols-1 gap-2">
          {SLIDER_SPECS.map(({ key, label }) => (
            <div key={key} className="grid grid-cols-[84px_1fr_32px] items-center gap-2.5 text-xs">
              <span className="text-secondary text-[11px] font-medium">{label}</span>
              <input
                type="range"
                min={0}
                max={100}
                value={weights[key]}
                onChange={(e) =>
                  onChangeWeights({ ...weights, [key]: parseFloat(e.target.value) || 0 })
                }
                aria-label={`${label} weight`}
                className="telemetry-range w-full"
              />
              <span className="text-right font-mono text-[11px] tabular-nums text-muted">
                {weights[key]}
              </span>
            </div>
          ))}
        </div>
      </div>

      {/* Right 7 cols: Pareto Frontier + Latency Breakdown & 95% CI Whiskers */}
      <div className="xl:col-span-7 flex flex-col gap-3">
        {/* Pareto Frontier Card */}
        <div className="panel-surface rounded-xl p-4 flex flex-col gap-2.5">
          <div className="flex items-center justify-between gap-2 flex-wrap">
            <span className="inline-flex items-center gap-1.5 text-xs font-semibold uppercase tracking-wider text-primary">
              <Crosshair className="w-3.5 h-3.5 text-emerald-400" />
              Pareto Frontier
            </span>
            <div className="flex items-center gap-1 p-0.5 rounded-lg panel-elevated">
              <button
                type="button"
                onClick={() => setParetoMode('speed')}
                className={`px-2.5 py-1 rounded-md text-[11px] font-medium cursor-pointer transition-colors ${
                  paretoMode === 'speed'
                    ? 'bg-blue-500/20 text-blue-400'
                    : 'text-secondary hover:text-primary'
                }`}
              >
                TTFT vs Goodput
              </button>
              <button
                type="button"
                onClick={() => setParetoMode('value')}
                className={`px-2.5 py-1 rounded-md text-[11px] font-medium cursor-pointer transition-colors ${
                  paretoMode === 'value'
                    ? 'bg-blue-500/20 text-blue-400'
                    : 'text-secondary hover:text-primary'
                }`}
              >
                $/pass vs Accuracy
              </button>
            </div>
          </div>

          <div className="relative rounded-lg bg-[var(--surface-0)]/70 border border-subtle p-2">
            {paretoPts.length === 0 ? (
              <div className="h-[220px] flex items-center justify-center text-xs text-muted px-6 text-center">
                {paretoMode === 'value'
                  ? 'Run a priced and graded preset (or enable LLM Judge) to plot $/pass vs Pass Rate.'
                  : 'No successful lanes available to plot.'}
              </div>
            ) : (
              <>
                <svg viewBox={`0 0 ${W} ${H}`} className="w-full h-auto block">
                  <defs>
                    <radialGradient id="pareto-optimal-zone" cx="0%" cy="0%" r="85%">
                      <stop offset="0%" stopColor="#10b981" stopOpacity="0.12" />
                      <stop offset="100%" stopColor="#10b981" stopOpacity="0" />
                    </radialGradient>
                  </defs>
                  <rect
                    x={PAD_L}
                    y={PAD_T}
                    width={(W - PAD_L - PAD_R) * 0.52}
                    height={(H - PAD_T - PAD_B) * 0.54}
                    fill="url(#pareto-optimal-zone)"
                    rx="4"
                  />
                  <text
                    x={PAD_L + 8}
                    y={PAD_T + 14}
                    fill="#34d399"
                    fillOpacity="0.55"
                    fontSize="9"
                    fontWeight="600"
                    fontFamily="ui-monospace,Menlo,monospace"
                  >
                    OPTIMAL ZONE
                  </text>
                  {[0, 1, 2, 3, 4].map((i) => {
                    const y = PAD_T + (i / 4) * (H - PAD_T - PAD_B);
                    const val = maxY - (i / 4) * spanY;
                    return (
                      <g key={`gy-${i}`}>
                        <line
                          x1={PAD_L}
                          y1={y}
                          x2={W - PAD_R}
                          y2={y}
                          stroke="var(--border-subtle)"
                          strokeDasharray="3 3"
                        />
                        <text
                          x={PAD_L - 8}
                          y={y + 3.5}
                          textAnchor="end"
                          fill="var(--ink-muted)"
                          fontSize="10"
                          fontFamily="ui-monospace,Menlo,monospace"
                        >
                          {paretoMode === 'speed' ? val.toFixed(0) : `${val.toFixed(0)}%`}
                        </text>
                      </g>
                    );
                  })}

                  {[0, 1, 2, 3].map((i) => {
                    const x = PAD_L + (i / 3) * (W - PAD_L - PAD_R);
                    const val = minX + (i / 3) * spanX;
                    return (
                      <g key={`gx-${i}`}>
                        <line
                          x1={x}
                          y1={PAD_T}
                          x2={x}
                          y2={H - PAD_B}
                          stroke="var(--border-subtle)"
                          strokeDasharray="3 3"
                        />
                        <text
                          x={x}
                          y={H - PAD_B + 14}
                          textAnchor="middle"
                          fill="var(--ink-muted)"
                          fontSize="10"
                          fontFamily="ui-monospace,Menlo,monospace"
                        >
                          {paretoMode === 'speed' ? `${Math.round(val)}ms` : fmtUsd(val)}
                        </text>
                      </g>
                    );
                  })}

                  <text
                    x={PAD_L}
                    y={13}
                    textAnchor="start"
                    fill="var(--ink-muted)"
                    fontSize="10"
                    fontFamily="ui-monospace,Menlo,monospace"
                  >
                    {paretoMode === 'speed' ? 'Goodput (tok/s) ↑' : 'Task Accuracy (%) ↑'}
                  </text>

                  <text
                    x={W / 2}
                    y={H - 6}
                    textAnchor="middle"
                    fill="var(--ink-muted)"
                    fontSize="10"
                    fontFamily="ui-monospace,Menlo,monospace"
                  >
                    {paretoMode === 'speed'
                      ? 'Mean TTFT (ms)  ← faster first token'
                      : 'Cost per Correct Answer ($/pass)  ← cheaper'}
                  </text>

                  {/* Hover crosshairs */}
                  {hovered && (
                    <g>
                      <line
                        x1={hovered.sx}
                        y1={PAD_T}
                        x2={hovered.sx}
                        y2={H - PAD_B}
                        stroke="#3b82f6"
                        strokeOpacity="0.45"
                        strokeDasharray="3 3"
                      />
                      <line
                        x1={PAD_L}
                        y1={hovered.sy}
                        x2={W - PAD_R}
                        y2={hovered.sy}
                        stroke="#3b82f6"
                        strokeOpacity="0.45"
                        strokeDasharray="3 3"
                      />
                    </g>
                  )}

                  {frontierLine && paretoPts.filter((p) => p.frontier).length >= 2 && (
                    <polyline
                      points={frontierLine}
                      fill="none"
                      stroke="#10b981"
                      strokeWidth="2"
                      strokeDasharray="5 4"
                    />
                  )}

                  {paretoPts.map((pt, idx) => {
                    const cx = sx(pt.x);
                    const cy = sy(pt.y);
                    const color = pt.frontier ? '#10b981' : LANE_COLORS[idx % LANE_COLORS.length];
                    return (
                      <g key={`${pt.label}-${pt.model}-${idx}`}>
                        {pt.frontier && (
                          <circle
                            cx={cx}
                            cy={cy}
                            r={12}
                            fill="#10b981"
                            fillOpacity="0.14"
                            pointerEvents="none"
                          />
                        )}
                        <circle
                          cx={cx}
                          cy={cy}
                          r={pt.frontier ? 6.5 : 5}
                          fill={color}
                          stroke="var(--surface-1)"
                          strokeWidth="2"
                          className="cursor-pointer"
                          onMouseEnter={() => setHovered({ pt, sx: cx, sy: cy })}
                          onMouseLeave={() => setHovered(null)}
                        />
                        <text
                          x={cx + 9}
                          y={cy + 3.5}
                          fill="var(--ink-primary)"
                          fontSize="10.5"
                          fontFamily="ui-monospace,Menlo,monospace"
                          pointerEvents="none"
                        >
                          {pt.label.slice(0, 20)}
                        </text>
                      </g>
                    );
                  })}
                </svg>

                {hovered && (
                  <div className="absolute top-3 right-3 rounded-lg panel-surface border-blue-500/45 px-3 py-2 shadow-lg pointer-events-none max-w-[240px]">
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-xs font-mono font-semibold text-primary">
                        {hovered.pt.label}
                      </span>
                      {hovered.pt.frontier && (
                        <span className="text-[10px] font-mono px-1.5 py-0.5 rounded bg-emerald-500/15 text-emerald-400">
                          Pareto
                        </span>
                      )}
                    </div>
                    <div className="text-[11px] font-mono text-muted truncate">
                      {hovered.pt.model}
                    </div>
                    <div className="text-[11px] font-mono text-secondary mt-1 tabular-nums">
                      {paretoMode === 'speed'
                        ? `TTFT ${fmtMs(hovered.pt.x)} · ${hovered.pt.y.toFixed(1)} tok/s`
                        : `${fmtUsd(hovered.pt.x)}/pass · ${hovered.pt.y.toFixed(0)}% pass`}
                    </div>
                  </div>
                )}
              </>
            )}
          </div>
        </div>

        {/* Latency Breakdown + 95% CI Whisker Chart */}
        <div className="panel-surface rounded-xl p-4 flex flex-col gap-2.5">
          <div className="flex items-center justify-between gap-2 flex-wrap">
            <span className="inline-flex items-center gap-1.5 text-xs font-semibold uppercase tracking-wider text-primary">
              <BarChart3 className="w-3.5 h-3.5 text-amber-400" />
              Latency Decomposition &amp; 95% CI
            </span>
            <div className="flex items-center gap-3 text-[10.5px] font-mono text-muted">
              <span className="inline-flex items-center gap-1">
                <span className="w-2 h-2 rounded-xs bg-amber-400" /> TTFT
              </span>
              <span className="inline-flex items-center gap-1">
                <span className="w-2 h-2 rounded-xs bg-violet-500" /> Thinking
              </span>
              <span className="inline-flex items-center gap-1">
                <span className="w-2 h-2 rounded-xs bg-blue-500" /> Decode
              </span>
              <span className="inline-flex items-center gap-1">
                <span className="w-2 h-0.5 bg-[var(--ink-primary)]/75" /> 95% CI / p95
              </span>
            </div>
          </div>

          <div className="flex flex-col gap-2">
            {okLanes.map((lane) => {
              const label = laneDisplayName(lane, report.providers);
              const total = finiteNum(lane.mean_total_ms) ?? 0;
              const ttfb = Math.min(total, finiteNum(lane.mean_ttfb_ms) ?? 0);
              const think = Math.min(
                Math.max(0, total - ttfb),
                finiteNum(lane.thinking_ms_estimate) ?? 0,
              );
              const gen = Math.max(0, total - ttfb - think);
              const p95 = finiteNum(lane.p95_total_ms);
              const rawCi = lane.ci95_total_ms;
              const ciLo = Array.isArray(rawCi) && rawCi.length === 2 ? finiteNum(rawCi[0]) : null;
              const ciHi = Array.isArray(rawCi) && rawCi.length === 2 ? finiteNum(rawCi[1]) : null;
              const ci: [number, number] | null =
                ciLo !== null && ciHi !== null && ciHi > ciLo ? [ciLo, ciHi] : null;

              const toPct = (ms: number) => Math.min(100, Math.max(0, (ms / maxLatencyMs) * 100));

              return (
                <div
                  key={`lat-${lane.provider}-${lane.model}`}
                  className="grid grid-cols-[128px_1fr_92px] items-center gap-3 text-xs"
                >
                  <span className="font-mono text-[11.5px] text-primary truncate" title={lane.model}>
                    {label}
                  </span>
                  <div className="relative h-5 rounded bg-[var(--surface-2)] flex items-center">
                    <div className="h-3.5 rounded-xs overflow-hidden flex w-full">
                      <div
                        className="h-full bg-amber-400/90"
                        style={{ width: `${toPct(ttfb).toFixed(1)}%` }}
                        title={`TTFT: ${fmtMs(ttfb)}`}
                      />
                      {think > 0 && (
                        <div
                          className="h-full bg-violet-500/90"
                          style={{ width: `${toPct(think).toFixed(1)}%` }}
                          title={`Thinking (est.): ${fmtMs(think)}`}
                        />
                      )}
                      <div
                        className="h-full bg-blue-500/85"
                        style={{ width: `${toPct(gen).toFixed(1)}%` }}
                        title={`Decode: ${fmtMs(gen)}`}
                      />
                    </div>
                    {ci && ci[1] > ci[0] && (
                      <div
                        className="absolute h-3 border-x border-[var(--ink-primary)]/75 flex items-center pointer-events-none"
                        style={{
                          left: `${toPct(ci[0]).toFixed(1)}%`,
                          width: `${Math.max(0.8, toPct(ci[1]) - toPct(ci[0])).toFixed(1)}%`,
                        }}
                        title={`95% CI: ${fmtMs(ci[0])} – ${fmtMs(ci[1])}`}
                      >
                        <div className="w-full h-[1.5px] bg-[var(--ink-primary)]/70" />
                      </div>
                    )}
                    {p95 !== null && (
                      <div
                        className="absolute w-1.5 h-1.5 rotate-45 bg-rose-400 pointer-events-none"
                        style={{ left: `calc(${toPct(p95).toFixed(1)}% - 3px)` }}
                        title={`p95: ${fmtMs(p95)}`}
                      />
                    )}
                  </div>
                  <span className="text-right font-mono text-[11px] tabular-nums text-secondary">
                    {fmtMs(total)}
                  </span>
                </div>
              );
            })}
          </div>
        </div>
      </div>
    </section>
  );
}
