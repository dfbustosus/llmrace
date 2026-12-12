import {
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Code2,
  Scale,
  Wrench,
  XCircle,
} from 'lucide-react';
import { useState } from 'react';
import { finiteNum, fmtMs } from '../lib/scoring';
import type { LanePreviews, RoundPreview } from '../types';

interface PromptMatrixProps {
  previews: LanePreviews[];
}

function tryPrettyJson(raw: string): string {
  const trimmed = raw.trim();
  if (!(trimmed.startsWith('{') || trimmed.startsWith('['))) return raw;
  try {
    return JSON.stringify(JSON.parse(trimmed), null, 2);
  } catch {
    return raw;
  }
}

export function PromptMatrix({ previews }: PromptMatrixProps) {
  const [filter, setFilter] = useState<'all' | 'fail' | 'pass'>('all');
  const [expandedRound, setExpandedRound] = useState<number>(0);

  const maxRounds = Math.max(0, ...previews.map((p) => p.rounds.length));
  if (maxRounds === 0) return null;

  const roundIndexes = Array.from({ length: maxRounds }, (_, i) => i);

  const roundStatus = (rd: RoundPreview | undefined): 'pass' | 'fail' | 'ok' | 'none' => {
    if (!rd) return 'none';
    if (rd.task_ok === false || rd.judge_pass === false) return 'fail';
    if (rd.task_ok === true || rd.judge_pass === true) return 'pass';
    return 'ok';
  };

  return (
    <section className="panel-surface rounded-xl p-4 flex flex-col gap-3">
      <div className="flex items-center justify-between gap-2 flex-wrap">
        <span className="inline-flex items-center gap-1.5 text-xs font-semibold uppercase tracking-wider text-primary">
          <Code2 className="w-3.5 h-3.5 text-violet-400" />
          Prompt × Model Output &amp; Judge Diff Inspector
        </span>

        <div className="flex items-center gap-1 p-0.5 rounded-lg panel-elevated">
          {(['all', 'fail', 'pass'] as const).map((mode) => (
            <button
              key={mode}
              type="button"
              onClick={() => setFilter(mode)}
              className={`px-2.5 py-1 rounded-md text-[11px] font-medium cursor-pointer transition-colors ${
                filter === mode
                  ? 'bg-blue-500/20 text-blue-400'
                  : 'text-secondary hover:text-primary'
              }`}
            >
              {mode === 'all' ? 'All rounds' : mode === 'fail' ? 'Failures only' : 'Passes only'}
            </button>
          ))}
        </div>
      </div>

      {/* Compact Matrix Overview */}
      <div className="overflow-x-auto">
        <table className="w-full border-collapse text-xs">
          <thead>
            <tr className="border-b border-subtle text-[11px] font-mono text-muted">
              <th className="py-1.5 px-2.5 text-left">Round / Prompt</th>
              {previews.map((lane) => (
                <th
                  key={`mh-${lane.provider}-${lane.model}`}
                  title={`${lane.provider} / ${lane.model}`}
                  className="py-1.5 px-2.5 text-left whitespace-nowrap"
                >
                  {lane.provider}
                  <span className="text-[10px] opacity-70">
                    {' '}
                    · {lane.model.length > 18 ? `${lane.model.slice(0, 17)}…` : lane.model}
                  </span>
                </th>
              ))}
            </tr>
          </thead>
          <tbody className="divide-y divide-[var(--border-subtle)]">
            {roundIndexes.map((idx) => {
              const promptId =
                previews.map((l) => l.rounds[idx]?.prompt_id).find((s) => Boolean(s)) ||
                `round-${idx + 1}`;
              const statuses = previews.map((l) => roundStatus(l.rounds[idx]));
              if (filter === 'fail' && !statuses.includes('fail')) return null;
              if (filter === 'pass' && !statuses.includes('pass')) return null;

              const isOpen = expandedRound === idx;
              return (
                <tr
                  key={`mrow-${idx}`}
                  onClick={() => setExpandedRound(isOpen ? -1 : idx)}
                  className={`cursor-pointer transition-colors ${
                    isOpen ? 'bg-blue-500/[0.08]' : 'hover:bg-blue-500/[0.04]'
                  }`}
                >
                  <td className="py-2 px-2.5 font-mono text-primary whitespace-nowrap">
                    <span className="inline-flex items-center gap-1.5">
                      {isOpen ? (
                        <ChevronDown className="w-3.5 h-3.5 text-blue-400" />
                      ) : (
                        <ChevronRight className="w-3.5 h-3.5 text-muted" />
                      )}
                      <span>#{idx + 1}</span>
                      <span className="text-secondary">{promptId}</span>
                    </span>
                  </td>
                  {previews.map((lane, lIdx) => {
                    const rd = lane.rounds[idx];
                    const st = statuses[lIdx];
                    return (
                      <td
                        key={`mc-${idx}-${lane.provider}-${lane.model}`}
                        className="py-2 px-2.5 font-mono tabular-nums whitespace-nowrap"
                      >
                        {!rd ? (
                          <span className="text-muted">—</span>
                        ) : (
                          <span
                            className={`inline-flex items-center gap-1.5 px-2 py-0.5 rounded text-[11px] border ${
                              st === 'fail'
                                ? 'bg-rose-500/12 text-rose-400 border-rose-500/35'
                                : st === 'pass'
                                  ? 'bg-emerald-500/12 text-emerald-400 border-emerald-500/35'
                                  : 'panel-elevated text-secondary border-subtle'
                            }`}
                          >
                            {st === 'fail' ? (
                              <XCircle className="w-3 h-3" />
                            ) : st === 'pass' ? (
                              <CheckCircle2 className="w-3 h-3" />
                            ) : null}
                            <span>{fmtMs(rd.total_ms)}</span>
                          </span>
                        )}
                      </td>
                    );
                  })}
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>

      {/* Expanded Side-by-Side Diff Drawer */}
      {expandedRound >= 0 && expandedRound < maxRounds && (
        <div className="pt-2 border-t border-subtle">
          <div className="text-[11px] font-mono uppercase tracking-wider text-muted mb-2.5">
            Side-by-Side Diff — Round #{expandedRound + 1}
          </div>
          <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
            {previews.map((lane) => {
              const rd = lane.rounds[expandedRound];
              if (!rd) return null;
              const st = roundStatus(rd);
              if (filter === 'fail' && st !== 'fail') return null;
              if (filter === 'pass' && st !== 'pass') return null;

              const total = Math.max(1, finiteNum(rd.total_ms) ?? 1);
              const ttfbPct = Math.min(100, Math.max(0, ((finiteNum(rd.ttfb_ms) ?? 0) / total) * 100));

              return (
                <div
                  key={`diff-${lane.provider}-${lane.model}-${expandedRound}`}
                  className={`rounded-lg p-3 flex flex-col gap-2 border ${
                    st === 'fail'
                      ? 'bg-rose-500/[0.04] border-rose-500/40'
                      : st === 'pass'
                        ? 'bg-emerald-500/[0.03] border-emerald-500/35'
                        : 'panel-elevated border-subtle'
                  }`}
                >
                  <div className="flex items-center justify-between gap-2">
                    <div className="font-mono text-xs font-semibold text-primary truncate">
                      {lane.provider}
                      <span className="text-muted font-normal"> · {lane.model}</span>
                    </div>
                    <span
                      className={`px-2 py-0.5 rounded-full text-[10px] font-mono font-bold uppercase ${
                        st === 'fail'
                          ? 'bg-rose-500/15 text-rose-400'
                          : st === 'pass'
                            ? 'bg-emerald-500/15 text-emerald-400'
                            : 'bg-[var(--surface-3)] text-muted'
                      }`}
                    >
                      {st}
                    </span>
                  </div>

                  {/* TTFT vs Decode Waterfall */}
                  <div className="flex items-center justify-between text-[11px] font-mono text-muted tabular-nums">
                    <span>
                      TTFT {fmtMs(rd.ttfb_ms)} · Total {fmtMs(rd.total_ms)}
                    </span>
                    {rd.stutters > 0 && (
                      <span className="text-amber-400">{rd.stutters} stutter(s)</span>
                    )}
                  </div>
                  <div className="h-1.5 rounded-full bg-[var(--surface-3)] overflow-hidden flex">
                    <div
                      className="h-full bg-amber-400"
                      style={{ width: `${ttfbPct.toFixed(1)}%` }}
                    />
                    <div
                      className="h-full bg-blue-500"
                      style={{ width: `${(100 - ttfbPct).toFixed(1)}%` }}
                    />
                  </div>

                  {rd.tool_name && (
                    <div className="rounded bg-blue-500/10 border border-blue-500/30 px-2.5 py-1.5 font-mono text-[11px] text-blue-300 flex flex-col gap-1">
                      <span className="inline-flex items-center gap-1 font-semibold">
                        <Wrench className="w-3 h-3" /> {rd.tool_name}
                      </span>
                      {rd.tool_args && (
                        <pre className="m-0 text-[10.5px] whitespace-pre-wrap break-all opacity-90">
                          {tryPrettyJson(rd.tool_args)}
                        </pre>
                      )}
                    </div>
                  )}

                  {rd.text && (
                    <pre className="m-0 rounded bg-[var(--surface-0)] border border-subtle p-2.5 font-mono text-[11.5px] text-primary whitespace-pre-wrap break-words max-h-44 overflow-y-auto">
                      {tryPrettyJson(rd.text)}
                    </pre>
                  )}

                  {(rd.judge_reason || finiteNum(rd.judge_score) !== null) && (
                    <div className="rounded bg-violet-500/10 border border-violet-500/30 px-2.5 py-1.5 text-[11px] text-violet-200 flex items-start gap-1.5">
                      <Scale className="w-3.5 h-3.5 text-violet-400 shrink-0 mt-0.5" />
                      <span>
                        {finiteNum(rd.judge_score) !== null && (
                          <strong className="font-mono mr-1.5">
                            Judge {rd.judge_score?.toFixed(2)}:
                          </strong>
                        )}
                        {rd.judge_reason}
                      </span>
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        </div>
      )}
    </section>
  );
}
