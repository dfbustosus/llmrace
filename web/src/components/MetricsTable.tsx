import { ArrowUpDown, Brain, Database, Table2 } from 'lucide-react';
import { useState } from 'react';
import {
  finiteNum,
  fmtMs,
  fmtTaskPass,
  fmtUsd,
  laneDisplayName,
  laneGoodput,
  laneTaskRate,
} from '../lib/scoring';
import type { RaceReport } from '../types';

interface MetricsTableProps {
  report: RaceReport;
}

type SortKey =
  | 'rank'
  | 'lane'
  | 'goodput'
  | 'ttfb'
  | 'p95'
  | 'itl'
  | 'pass'
  | 'cost'
  | 'cpp'
  | 'cache'
  | 'fail';

export function MetricsTable({ report }: MetricsTableProps) {
  const [sortKey, setSortKey] = useState<SortKey>('rank');
  const [sortAsc, setSortAsc] = useState(true);

  const maxGp = Math.max(1, ...report.providers.map(laneGoodput));

  const rows = report.providers.map((lane) => ({
    lane,
    name: laneDisplayName(lane, report.providers),
    goodput: laneGoodput(lane),
    ttfb: finiteNum(lane.mean_ttfb_ms),
    p95: finiteNum(lane.p95_total_ms),
    itl: finiteNum(lane.itl_p95_ms),
    pass: laneTaskRate(lane),
    cost: finiteNum(lane.cost_per_run_usd),
    cpp: finiteNum(lane.cost_per_pass_usd),
    cache: finiteNum(lane.cache_hit_rate),
    reasoning: finiteNum(lane.reasoning_tokens),
    fail: finiteNum(lane.failure_rate) ?? 0,
    failCount: Array.isArray(lane.failures) ? lane.failures.length : 0,
  }));

  rows.sort((a, b) => {
    const dir = sortAsc ? 1 : -1;
    if (sortKey === 'rank') return (b.goodput - a.goodput) * dir;
    if (sortKey === 'lane') return a.name.localeCompare(b.name) * dir;
    const va = a[sortKey];
    const vb = b[sortKey];
    if (va === null && vb === null) return 0;
    if (va === null) return 1;
    if (vb === null) return -1;
    return (va - vb) * dir;
  });

  const handleSort = (key: SortKey) => {
    if (sortKey === key) setSortAsc((v) => !v);
    else {
      setSortKey(key);
      setSortAsc(key !== 'goodput' && key !== 'pass' && key !== 'cache');
    }
  };

  const cols: Array<{ key: SortKey; label: string; align?: 'right' }> = [
    { key: 'rank', label: '#' },
    { key: 'lane', label: 'Lane / Model' },
    { key: 'goodput', label: 'Goodput', align: 'right' },
    { key: 'ttfb', label: 'TTFT', align: 'right' },
    { key: 'p95', label: 'p95', align: 'right' },
    { key: 'itl', label: 'ITL p95', align: 'right' },
    { key: 'pass', label: 'Pass', align: 'right' },
    { key: 'cost', label: 'Cost/run', align: 'right' },
    { key: 'cpp', label: '$/pass', align: 'right' },
    { key: 'cache', label: 'Cache / Think', align: 'right' },
    { key: 'fail', label: 'Err', align: 'right' },
  ];

  return (
    <section className="panel-surface rounded-xl p-4 flex flex-col gap-3">
      <div className="flex items-center justify-between gap-2">
        <span className="inline-flex items-center gap-1.5 text-xs font-semibold uppercase tracking-wider text-primary">
          <Table2 className="w-3.5 h-3.5 text-blue-400" />
          Full Telemetry Matrix
        </span>
        <span className="text-[11px] font-mono text-muted">click any header to sort</span>
      </div>

      <div className="overflow-x-auto">
        <table className="w-full border-collapse text-xs">
          <thead>
            <tr className="border-b border-subtle text-[11px] font-mono uppercase tracking-wider text-muted">
              {cols.map((col) => (
                <th
                  key={col.key}
                  onClick={() => handleSort(col.key)}
                  className={`py-2 px-2.5 font-semibold cursor-pointer select-none hover:text-primary whitespace-nowrap ${
                    col.align === 'right' ? 'text-right' : 'text-left'
                  }`}
                >
                  <span className="inline-flex items-center gap-1">
                    {col.label}
                    <ArrowUpDown className="w-2.5 h-2.5 opacity-50" />
                  </span>
                </th>
              ))}
            </tr>
          </thead>
          <tbody className="divide-y divide-[var(--border-subtle)]">
            {rows.map((row, idx) => {
              const gpPct = Math.min(100, (row.goodput / maxGp) * 100);
              const passText = fmtTaskPass(row.lane);
              return (
                <tr
                  key={`${row.name}-${row.lane.model}-${idx}`}
                  className="hover:bg-blue-500/[0.04] transition-colors"
                >
                  <td className="py-2.5 px-2.5 font-mono text-muted tabular-nums">{idx + 1}</td>
                  <td className="py-2.5 px-2.5">
                    <div className="font-mono font-semibold text-primary">{row.name}</div>
                    <div className="font-mono text-[10.5px] text-muted">{row.lane.model}</div>
                  </td>
                  <td className="py-2.5 px-2.5 text-right font-mono tabular-nums">
                    <div className="flex flex-col items-end gap-1">
                      <span className="font-semibold text-primary">
                        {row.goodput > 0 ? `${row.goodput.toFixed(1)} tok/s` : '—'}
                      </span>
                      <div className="w-20 h-1 rounded-full bg-[var(--surface-3)] overflow-hidden">
                        <div
                          className={`h-full rounded-full ${idx === 0 ? 'bg-emerald-400' : 'bg-blue-500'}`}
                          style={{ width: `${gpPct.toFixed(1)}%` }}
                        />
                      </div>
                    </div>
                  </td>
                  <td className="py-2.5 px-2.5 text-right font-mono tabular-nums text-amber-400">
                    {fmtMs(row.ttfb)}
                  </td>
                  <td className="py-2.5 px-2.5 text-right font-mono tabular-nums text-secondary">
                    {fmtMs(row.p95)}
                  </td>
                  <td className="py-2.5 px-2.5 text-right font-mono tabular-nums text-muted">
                    {fmtMs(row.itl)}
                  </td>
                  <td className="py-2.5 px-2.5 text-right font-mono tabular-nums">
                    {passText === '—' ? (
                      <span className="text-muted">—</span>
                    ) : (
                      <span
                        className={`px-1.5 py-0.5 rounded text-[11px] font-semibold ${
                          row.pass !== null && row.pass < 1
                            ? 'bg-rose-500/15 text-rose-400'
                            : 'bg-emerald-500/15 text-emerald-400'
                        }`}
                      >
                        {passText}
                      </span>
                    )}
                  </td>
                  <td className="py-2.5 px-2.5 text-right font-mono tabular-nums text-secondary">
                    {fmtUsd(row.cost)}
                  </td>
                  <td className="py-2.5 px-2.5 text-right font-mono tabular-nums font-semibold text-primary">
                    {fmtUsd(row.cpp)}
                  </td>
                  <td className="py-2.5 px-2.5 text-right font-mono tabular-nums">
                    <div className="inline-flex items-center justify-end gap-1.5">
                      {row.cache !== null && (
                        <span className="inline-flex items-center gap-0.5 px-1.5 py-0.5 rounded bg-cyan-500/10 text-cyan-400 text-[10.5px]">
                          <Database className="w-2.5 h-2.5" />
                          {Math.round(row.cache * 100)}%
                        </span>
                      )}
                      {row.reasoning !== null && row.reasoning > 0 && (
                        <span className="inline-flex items-center gap-0.5 px-1.5 py-0.5 rounded bg-violet-500/15 text-violet-300 text-[10.5px]">
                          <Brain className="w-2.5 h-2.5" />
                          {Math.round(row.reasoning)}
                        </span>
                      )}
                      {row.cache === null && !(row.reasoning && row.reasoning > 0) && (
                        <span className="text-muted">—</span>
                      )}
                    </div>
                  </td>
                  <td className="py-2.5 px-2.5 text-right font-mono tabular-nums">
                    {row.failCount > 0 ? (
                      <span className="text-rose-400 font-semibold">{row.failCount}</span>
                    ) : (
                      <span className="text-muted">0</span>
                    )}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    </section>
  );
}
