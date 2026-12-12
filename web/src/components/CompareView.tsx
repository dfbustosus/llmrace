import {
  CheckCircle2,
  GitCompareArrows,
  ShieldAlert,
  ShieldCheck,
  Sparkles,
  Upload,
} from 'lucide-react';
import { useRef, useState } from 'react';
import { compareReports, fmtMs } from '../lib/scoring';
import { SHOWCASE_BASELINE, SHOWCASE_REPORT } from '../lib/showcase';
import type { RaceReport } from '../types';

interface CompareViewProps {
  currentReport: RaceReport | null;
  onParseFile: (file: File) => Promise<RaceReport>;
}

function fmtDeltaPct(v: number | null, lowerIsBetter: boolean): { text: string; cls: string } {
  if (v === null) return { text: '—', cls: 'text-muted' };
  const sign = v > 0 ? '+' : '';
  const bad = lowerIsBetter ? v > 5 : v < -5;
  const good = lowerIsBetter ? v < -5 : v > 5;
  return {
    text: `${sign}${v.toFixed(1)}%`,
    cls: bad ? 'text-rose-400 font-semibold' : good ? 'text-emerald-400 font-semibold' : 'text-secondary',
  };
}

export function CompareView({ currentReport, onParseFile }: CompareViewProps) {
  const [baseline, setBaseline] = useState<RaceReport | null>(null);
  const [candidate, setCandidate] = useState<RaceReport | null>(currentReport);
  const [thresholdPct, setThresholdPct] = useState(15);
  const [error, setError] = useState<string | null>(null);
  const baseInputRef = useRef<HTMLInputElement>(null);
  const candInputRef = useRef<HTMLInputElement>(null);

  const loadSlot = async (slot: 'base' | 'cand', file: File) => {
    setError(null);
    try {
      const parsed = await onParseFile(file);
      if (slot === 'base') setBaseline(parsed);
      else setCandidate(parsed);
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Failed parsing report JSON');
    }
  };

  const summary =
    baseline && candidate ? compareReports(baseline, candidate, thresholdPct) : null;

  return (
    <div className="max-w-[1320px] mx-auto px-4 py-5 flex flex-col gap-4">
      <div className="panel-surface rounded-xl p-4 flex items-center justify-between gap-4 flex-wrap">
        <div>
          <h1 className="text-sm font-semibold text-primary flex items-center gap-2">
            <GitCompareArrows className="w-4 h-4 text-blue-400" />
            <span>CI Baseline Regression Diff Workbench</span>
          </h1>
          <p className="text-xs text-secondary mt-0.5">
            Compare a committed baseline JSON report against a candidate run — mirrors{' '}
            <code className="font-mono text-primary">llmrace --compare a.json,b.json --gate</code>{' '}
            entirely client-side.
          </p>
        </div>

        <div className="flex items-center gap-2 flex-wrap">
          <label className="flex items-center gap-2 text-xs text-secondary panel-elevated px-2.5 py-1.5 rounded-lg">
            <span>Max regression</span>
            <input
              type="number"
              min={1}
              max={200}
              value={thresholdPct}
              onChange={(e) => setThresholdPct(Math.max(1, parseInt(e.target.value, 10) || 15))}
              className="w-14 bg-transparent font-mono text-primary text-right outline-none"
            />
            <span className="font-mono text-muted">%</span>
          </label>
          <button
            type="button"
            onClick={() => {
              setBaseline(SHOWCASE_BASELINE);
              setCandidate(SHOWCASE_REPORT);
              setError(null);
            }}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-blue-600/15 hover:bg-blue-600/25 text-blue-400 border border-blue-500/35 text-xs font-semibold cursor-pointer"
          >
            <Sparkles className="w-3.5 h-3.5" />
            <span>Load Sample Regression Diff</span>
          </button>
        </div>
      </div>

      {error && (
        <div className="rounded-lg bg-rose-500/10 border border-rose-500/35 px-3.5 py-2.5 text-xs text-rose-400">
          {error}
        </div>
      )}

      {/* Two File Drop Slots */}
      <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
        {[
          {
            slot: 'base' as const,
            title: 'Baseline Report (main branch)',
            report: baseline,
            ref: baseInputRef,
          },
          {
            slot: 'cand' as const,
            title: 'Candidate Report (PR / current)',
            report: candidate,
            ref: candInputRef,
          },
        ].map(({ slot, title, report, ref }) => (
          <div
            key={slot}
            onClick={() => ref.current?.click()}
            className="panel-surface rounded-xl p-4 border-dashed border-strong hover:border-blue-500/60 cursor-pointer transition-colors flex items-center justify-between gap-3"
          >
            <input
              ref={ref}
              type="file"
              accept=".json,application/json"
              className="hidden"
              onChange={(e) => {
                const file = e.target.files?.[0];
                if (file) void loadSlot(slot, file);
                e.target.value = '';
              }}
            />
            <div className="min-w-0">
              <div className="text-xs font-semibold text-primary">{title}</div>
              {report ? (
                <div className="text-[11px] font-mono text-emerald-400 mt-1 flex items-center gap-1.5">
                  <CheckCircle2 className="w-3.5 h-3.5" />
                  <span>
                    {report.providers.length} lane(s)
                    {typeof report.request_sha256 === 'string' && report.request_sha256
                      ? ` · sha256:${report.request_sha256.slice(0, 10)}`
                      : ''}
                  </span>
                </div>
              ) : (
                <div className="text-xs text-muted mt-1">Click to select a race.json report</div>
              )}
            </div>
            <div className="flex items-center gap-1.5 shrink-0">
              {slot === 'cand' && currentReport && (
                <button
                  type="button"
                  onClick={(e) => {
                    e.stopPropagation();
                    setCandidate(currentReport);
                  }}
                  className="px-2.5 py-1 rounded-md text-[11px] font-medium panel-elevated hover:border-blue-500/50 text-blue-400 cursor-pointer"
                >
                  Use Current Race
                </button>
              )}
              <Upload className="w-4 h-4 text-muted" />
            </div>
          </div>
        ))}
      </div>

      {/* Verdict & Table */}
      {summary && (
        <section className="panel-surface rounded-xl p-4 flex flex-col gap-3">
          <div className="flex items-center justify-between gap-3 flex-wrap">
            <div className="flex items-center gap-2">
              {summary.passed ? (
                <span className="inline-flex items-center gap-1.5 px-3 py-1 rounded-full text-xs font-mono font-semibold bg-emerald-500/15 text-emerald-400 border border-emerald-500/35">
                  <ShieldCheck className="w-4 h-4" /> CI GATE PASSED — 0 REGRESSIONS
                </span>
              ) : (
                <span className="inline-flex items-center gap-1.5 px-3 py-1 rounded-full text-xs font-mono font-semibold bg-rose-500/15 text-rose-400 border border-rose-500/35">
                  <ShieldAlert className="w-4 h-4" />{' '}
                  {summary.regressedCount > 0
                    ? `CI GATE FAILED — ${summary.regressedCount} LANE(S) REGRESSED`
                    : 'CI GATE FAILED — REQUEST HASH MISMATCH'}
                </span>
              )}
              {summary.requestHashMatch === true && (
                <span className="px-2 py-0.5 rounded-full text-[11px] font-mono panel-elevated text-emerald-400">
                  request_sha256 verified identical
                </span>
              )}
              {summary.requestHashMatch === false && (
                <span className="px-2 py-0.5 rounded-full text-[11px] font-mono bg-rose-500/15 text-rose-400">
                  request_sha256 mismatch (prompts changed)
                </span>
              )}
            </div>
          </div>

          <div className="overflow-x-auto">
            <table className="w-full border-collapse text-xs">
              <thead>
                <tr className="border-b border-subtle text-[11px] font-mono uppercase text-muted">
                  <th className="py-2 px-2.5 text-left">Lane</th>
                  <th className="py-2 px-2.5 text-right">TTFT (Base → Cand)</th>
                  <th className="py-2 px-2.5 text-right">Δ TTFT</th>
                  <th className="py-2 px-2.5 text-right">p95 (Base → Cand)</th>
                  <th className="py-2 px-2.5 text-right">Δ p95</th>
                  <th className="py-2 px-2.5 text-right">Δ Goodput</th>
                  <th className="py-2 px-2.5 text-right">Δ Pass</th>
                  <th className="py-2 px-2.5 text-left">Gate Verdict</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[var(--border-subtle)] font-mono tabular-nums">
                {summary.rows.map((row) => {
                  const dt = fmtDeltaPct(row.deltaTtfbPct, true);
                  const dp = fmtDeltaPct(row.deltaP95Pct, true);
                  const dg = fmtDeltaPct(row.deltaGoodputPct, false);
                  return (
                    <tr key={row.key} className="hover:bg-blue-500/[0.04]">
                      <td className="py-2.5 px-2.5">
                        <div className="font-semibold text-primary">{row.provider}</div>
                        <div className="text-[10.5px] text-muted">{row.model}</div>
                      </td>
                      <td className="py-2.5 px-2.5 text-right text-secondary">
                        {fmtMs(row.baseTtfb)} → {fmtMs(row.candTtfb)}
                      </td>
                      <td className={`py-2.5 px-2.5 text-right ${dt.cls}`}>{dt.text}</td>
                      <td className="py-2.5 px-2.5 text-right text-secondary">
                        {fmtMs(row.baseP95)} → {fmtMs(row.candP95)}
                      </td>
                      <td className={`py-2.5 px-2.5 text-right ${dp.cls}`}>{dp.text}</td>
                      <td className={`py-2.5 px-2.5 text-right ${dg.cls}`}>{dg.text}</td>
                      <td
                        className={`py-2.5 px-2.5 text-right ${
                          row.deltaPassPts !== null && row.deltaPassPts < -0.5
                            ? 'text-rose-400 font-semibold'
                            : 'text-secondary'
                        }`}
                      >
                        {row.deltaPassPts !== null
                          ? `${row.deltaPassPts >= 0 ? '+' : ''}${row.deltaPassPts.toFixed(0)}pp`
                          : '—'}
                      </td>
                      <td className="py-2.5 px-2.5">
                        {row.regressed ? (
                          <span className="px-2 py-0.5 rounded bg-rose-500/15 text-rose-400 text-[11px]">
                            FAIL: {row.reasons.join(', ')}
                          </span>
                        ) : (
                          <span className="px-2 py-0.5 rounded bg-emerald-500/15 text-emerald-400 text-[11px]">
                            PASS
                          </span>
                        )}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </section>
      )}
    </div>
  );
}
