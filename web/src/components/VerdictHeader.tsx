import {
  CheckCircle2,
  Coins,
  Copy,
  Download,
  FileCode2,
  Gauge,
  Image as ImageIcon,
  Link2,
  Scale,
  ShieldAlert,
  ShieldCheck,
  Terminal,
  Timer,
  Trophy,
} from 'lucide-react';
import {
  finiteNum,
  fmtMs,
  fmtTaskPass,
  fmtUsd,
  laneDisplayName,
  laneGoodput,
  laneSuccessful,
  laneTaskRate,
} from '../lib/scoring';
import type { RaceReport } from '../types';

interface VerdictHeaderProps {
  report: RaceReport;
  sourceLabel: string | null;
  onOpenCardModal: () => void;
  onCopyShareLink: () => void;
  onCopyCli: () => void;
  onCopyAction: () => void;
  onDownloadJson: () => void;
  onSendToCompare: () => void;
}

export function VerdictHeader({
  report,
  sourceLabel,
  onOpenCardModal,
  onCopyShareLink,
  onCopyCli,
  onCopyAction,
  onDownloadJson,
  onSendToCompare,
}: VerdictHeaderProps) {
  const okLanes = report.providers.filter(laneSuccessful);
  const fastestGp = [...okLanes].sort((a, b) => laneGoodput(b) - laneGoodput(a))[0];
  const lowestTtfb = [...okLanes].sort(
    (a, b) => (finiteNum(a.mean_ttfb_ms) ?? Infinity) - (finiteNum(b.mean_ttfb_ms) ?? Infinity),
  )[0];
  const bestCpp = [...okLanes]
    .filter((l) => finiteNum(l.cost_per_pass_usd ?? l.cost_per_run_usd) !== null)
    .sort(
      (a, b) =>
        (finiteNum(a.cost_per_pass_usd ?? a.cost_per_run_usd) ?? Infinity) -
        (finiteNum(b.cost_per_pass_usd ?? b.cost_per_run_usd) ?? Infinity),
    )[0];
  const bestPass = [...okLanes]
    .filter((l) => laneTaskRate(l) !== null)
    .sort((a, b) => (laneTaskRate(b) ?? 0) - (laneTaskRate(a) ?? 0))[0];

  const sig = report.significance;
  const breaches = report.slo_breaches;

  return (
    <section className="flex flex-col gap-3">
      {/* Executive Verdict Banner */}
      <div className="panel-surface rounded-xl p-4 bg-gradient-to-r from-emerald-500/[0.06] via-transparent to-sky-500/[0.05] border-emerald-500/20">
        <div className="flex items-start justify-between gap-4 flex-wrap">
          <div className="flex flex-col gap-2 min-w-0 flex-1">
            <div className="flex items-center gap-2 flex-wrap">
              <span className="inline-flex items-center gap-1.5 text-[11px] font-mono font-semibold uppercase tracking-wider text-sky-400">
                <Trophy className="w-3.5 h-3.5" /> Race Verdict
              </span>

              {sig && typeof sig.p_value === 'number' && (
                <span
                  className={`inline-flex items-center gap-1 px-2 py-0.5 rounded-md text-[11px] font-mono border ${
                    sig.significant
                      ? 'bg-emerald-500/12 text-emerald-400 border-emerald-500/30'
                      : 'bg-amber-500/12 text-amber-400 border-amber-500/30'
                  }`}
                >
                  <Scale className="w-3 h-3" />
                  Welch p = {sig.p_value < 0.001 ? '<0.001' : sig.p_value.toFixed(3)} ·{' '}
                  {sig.significant ? 'Significant' : 'Inconclusive'}
                </span>
              )}

              {Array.isArray(breaches) &&
                (breaches.length === 0 ? (
                  <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-md text-[11px] font-mono bg-emerald-500/10 text-emerald-400 border border-emerald-500/25">
                    <ShieldCheck className="w-3 h-3" /> SLOs Pass
                  </span>
                ) : (
                  <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-md text-[11px] font-mono bg-rose-500/12 text-rose-400 border border-rose-500/30">
                    <ShieldAlert className="w-3 h-3" /> {breaches.length} SLO Breach(es)
                  </span>
                ))}

              {sourceLabel && (
                <span className="px-2 py-0.5 rounded-md text-[11px] font-mono panel-elevated text-secondary">
                  {sourceLabel}
                </span>
              )}

              {typeof report.request_sha256 === 'string' && report.request_sha256 && (
                <span
                  className="hidden sm:inline-block px-2 py-0.5 rounded-md text-[11px] font-mono panel-elevated text-muted"
                  title={`Canonical request hash: ${report.request_sha256}`}
                >
                  sha256:{report.request_sha256.slice(0, 8)}
                </span>
              )}
            </div>

            <p className="text-[13.5px] font-medium text-primary leading-snug">
              {report.verdict || `Completed benchmark across ${report.providers.length} lane(s).`}
            </p>
          </div>

          {/* Share & Ship Action Bar */}
          <div className="flex items-center gap-1.5 flex-wrap shrink-0">
            <button
              type="button"
              onClick={onOpenCardModal}
              className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-sky-500 hover:bg-sky-400 text-slate-950 text-xs font-semibold shadow-xs cursor-pointer transition-colors"
            >
              <ImageIcon className="w-3.5 h-3.5" />
              <span>Share Card (2x PNG)</span>
            </button>
            <button
              type="button"
              onClick={onCopyShareLink}
              className="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg panel-elevated hover:border-sky-500/50 text-xs font-medium text-sky-400 hover:text-primary cursor-pointer"
              title="Copy zero-backend interactive Playground URL (metrics only — no prompts or responses)"
            >
              <Link2 className="w-3.5 h-3.5" />
              <span>Share Link</span>
            </button>
            <button
              type="button"
              onClick={onCopyCli}
              className="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg panel-elevated hover:border-blue-500/50 text-xs font-medium text-secondary hover:text-primary cursor-pointer"
            >
              <Terminal className="w-3.5 h-3.5" />
              <span>CLI</span>
            </button>
            <button
              type="button"
              onClick={onCopyAction}
              className="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg panel-elevated hover:border-blue-500/50 text-xs font-medium text-secondary hover:text-primary cursor-pointer"
            >
              <FileCode2 className="w-3.5 h-3.5" />
              <span>CI Action</span>
            </button>
            <button
              type="button"
              onClick={onSendToCompare}
              className="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg panel-elevated hover:border-blue-500/50 text-xs font-medium text-secondary hover:text-primary cursor-pointer"
              title="Diff this run against a committed baseline.json"
            >
              <Copy className="w-3.5 h-3.5" />
              <span>Diff Baseline</span>
            </button>
            <button
              type="button"
              onClick={onDownloadJson}
              className="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg panel-elevated hover:border-blue-500/50 text-xs font-medium text-secondary hover:text-primary cursor-pointer"
              title="Download canonical schema-valid race.json"
            >
              <Download className="w-3.5 h-3.5" />
              <span>JSON</span>
            </button>
          </div>
        </div>
      </div>

      {/* 4 Precision KPI Tiles */}
      <div className="grid grid-cols-2 xl:grid-cols-4 gap-3">
        <div className="panel-surface rounded-xl p-3.5">
          <div className="flex items-center justify-between text-[11px] font-medium text-muted mb-1">
            <span>Fastest Goodput</span>
            <Gauge className="w-3.5 h-3.5 text-emerald-400" />
          </div>
          <div className="text-lg font-mono font-bold tabular-nums text-primary">
            {fastestGp ? `${laneGoodput(fastestGp).toFixed(1)} tok/s` : '—'}
          </div>
          <div className="text-[11px] font-mono text-secondary truncate mt-0.5">
            {fastestGp ? `${laneDisplayName(fastestGp, report.providers)} · ${fastestGp.model}` : 'No successful lane'}
          </div>
        </div>

        <div className="panel-surface rounded-xl p-3.5">
          <div className="flex items-center justify-between text-[11px] font-medium text-muted mb-1">
            <span>Lowest TTFT</span>
            <Timer className="w-3.5 h-3.5 text-amber-400" />
          </div>
          <div className="text-lg font-mono font-bold tabular-nums text-primary">
            {lowestTtfb ? fmtMs(lowestTtfb.mean_ttfb_ms) : '—'}
          </div>
          <div className="text-[11px] font-mono text-secondary truncate mt-0.5">
            {lowestTtfb
              ? `${laneDisplayName(lowestTtfb, report.providers)} · p95 ${fmtMs(lowestTtfb.ttfb_p95_ms ?? lowestTtfb.p95_total_ms)}`
              : '—'}
          </div>
        </div>

        <div className="panel-surface rounded-xl p-3.5">
          <div className="flex items-center justify-between text-[11px] font-medium text-muted mb-1">
            <span>Best {bestCpp?.cost_per_pass_usd != null ? '$/pass' : 'Cost/run'}</span>
            <Coins className="w-3.5 h-3.5 text-cyan-400" />
          </div>
          <div className="text-lg font-mono font-bold tabular-nums text-primary">
            {bestCpp ? fmtUsd(bestCpp.cost_per_pass_usd ?? bestCpp.cost_per_run_usd) : '—'}
          </div>
          <div className="text-[11px] font-mono text-secondary truncate mt-0.5">
            {bestCpp ? `${laneDisplayName(bestCpp, report.providers)} · ${bestCpp.model}` : 'Unpriced / local'}
          </div>
        </div>

        <div className="panel-surface rounded-xl p-3.5">
          <div className="flex items-center justify-between text-[11px] font-medium text-muted mb-1">
            <span>Top Accuracy</span>
            <CheckCircle2 className="w-3.5 h-3.5 text-blue-400" />
          </div>
          <div className="text-lg font-mono font-bold tabular-nums text-primary">
            {bestPass
              ? Array.isArray(bestPass.task_pass) && bestPass.task_pass.length === 2
                ? `${fmtTaskPass(bestPass)} (${Math.round((laneTaskRate(bestPass) ?? 0) * 100)}%)`
                : fmtTaskPass(bestPass)
              : `${okLanes.length}/${report.providers.length} OK`}
          </div>
          <div className="text-[11px] font-mono text-secondary truncate mt-0.5">
            {bestPass ? `${laneDisplayName(bestPass, report.providers)} · ${bestPass.model}` : 'No task grading active'}
          </div>
        </div>
      </div>
    </section>
  );
}
