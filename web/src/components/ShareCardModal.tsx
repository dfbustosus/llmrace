import { Check, Copy, Download, Image as ImageIcon, Link2, X } from 'lucide-react';
import { useEffect, useMemo, useState } from 'react';
import { fetchServerCardSvg } from '../lib/api';
import { buildStudioRaceCardSvg, downloadBlob, svgToPngBlob } from '../lib/export';
import { STUDIO_ROI_VOLUMES } from '../lib/roi';
import type { RaceReport, Weights } from '../types';

const ROI_CARD_VOLUMES: Array<{ label: string; value: number | null }> = [
  { label: 'Off', value: null },
  ...STUDIO_ROI_VOLUMES.map((v) => ({ label: `${v.label}/mo`, value: v.value })),
];

interface ShareCardModalProps {
  open: boolean;
  onClose: () => void;
  report: RaceReport;
  weights: Weights;
  defaultHardwareTag: string;
  monthlyVolume: number | null;
  onChangeMonthlyVolume: (vol: number | null) => void;
  onCopyShareLink: (tag: string, vol: number | null) => void;
  liveRaceId: string | null;
  onToast: (msg: string) => void;
}

export function ShareCardModal({
  open,
  onClose,
  report,
  weights,
  defaultHardwareTag,
  monthlyVolume,
  onChangeMonthlyVolume,
  onCopyShareLink,
  liveRaceId,
  onToast,
}: ShareCardModalProps) {
  const [hardwareTag, setHardwareTag] = useState(defaultHardwareTag);
  const [tagEdited, setTagEdited] = useState(false);
  const [cardStyle, setCardStyle] = useState<'studio' | 'cli'>('studio');
  const [serverSvg, setServerSvg] = useState<string | null>(null);
  const [copiedPng, setCopiedPng] = useState(false);

  // Sync hardware tag when defaultHardwareTag changes (unless user manually edited it).
  useEffect(() => {
    if (!tagEdited) {
      setHardwareTag(defaultHardwareTag);
    }
  }, [defaultHardwareTag, tagEdited]);

  // Clear cached CLI SVG and revert style whenever liveRaceId changes or clears.
  useEffect(() => {
    setServerSvg(null);
    if (!liveRaceId) setCardStyle('studio');
  }, [liveRaceId]);

  const studioSvg = useMemo(
    () => (open ? buildStudioRaceCardSvg(report, weights, hardwareTag, monthlyVolume) : ''),
    [open, report, weights, hardwareTag, monthlyVolume],
  );

  useEffect(() => {
    if (!open || cardStyle !== 'cli' || !liveRaceId) return;
    let active = true;
    const timer = window.setTimeout(() => {
      void fetchServerCardSvg(liveRaceId, weights, hardwareTag, monthlyVolume ?? undefined)
        .then((svg) => {
          if (active) setServerSvg(svg);
        })
        .catch(() => {
          if (active) setServerSvg(null);
        });
    }, 150);
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [open, cardStyle, liveRaceId, weights, hardwareTag, monthlyVolume]);

  const activeSvg = cardStyle === 'cli' && liveRaceId && serverSvg ? serverSvg : studioSvg;

  const previewUrl = useMemo(() => {
    if (!open) return '';
    return URL.createObjectURL(new Blob([activeSvg], { type: 'image/svg+xml;charset=utf-8' }));
  }, [open, activeSvg]);

  useEffect(() => {
    return () => {
      if (previewUrl) URL.revokeObjectURL(previewUrl);
    };
  }, [previewUrl]);

  if (!open) return null;

  const handleDownloadPng = async () => {
    try {
      const png = await svgToPngBlob(activeSvg, 2);
      downloadBlob(png, 'llmrace-card-2x.png');
      onToast('Downloaded 2x Retina PNG card');
    } catch (e) {
      onToast(e instanceof Error ? e.message : 'PNG export failed');
    }
  };

  const handleCopyPng = async () => {
    try {
      const png = await svgToPngBlob(activeSvg, 2);
      if (typeof ClipboardItem === 'undefined' || !navigator.clipboard?.write) {
        downloadBlob(png, 'llmrace-card-2x.png');
        onToast('Clipboard PNG unsupported — downloaded PNG instead');
        return;
      }
      await navigator.clipboard.write([new ClipboardItem({ 'image/png': png })]);
      setCopiedPng(true);
      onToast('Copied 2x PNG card to clipboard — paste into X, Slack, or GitHub');
      window.setTimeout(() => setCopiedPng(false), 2000);
    } catch (e) {
      onToast(e instanceof Error ? e.message : 'Copy PNG failed');
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 bg-black/75 backdrop-blur-xs flex items-center justify-center p-4"
      onClick={onClose}
    >
      <div
        className="w-full max-w-4xl panel-surface rounded-2xl p-5 flex flex-col gap-4 shadow-2xl border-strong"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center justify-between gap-3">
          <div className="flex items-center gap-2">
            <ImageIcon className="w-4 h-4 text-blue-400" />
            <h2 className="text-sm font-semibold text-primary">Shareable Race Card Designer</h2>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close modal"
            className="p-1.5 rounded-lg panel-elevated text-muted hover:text-primary cursor-pointer"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <div className="flex items-center justify-between gap-3 flex-wrap">
          <label className="flex items-center gap-2 text-xs text-secondary flex-1 min-w-[240px]">
            <span className="shrink-0 font-medium">Hardware / Env Tag:</span>
            <input
              type="text"
              value={hardwareTag}
              onChange={(e) => {
                setTagEdited(true);
                setHardwareTag(e.target.value);
              }}
              maxLength={80}
              placeholder="e.g. Apple M4 Max · 64GB or us-east-1"
              className="flex-1 rounded-lg panel-elevated px-2.5 py-1.5 text-xs font-mono text-primary outline-none focus:border-blue-500/60"
            />
          </label>

          <div className="flex items-center gap-2 flex-wrap">
            <div className="flex items-center gap-1 p-0.5 rounded-lg panel-elevated">
              <span className="px-1.5 text-[10px] font-mono text-muted">ROI:</span>
              {ROI_CARD_VOLUMES.map((opt) => (
                <button
                  key={opt.label}
                  type="button"
                  onClick={() => onChangeMonthlyVolume(opt.value)}
                  className={`px-2 py-1 rounded-md text-[11px] font-mono cursor-pointer ${
                    monthlyVolume === opt.value
                      ? 'bg-emerald-500/20 text-emerald-400 font-semibold'
                      : 'text-secondary hover:text-primary'
                  }`}
                >
                  {opt.label}
                </button>
              ))}
            </div>

            {liveRaceId && (
              <div className="flex items-center gap-1 p-0.5 rounded-lg panel-elevated">
                <button
                  type="button"
                  onClick={() => setCardStyle('studio')}
                  className={`px-2.5 py-1 rounded-md text-[11px] font-medium cursor-pointer ${
                    cardStyle === 'studio'
                      ? 'bg-blue-500/20 text-blue-400'
                      : 'text-secondary hover:text-primary'
                  }`}
                >
                  Studio Card
                </button>
                <button
                  type="button"
                  onClick={() => setCardStyle('cli')}
                  className={`px-2.5 py-1 rounded-md text-[11px] font-medium cursor-pointer ${
                    cardStyle === 'cli'
                      ? 'bg-blue-500/20 text-blue-400'
                      : 'text-secondary hover:text-primary'
                  }`}
                >
                  CLI --card SVG
                </button>
              </div>
            )}
          </div>
        </div>

        {/* Safe Blob-URL image preview (avoids raw inline SVG injection) */}
        <div className="rounded-xl bg-[#050608] border border-subtle p-3 flex items-center justify-center max-h-[60vh] overflow-auto">
          {previewUrl && (
            <img
              src={previewUrl}
              alt="llmrace shareable benchmark card preview"
              className="w-full h-auto rounded-lg shadow-lg"
            />
          )}
        </div>

        <div className="flex items-center justify-between gap-2 flex-wrap">
          <span className="text-[11px] text-muted">
            Rendered at 2x Retina resolution for crisp previews on X, Reddit, Slack, Discord, and
            GitHub PRs.
          </span>
          <div className="flex items-center gap-2 flex-wrap">
            <button
              type="button"
              onClick={() => onCopyShareLink(hardwareTag, monthlyVolume)}
              className="inline-flex items-center gap-1.5 px-3 py-2 rounded-lg panel-elevated hover:border-violet-500/50 text-xs font-medium text-violet-300 cursor-pointer"
              title="Copy zero-backend interactive Playground URL (metrics only — never prompts or responses)"
            >
              <Link2 className="w-3.5 h-3.5" />
              <span>Copy Share Link</span>
            </button>
            <button
              type="button"
              onClick={() => {
                downloadBlob(
                  new Blob([activeSvg], { type: 'image/svg+xml;charset=utf-8' }),
                  'llmrace-card.svg',
                );
                onToast('Downloaded SVG race card');
              }}
              className="inline-flex items-center gap-1.5 px-3 py-2 rounded-lg panel-elevated hover:border-blue-500/50 text-xs font-medium text-primary cursor-pointer"
            >
              <Download className="w-3.5 h-3.5" />
              <span>Download SVG</span>
            </button>
            <button
              type="button"
              onClick={handleCopyPng}
              className="inline-flex items-center gap-1.5 px-3 py-2 rounded-lg panel-elevated hover:border-emerald-500/50 text-xs font-semibold text-emerald-400 cursor-pointer"
            >
              {copiedPng ? <Check className="w-3.5 h-3.5" /> : <Copy className="w-3.5 h-3.5" />}
              <span>{copiedPng ? 'Copied PNG' : 'Copy 2x PNG'}</span>
            </button>
            <button
              type="button"
              onClick={handleDownloadPng}
              className="inline-flex items-center gap-1.5 px-4 py-2 rounded-lg bg-blue-600 hover:bg-blue-500 text-white text-xs font-semibold shadow-xs cursor-pointer"
            >
              <Download className="w-3.5 h-3.5" />
              <span>Download 2x PNG</span>
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
