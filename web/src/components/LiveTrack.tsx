import {
  ArrowDownWideNarrow,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Gauge,
  Radio,
  TriangleAlert,
} from 'lucide-react';
import { useEffect, useState } from 'react';
import { fmtMs, LANE_COLORS } from '../lib/scoring';
import type { LaneLiveState } from '../types';

interface LiveTrackProps {
  lanes: LaneLiveState[];
  phase: string;
  isShowcase: boolean;
}

function MiniSparkline({ points, color }: { points: number[]; color: string }) {
  if (points.length < 2) {
    return <div className="w-20 h-6 rounded bg-[var(--surface-3)]/50" />;
  }
  const max = Math.max(1, ...points);
  const w = 80;
  const h = 24;
  const coords = points
    .map((v, i) => {
      const x = (i / (points.length - 1)) * w;
      const y = h - 2 - (v / max) * (h - 4);
      return `${x.toFixed(1)},${y.toFixed(1)}`;
    })
    .join(' ');
  return (
    <svg viewBox={`0 0 ${w} ${h}`} className="w-20 h-6 shrink-0 overflow-visible">
      <polyline
        points={coords}
        fill="none"
        stroke={color}
        strokeWidth="1.75"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

export function LiveTrack({ lanes, phase, isShowcase }: LiveTrackProps) {
  const [sortByLeader, setSortByLeader] = useState(true);
  const [expanded, setExpanded] = useState(phase !== 'complete');

  useEffect(() => {
    setExpanded(phase !== 'complete');
  }, [phase]);

  const ordered = sortByLeader
    ? [...lanes].sort((a, b) => {
        const aErr = a.error ? 1 : 0;
        const bErr = b.error ? 1 : 0;
        if (aErr !== bErr) return aErr - bErr;
        if (a.finished !== b.finished) return a.finished ? -1 : 1;
        return (b.live_tps || 0) - (a.live_tps || 0);
      })
    : lanes;

  const maxTps = Math.max(1, ...lanes.map((l) => l.live_tps || 0));
  const doneCount = lanes.filter((l) => l.finished && !l.error).length;
  const leader = ordered.find((l) => !l.error);

  return (
    <section className="panel-surface rounded-xl px-4 py-3 flex flex-col gap-3">
      <div className="flex items-center justify-between gap-2 flex-wrap">
        <div className="flex items-center gap-2 flex-wrap">
          <Radio
            className={`w-4 h-4 ${
              phase === 'complete'
                ? 'text-emerald-400'
                : phase === 'cancelled'
                  ? 'text-amber-400'
                  : 'text-emerald-400 animate-pulse'
            }`}
          />
          <h2 className="text-xs font-semibold uppercase tracking-wider text-primary">
            Live Telemetry Track
          </h2>
          <span className="px-2 py-0.5 rounded-full text-[11px] font-mono bg-blue-500/15 text-blue-400 border border-blue-500/30">
            {phase === 'judging'
              ? 'Judge grading responses'
              : phase === 'complete'
                ? 'Finished'
                : phase === 'cancelled'
                  ? 'Stopped'
                  : 'Streaming'}
          </span>
          {isShowcase && (
            <span className="px-2 py-0.5 rounded-full text-[10px] font-mono bg-violet-500/15 text-violet-300 border border-violet-500/30">
              Simulated Showcase
            </span>
          )}
          {!expanded && leader && (
            <span className="text-[11px] font-mono text-secondary tabular-nums">
              {doneCount}/{lanes.length} done · leader{' '}
              <strong className="text-primary">{leader.provider}</strong>{' '}
              {(leader.live_tps || 0).toFixed(1)} tok/s · TTFT {fmtMs(leader.ttfb_ms)}
            </span>
          )}
        </div>

        <div className="flex items-center gap-1.5">
          {expanded && (
            <button
              type="button"
              onClick={() => setSortByLeader((v) => !v)}
              className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-md text-[11px] font-medium panel-elevated text-secondary hover:text-primary cursor-pointer"
            >
              <ArrowDownWideNarrow className="w-3.5 h-3.5" />
              <span>{sortByLeader ? 'Sorted: Leader First' : 'Sorted: Lane Order'}</span>
            </button>
          )}
          <button
            type="button"
            onClick={() => setExpanded((v) => !v)}
            className="inline-flex items-center gap-1 px-2.5 py-1 rounded-md text-[11px] font-medium panel-elevated text-secondary hover:text-primary cursor-pointer"
          >
            {expanded ? (
              <>
                <ChevronUp className="w-3.5 h-3.5" />
                <span>Compact</span>
              </>
            ) : (
              <>
                <ChevronDown className="w-3.5 h-3.5" />
                <span>Replay Lanes</span>
              </>
            )}
          </button>
        </div>
      </div>

      {expanded && (
        <div className="flex flex-col gap-2.5">
        {ordered.map((lane, idx) => {
          const color = lane.error
            ? '#f43f5e'
            : lane.finished
              ? '#10b981'
              : LANE_COLORS[idx % LANE_COLORS.length];
          const progressPct = lane.finished
            ? 100
            : lane.error
              ? 100
              : Math.min(
                  96,
                  Math.max(
                    6,
                    ((lane.rounds_done || 0) / Math.max(1, lane.expected_rounds || 1)) * 78 +
                      Math.min(20, (lane.tokens || 0) / 4),
                  ),
                );
          const ttfbShare =
            lane.ttfb_ms && lane.elapsed_ms > 0
              ? Math.min(60, (lane.ttfb_ms / lane.elapsed_ms) * progressPct)
              : 0;
          const genShare = Math.max(0, progressPct - ttfbShare);

          return (
            <div
              key={`${lane.provider}-${lane.model}`}
              className="rounded-lg panel-elevated p-3 flex flex-col gap-2"
            >
              <div className="flex items-center justify-between gap-3 flex-wrap">
                <div className="flex items-center gap-2 min-w-0">
                  <span
                    className="w-5 h-5 rounded text-[11px] font-mono font-bold flex items-center justify-center shrink-0"
                    style={{ backgroundColor: `${color}22`, color }}
                  >
                    {idx + 1}
                  </span>
                  <div className="min-w-0">
                    <span className="font-mono text-xs font-semibold text-primary">
                      {lane.provider}
                    </span>
                    <span className="font-mono text-xs text-muted"> / {lane.model}</span>
                  </div>
                </div>

                <div className="flex items-center gap-3 flex-wrap">
                  <MiniSparkline points={lane.tps_history ?? []} color={color} />
                  <div className="flex items-center gap-2 text-[11px] font-mono tabular-nums">
                    <span className="px-2 py-0.5 rounded bg-amber-500/10 text-amber-400 border border-amber-500/25">
                      TTFT {fmtMs(lane.ttfb_ms)}
                    </span>
                    <span className="px-2 py-0.5 rounded bg-blue-500/10 text-blue-400 border border-blue-500/25 inline-flex items-center gap-1">
                      <Gauge className="w-3 h-3" />
                      {(lane.live_tps || 0).toFixed(1)} tok/s
                    </span>
                    <span className="text-secondary">
                      {lane.tokens} tok · {fmtMs(lane.elapsed_ms)}
                    </span>
                    {lane.error ? (
                      <span className="inline-flex items-center gap-1 text-rose-400 font-semibold">
                        <TriangleAlert className="w-3.5 h-3.5" /> ERR
                      </span>
                    ) : lane.finished ? (
                      <span className="inline-flex items-center gap-1 text-emerald-400 font-semibold">
                        <CheckCircle2 className="w-3.5 h-3.5" /> DONE
                      </span>
                    ) : (
                      <span className="text-muted">
                        r{Math.min(lane.expected_rounds, lane.rounds_done + 1)}/
                        {lane.expected_rounds}
                      </span>
                    )}
                  </div>
                </div>
              </div>

              {/* Dual-phase TTFT (amber) + generation (lane accent) telemetry bar */}
              <div className="h-2 rounded-full bg-[var(--surface-3)] overflow-hidden flex">
                {ttfbShare > 0 && (
                  <div
                    className="h-full bg-amber-400/90 transition-all duration-150"
                    style={{ width: `${ttfbShare.toFixed(1)}%` }}
                    title={`Prefill / TTFT: ${fmtMs(lane.ttfb_ms)}`}
                  />
                )}
                <div
                  className="h-full transition-all duration-150"
                  style={{
                    width: `${genShare.toFixed(1)}%`,
                    backgroundColor: color,
                    opacity: lane.live_tps > 0 ? 0.45 + 0.55 * (lane.live_tps / maxTps) : 0.85,
                  }}
                />
              </div>

              {lane.error ? (
                <div className="text-xs font-mono text-rose-400 bg-rose-500/10 border border-rose-500/25 rounded px-2.5 py-1.5">
                  {lane.error}
                </div>
              ) : (
                lane.preview && (
                  <pre className="m-0 text-[11px] font-mono text-secondary bg-[var(--surface-0)]/80 border border-subtle rounded px-2.5 py-1.5 whitespace-pre-wrap break-words max-h-16 overflow-y-auto">
                    {lane.preview}
                  </pre>
                )
              )}
            </div>
          );
        })}
        </div>
      )}
    </section>
  );
}
