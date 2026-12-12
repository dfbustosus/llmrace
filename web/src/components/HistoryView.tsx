import { Copy, Download, History, RefreshCw } from 'lucide-react';
import { downloadBlob } from '../lib/export';
import { finiteNum, fmtMs, fmtUsd, LANE_COLORS } from '../lib/scoring';
import type { HistoryRecord, HistoryResponse } from '../types';

interface HistoryViewProps {
  history: HistoryResponse | null;
  loading: boolean;
  isStandalone: boolean;
  onRefresh: () => void;
  onCopyYaml: (yaml: string) => void;
}

function TrendChart({
  title,
  records,
  getter,
}: {
  title: string;
  records: HistoryRecord[];
  getter: (r: HistoryRecord) => number | null;
}) {
  const byProv = new Map<string, Array<{ t: number; v: number }>>();
  for (const r of records) {
    const val = getter(r);
    if (val === null) continue;
    const list = byProv.get(r.provider);
    if (list) list.push({ t: r.timestamp_unix, v: val });
    else byProv.set(r.provider, [{ t: r.timestamp_unix, v: val }]);
  }

  const allPts = Array.from(byProv.values()).flat();
  if (allPts.length === 0) return null;

  const minT = Math.min(...allPts.map((a) => a.t));
  const maxT = Math.max(...allPts.map((a) => a.t));
  const minV = Math.min(...allPts.map((a) => a.v)) * 0.9;
  const maxV = Math.max(...allPts.map((a) => a.v)) * 1.1 || 1;
  const spanT = Math.max(1, maxT - minT);
  const spanV = Math.max(1e-6, maxV - minV);
  const W = 520;
  const H = 190;
  const P = 38;

  return (
    <div className="rounded-lg bg-[var(--surface-0)]/70 border border-subtle p-3 flex flex-col gap-2">
      <div className="text-[11px] font-mono font-semibold uppercase tracking-wider text-secondary">
        {title}
      </div>
      <svg viewBox={`0 0 ${W} ${H}`} className="w-full h-auto block">
        {[0, 1, 2, 3].map((i) => {
          const y = P + (i / 3) * (H - 2 * P);
          const v = maxV - (i / 3) * spanV;
          return (
            <g key={i}>
              <line
                x1={P}
                y1={y}
                x2={W - P}
                y2={y}
                stroke="var(--border-subtle)"
                strokeDasharray="3 3"
              />
              <text
                x={P - 6}
                y={y + 3}
                textAnchor="end"
                fill="var(--ink-muted)"
                fontSize="9.5"
                fontFamily="ui-monospace,Menlo,monospace"
              >
                {Math.round(v)}
              </text>
            </g>
          );
        })}
        {Array.from(byProv.entries()).map(([prov, pts], idx) => {
          const color = LANE_COLORS[idx % LANE_COLORS.length];
          const coords = pts.map((pt, i) => {
            const x =
              spanT === 1
                ? P + (i / Math.max(1, pts.length - 1)) * (W - 2 * P)
                : P + ((pt.t - minT) / spanT) * (W - 2 * P);
            const y = H - P - ((pt.v - minV) / spanV) * (H - 2 * P);
            return [x, y] as const;
          });
          return (
            <g key={prov}>
              {coords.length >= 2 && (
                <polyline
                  points={coords.map(([x, y]) => `${x.toFixed(1)},${y.toFixed(1)}`).join(' ')}
                  fill="none"
                  stroke={color}
                  strokeWidth="2"
                />
              )}
              {coords.map(([x, y], j) => (
                <circle key={j} cx={x.toFixed(1)} cy={y.toFixed(1)} r="3" fill={color} />
              ))}
              <text
                x={P + idx * 96}
                y={16}
                fill={color}
                fontSize="10"
                fontFamily="ui-monospace,Menlo,monospace"
              >
                ● {prov.slice(0, 12)}
              </text>
            </g>
          );
        })}
      </svg>
    </div>
  );
}

export function HistoryView({
  history,
  loading,
  isStandalone,
  onRefresh,
  onCopyYaml,
}: HistoryViewProps) {
  return (
    <div className="max-w-[1320px] mx-auto px-4 py-5 flex flex-col gap-4">
      <section className="panel-surface rounded-xl p-4 flex flex-col gap-4">
        <div className="flex items-center justify-between gap-3 flex-wrap">
          <div>
            <div className="flex items-center gap-2">
              <h1 className="text-sm font-semibold text-primary flex items-center gap-2">
                <History className="w-4 h-4 text-blue-400" />
                <span>Recorded History, Drift Trends &amp; LiteLLM Router Export</span>
              </h1>
              {isStandalone && (
                <span className="px-2 py-0.5 rounded-full text-[10px] font-mono bg-violet-500/15 text-violet-300 border border-violet-500/30">
                  Simulated Sample History
                </span>
              )}
            </div>
            <p className="text-xs text-secondary mt-0.5">
              Powered by local <code className="font-mono text-primary">--record</code> history (
              {history?.storage ?? 'jsonl'}) — zero raw secrets ever emitted in LiteLLM configs.
            </p>
          </div>

          <div className="flex items-center gap-2">
            <span className="px-2.5 py-1 rounded-md text-[11px] font-mono panel-elevated text-secondary">
              {history?.total_count ?? 0} record(s)
            </span>
            {!isStandalone && (
              <button
                type="button"
                onClick={onRefresh}
                disabled={loading}
                className="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg panel-elevated hover:border-blue-500/50 text-xs font-medium text-secondary hover:text-primary cursor-pointer"
              >
                <RefreshCw className={`w-3.5 h-3.5 ${loading ? 'animate-spin' : ''}`} />
                <span>Refresh</span>
              </button>
            )}
            {history && history.records.length > 0 && (
              <>
                <button
                  type="button"
                  onClick={() => onCopyYaml(history.litellm_yaml)}
                  className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-blue-600 hover:bg-blue-500 text-white text-xs font-semibold cursor-pointer"
                >
                  <Copy className="w-3.5 h-3.5" />
                  <span>Copy LiteLLM YAML</span>
                </button>
                <button
                  type="button"
                  onClick={() =>
                    downloadBlob(
                      new Blob([history.litellm_yaml], { type: 'text/yaml;charset=utf-8' }),
                      'litellm_config.yaml',
                    )
                  }
                  className="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg panel-elevated hover:border-blue-500/50 text-xs font-medium text-secondary hover:text-primary cursor-pointer"
                >
                  <Download className="w-3.5 h-3.5" />
                  <span>Save YAML</span>
                </button>
              </>
            )}
          </div>
        </div>

        {!history || history.records.length === 0 ? (
          <div className="py-12 text-center text-xs text-muted border border-dashed border-subtle rounded-xl px-6">
            {isStandalone
              ? 'Local history and LiteLLM router export are available when running `llmrace --ui` on your machine.'
              : 'No recorded runs yet. Enable "Record to local history" in Advanced Controls (or run `llmrace ... --record`) to populate drift charts and auto-generate production LiteLLM router fallbacks.'}
          </div>
        ) : (
          <>
            <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
              <TrendChart
                title="Mean TTFT Drift (ms ↓)"
                records={history.records}
                getter={(r) => finiteNum(r.mean_ttfb_ms)}
              />
              <TrendChart
                title="Goodput Drift (tok/s ↑)"
                records={history.records}
                getter={(r) =>
                  finiteNum(r.goodput_tokens_per_sec) ?? finiteNum(r.mean_tokens_per_sec)
                }
              />
            </div>

            <div className="overflow-x-auto">
              <table className="w-full border-collapse text-xs">
                <thead>
                  <tr className="border-b border-subtle text-[11px] font-mono uppercase text-muted">
                    <th className="py-2 px-2.5 text-left">Provider</th>
                    <th className="py-2 px-2.5 text-left">Model</th>
                    <th className="py-2 px-2.5 text-right">Races</th>
                    <th className="py-2 px-2.5 text-right">Median TTFT</th>
                    <th className="py-2 px-2.5 text-right">Median Goodput</th>
                    <th className="py-2 px-2.5 text-right">Median Latency</th>
                    <th className="py-2 px-2.5 text-right">Pass</th>
                    <th className="py-2 px-2.5 text-right">Cost/run</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-[var(--border-subtle)] font-mono tabular-nums">
                  {history.profiles.map((p) => (
                    <tr key={`${p.provider}-${p.model}`} className="hover:bg-blue-500/[0.04]">
                      <td className="py-2 px-2.5 font-semibold text-primary">{p.provider}</td>
                      <td className="py-2 px-2.5 text-secondary">{p.model}</td>
                      <td className="py-2 px-2.5 text-right text-muted">{p.races}</td>
                      <td className="py-2 px-2.5 text-right text-amber-400">
                        {fmtMs(p.median_ttfb_ms)}
                      </td>
                      <td className="py-2 px-2.5 text-right text-emerald-400 font-semibold">
                        {(
                          finiteNum(p.median_goodput) ??
                          finiteNum(p.median_tokens_per_sec) ??
                          0
                        ).toFixed(1)}{' '}
                        tok/s
                      </td>
                      <td className="py-2 px-2.5 text-right text-secondary">
                        {fmtMs(p.median_latency_ms)}
                      </td>
                      <td className="py-2 px-2.5 text-right text-secondary">
                        {finiteNum(p.median_task_pass) !== null
                          ? `${Math.round((p.median_task_pass ?? 0) * 100)}%`
                          : '—'}
                      </td>
                      <td className="py-2 px-2.5 text-right text-secondary">
                        {fmtUsd(p.cost_per_run_usd)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>

            <div>
              <div className="text-[11px] font-mono uppercase tracking-wider text-muted mb-1.5">
                Generated Production LiteLLM Router Config
              </div>
              <pre className="m-0 rounded-lg bg-[var(--surface-0)] border border-subtle p-3 font-mono text-[11.5px] text-secondary overflow-x-auto max-h-64">
                {history.litellm_yaml}
              </pre>
            </div>
          </>
        )}
      </section>
    </div>
  );
}
