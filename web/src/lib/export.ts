import type { ProviderReport, RaceReport, Weights } from '../types';
import { computeStudioRoiHeadline } from './roi';
import {
  finiteNum,
  fmtMs,
  fmtTaskPass,
  fmtUsd,
  laneDisplayName,
  laneGoodput,
  laneIdentityKey,
  laneSuccessful,
  laneTaskRate,
  scoreGroups,
  stripControl,
} from './scoring';

export { computeStudioRoiHeadline };

const MAX_CANVAS_W = 4096;
const MAX_CANVAS_H = 8192;

function escapeXml(value: string): string {
  return stripControl(value)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&apos;');
}

function truncateChars(value: string, maxChars: number): string {
  const chars = Array.from(value);
  return chars.length > maxChars ? `${chars.slice(0, maxChars).join('')}…` : value;
}

function shortVerdictName(raw: string): string {
  const clean = stripControl(raw);
  const slashIdx = clean.lastIndexOf('/');
  if (slashIdx > 0 && slashIdx < clean.length - 1) {
    const prefix = clean.slice(0, slashIdx);
    const leaf = clean.slice(slashIdx + 1);
    if (prefix.includes('/') && prefix.split('/').every((seg) => seg.length > 0)) {
      return truncateChars(leaf, 24);
    }
  }
  return truncateChars(clean, 24);
}

export function shellQuote(raw: string): string {
  const clean = stripControl(raw);
  return /^[a-zA-Z0-9._:=/-]+$/.test(clean) && !clean.startsWith('-')
    ? clean
    : `'${clean.replace(/'/g, "'\\''")}'`;
}

function safeProviderSpec(lane: ProviderReport): string | null {
  const prov = stripControl(lane.provider || '').trim();
  if (!prov || prov.startsWith('-')) return null;
  const model = stripControl(lane.model || '').trim();
  return model ? `${prov}=${model}` : prov;
}

export function buildCliCommand(
  report: RaceReport,
  weights: Weights,
  activePreset?: string,
): string {
  const parts = ['llmrace'];
  for (const lane of report.providers || []) {
    const spec = safeProviderSpec(lane);
    if (spec) parts.push(shellQuote(spec));
  }
  if (activePreset) {
    parts.push('--preset', shellQuote(activePreset));
  }
  if (Number.isSafeInteger(report.runs) && (report.runs ?? 0) > 0 && (report.runs ?? 0) <= 10000) {
    parts.push('-n', String(report.runs));
  }
  parts.push(
    '--winner',
    '--card',
    '--html',
    '--weights',
    `ttfb=${weights.ttfb},tps=${weights.tps},p95=${weights.p95},task=${weights.task},cost=${weights.cost},cost_per_pass=${weights.cost_per_pass}`,
  );
  return parts.join(' ');
}

const SAFE_ACTION_SPEC_RE = /^[a-zA-Z0-9._:/@+-]+(=[a-zA-Z0-9._:/@+-]+)?$/;
const SAFE_PRESET_RE = /^[a-zA-Z0-9._-]+$/;

export function buildGitHubActionYaml(report: RaceReport, activePreset?: string): string {
  const provList = (report.providers || [])
    .map(safeProviderSpec)
    .filter(
      (s): s is string =>
        s !== null && !s.startsWith('-') && SAFE_ACTION_SPEC_RE.test(s),
    );
  const cleanProvs = provList.join(' ');
  const p95s = (report.providers || [])
    .map((p) => finiteNum(p.p95_total_ms))
    .filter((v): v is number => v !== null && v > 0);
  const fastestP95 = p95s.length > 0 ? Math.min(...p95s) : 1500;
  const budgetMs = fastestP95 * 1.25;
  const sloMs = Number.isFinite(budgetMs) && budgetMs > 0 ? Math.round(budgetMs) : 1875;
  const slo = `max_total_p95_ms=${sloMs},max_error_rate=0.05`;
  const cleanPreset = activePreset ? stripControl(activePreset).trim() : '';
  const presetName = cleanPreset && SAFE_PRESET_RE.test(cleanPreset) ? cleanPreset : 'coding';
  const presetFlag = `--preset ${presetName} `;

  return [
    'name: LLM Regression Gate',
    'on: [pull_request]',
    'jobs:',
    '  llmrace:',
    '    runs-on: ubuntu-latest',
    '    steps:',
    '      - uses: actions/checkout@v4',
    '      - uses: dfbustosus/llmrace-action@v1',
    '        with:',
    `          providers: ${JSON.stringify(cleanProvs)}`,
    `          args: ${JSON.stringify(`${presetFlag}-n 5 --warmup 1 --slo ${slo} --winner --card`)}`,
    '          post-comment: "true"',
    '',
  ].join('\n');
}

/**
 * Generates a high-craft dark-theme social/PR benchmark SVG card with optional
 * hardware/environment tag, monthly migration ROI banner, proportional goodput
 * bars, TTFT, p95, pass rate, $/pass, podium scores, and Welch verdict.
 */
export function buildStudioRaceCardSvg(
  report: RaceReport,
  weights: Weights,
  hardwareTag: string,
  monthlyVolume?: number | null,
): string {
  const groups = scoreGroups(report.providers, weights);
  const scoreMap = new Map<string, number>();
  for (const g of groups) {
    for (const s of g.lanes) {
      scoreMap.set(laneIdentityKey(s), s.score);
    }
  }

  const ranked = [...report.providers]
    .filter(laneSuccessful)
    .sort((a, b) => laneGoodput(b) - laneGoodput(a))
    .slice(0, 10);

  const roiHeadline = computeStudioRoiHeadline(report, monthlyVolume);
  const W = 960;
  const rowH = 54;
  const headerH = 104;
  const roiH = roiHeadline ? 40 : 0;
  const footerH = 66 + roiH;
  const H = headerH + Math.max(1, ranked.length) * rowH + footerH;
  const maxGoodput = Math.max(1, ...ranked.map(laneGoodput));

  const cleanTag = stripControl(hardwareTag).trim().slice(0, 80);
  const rawSig = report.significance;
  const sig =
    rawSig &&
    typeof rawSig === 'object' &&
    finiteNum(rawSig.p_value) !== null &&
    finiteNum(rawSig.delta_ms) !== null
      ? rawSig
      : null;
  const verdictLine = sig
    ? sig.significant
      ? `Welch t-test: ${shortVerdictName(sig.a)} vs ${shortVerdictName(sig.b)} · delta ${sig.delta_ms >= 0 ? '+' : ''}${Math.round(sig.delta_ms)} ms · statistically significant (p = ${sig.p_value < 0.001 ? '<0.001' : sig.p_value.toFixed(3)})`
      : `Welch t-test: ${shortVerdictName(sig.a)} vs ${shortVerdictName(sig.b)} · delta ${sig.delta_ms >= 0 ? '+' : ''}${Math.round(sig.delta_ms)} ms · not significant (p = ${sig.p_value.toFixed(2)})`
    : stripControl(report.verdict || 'Head-to-head streaming LLM telemetry');

  const reqSha = typeof report.request_sha256 === 'string' ? stripControl(report.request_sha256) : '';
  const subtitle = [
    finiteNum(report.runs) !== null ? `${report.runs} rounds` : null,
    finiteNum(report.max_tokens) !== null ? `max ${report.max_tokens} tok` : null,
    reqSha ? `sha256:${reqSha.slice(0, 10)}` : null,
    cleanTag || null,
  ]
    .filter(Boolean)
    .join('  ·  ');

  const lines: string[] = [
    `<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${H}" viewBox="0 0 ${W} ${H}">`,
    `<defs>`,
    `  <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="#090a0f"/><stop offset="100%" stop-color="#101420"/></linearGradient>`,
    `  <linearGradient id="winbar" x1="0" y1="0" x2="1" y2="0"><stop offset="0%" stop-color="#059669"/><stop offset="100%" stop-color="#34d399"/></linearGradient>`,
    `  <linearGradient id="bar" x1="0" y1="0" x2="1" y2="0"><stop offset="0%" stop-color="#2563eb"/><stop offset="100%" stop-color="#38bdf8"/></linearGradient>`,
    `</defs>`,
    `<rect width="${W}" height="${H}" rx="16" fill="url(#bg)"/>`,
    `<rect x="1" y="1" width="${W - 2}" height="${H - 2}" rx="15" fill="none" stroke="#232838" stroke-width="1.5"/>`,
    `<g transform="translate(32, 22)">`,
    `  <rect width="26" height="26" rx="7" fill="#151924" stroke="#ffffff" stroke-opacity="0.14"/>`,
    `  <rect x="5" y="6.5" width="12" height="3" rx="1.5" fill="url(#winbar)"/>`,
    `  <circle cx="19.5" cy="8" r="1.5" fill="#6ee7b7"/>`,
    `  <rect x="5" y="11.5" width="10.5" height="3" rx="1.5" fill="url(#bar)"/>`,
    `  <rect x="5" y="16.5" width="7" height="3" rx="1.5" fill="#64748b"/>`,
    `</g>`,
    `<text x="68" y="42" fill="#f8fafc" font-family="-apple-system,BlinkMacSystemFont,Inter,sans-serif" font-size="22" font-weight="800" letter-spacing="-0.03em">llmrace</text>`,
    `<rect x="156" y="23" width="66" height="22" rx="6" fill="#0ea5e9" fill-opacity="0.16" stroke="#38bdf8" stroke-opacity="0.45"/>`,
    `<text x="189" y="38" text-anchor="middle" fill="#7dd3fc" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="11" font-weight="700" letter-spacing="0.06em">STUDIO</text>`,
    `<text x="${W - 32}" y="40" text-anchor="end" fill="#94a3b8" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="12">${escapeXml(subtitle)}</text>`,
    `<line x1="32" y1="62" x2="${W - 32}" y2="62" stroke="#1e2433"/>`,
    `<text x="32" y="86" fill="#64748b" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="10.5" font-weight="700" letter-spacing="0.06em">LANE</text>`,
    `<text x="310" y="86" fill="#64748b" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="10.5" font-weight="700" letter-spacing="0.06em">GOODPUT (TOK/S)</text>`,
    `<text x="645" y="86" text-anchor="end" fill="#64748b" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="10.5" font-weight="700" letter-spacing="0.06em">TTFT</text>`,
    `<text x="725" y="86" text-anchor="end" fill="#64748b" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="10.5" font-weight="700" letter-spacing="0.06em">P95</text>`,
    `<text x="795" y="86" text-anchor="end" fill="#64748b" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="10.5" font-weight="700" letter-spacing="0.06em">PASS</text>`,
    `<text x="875" y="86" text-anchor="end" fill="#64748b" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="10.5" font-weight="700" letter-spacing="0.06em">$/PASS</text>`,
    `<text x="${W - 32}" y="86" text-anchor="end" fill="#64748b" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="10.5" font-weight="700" letter-spacing="0.06em">SCORE</text>`,
  ];

  ranked.forEach((lane, idx) => {
    const y = headerH + idx * rowH;
    const rawLabel = laneDisplayName(lane, report.providers);
    const cleanModel = stripControl(lane.model || '');
    const slashIdx = cleanModel.lastIndexOf('/');
    const hasNestedVendor =
      rawLabel.startsWith(`${stripControl(lane.provider)}/`) &&
      slashIdx > 0 &&
      slashIdx < cleanModel.length - 1;
    const baseLabel = hasNestedVendor ? cleanModel.slice(slashIdx + 1) : rawLabel;
    const cleanVariant = typeof lane.variant === 'string' ? stripControl(lane.variant).trim() : '';
    const label = cleanVariant ? `${baseLabel} [${cleanVariant}]` : baseLabel;
    const sublabel = hasNestedVendor
      ? `${stripControl(lane.provider)} · ${cleanModel.slice(0, slashIdx)}`
      : cleanModel;
    const gp = laneGoodput(lane);
    const barW = Math.max(8, (gp / maxGoodput) * 230);
    const passRate = laneTaskRate(lane);
    const passText = fmtTaskPass(lane);
    const scoreVal = scoreMap.get(laneIdentityKey(lane));
    const isLeader = idx === 0;

    lines.push(
      `<rect x="24" y="${y}" width="${W - 48}" height="${rowH - 8}" rx="9" fill="${isLeader ? '#10b981' : '#151924'}" fill-opacity="${isLeader ? '0.09' : '0.92'}" stroke="${isLeader ? '#10b981' : '#232838'}" stroke-opacity="${isLeader ? '0.4' : '1'}"/>`,
    );
    lines.push(
      `<text x="38" y="${y + 21}" fill="${isLeader ? '#34d399' : '#f8fafc'}" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="13" font-weight="700">#${idx + 1} ${escapeXml(label.slice(0, 28))}</text>`,
    );
    lines.push(
      `<text x="38" y="${y + 37}" fill="#64748b" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="10.5">${escapeXml(sublabel.slice(0, 34))}</text>`,
    );
    lines.push(
      `<rect x="310" y="${y + 15}" width="230" height="14" rx="7" fill="#1e2433"/>`,
    );
    lines.push(
      `<rect x="310" y="${y + 15}" width="${barW.toFixed(1)}" height="14" rx="7" fill="url(#${isLeader ? 'winbar' : 'bar'})"/>`,
    );
    lines.push(
      `<text x="550" y="${y + 27}" fill="${isLeader ? '#34d399' : '#e2e8f0'}" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="12" font-weight="700">${gp.toFixed(1)}</text>`,
    );
    lines.push(
      `<text x="645" y="${y + 27}" text-anchor="end" fill="#fbbf24" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="12">${escapeXml(fmtMs(lane.mean_ttfb_ms))}</text>`,
    );
    lines.push(
      `<text x="725" y="${y + 27}" text-anchor="end" fill="#cbd5e1" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="12">${escapeXml(fmtMs(lane.p95_total_ms))}</text>`,
    );
    lines.push(
      `<text x="795" y="${y + 27}" text-anchor="end" fill="${passRate !== null && passRate < 1 ? '#fb7185' : '#34d399'}" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="12" font-weight="700">${escapeXml(passText)}</text>`,
    );
    lines.push(
      `<text x="875" y="${y + 27}" text-anchor="end" fill="#cbd5e1" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="12">${escapeXml(fmtUsd(lane.cost_per_pass_usd ?? lane.cost_per_run_usd))}</text>`,
    );
    lines.push(
      `<text x="${W - 32}" y="${y + 27}" text-anchor="end" fill="${isLeader ? '#34d399' : '#38bdf8'}" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="13" font-weight="800">${scoreVal !== undefined ? scoreVal.toFixed(1) : '—'}</text>`,
    );
  });

  const fy = H - footerH + 10;
  lines.push(`<line x1="32" y1="${fy}" x2="${W - 32}" y2="${fy}" stroke="#1e2433"/>`);
  lines.push(
    `<text x="32" y="${fy + 25}" fill="${sig?.significant ? '#34d399' : '#94a3b8'}" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="11.5" font-weight="600">${escapeXml(verdictLine.slice(0, 120))}</text>`,
  );
  if (roiHeadline) {
    const ry = fy + 36;
    lines.push(
      `<rect x="24" y="${ry}" width="${W - 48}" height="28" rx="7" fill="#052e16" fill-opacity="0.65" stroke="#10b981" stroke-opacity="0.45"/>`,
    );
    lines.push(
      `<text x="38" y="${ry + 18}" fill="#34d399" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="11.5" font-weight="700">${escapeXml(roiHeadline.slice(0, 114))}</text>`,
    );
  }
  lines.push(
    `<text x="${W - 32}" y="${fy + roiH + 45}" text-anchor="end" fill="#64748b" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="11">github.com/dfbustosus/llmrace  ·  single-binary safe Rust</text>`,
  );
  lines.push(`</svg>`);
  return lines.join('\n');
}

export function downloadBlob(blob: Blob, filename: string): void {
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  document.body.removeChild(a);
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export async function svgToPngBlob(svgText: string, scale = 2): Promise<Blob> {
  const svgBlob = new Blob([svgText], { type: 'image/svg+xml;charset=utf-8' });
  const url = URL.createObjectURL(svgBlob);
  try {
    const img = await new Promise<HTMLImageElement>((resolve, reject) => {
      const el = new Image();
      el.onload = () => resolve(el);
      el.onerror = () => reject(new Error('Failed rasterizing SVG to PNG'));
      el.src = url;
    });
    const w = Math.min(MAX_CANVAS_W, Math.max(1, Math.round((img.naturalWidth || 960) * scale)));
    const h = Math.min(MAX_CANVAS_H, Math.max(1, Math.round((img.naturalHeight || 420) * scale)));
    const canvas = document.createElement('canvas');
    canvas.width = w;
    canvas.height = h;
    const ctx = canvas.getContext('2d');
    if (!ctx) throw new Error('Canvas 2D context unavailable');
    ctx.fillStyle = '#090a0f';
    ctx.fillRect(0, 0, w, h);
    ctx.drawImage(img, 0, 0, w, h);
    return await new Promise<Blob>((resolve, reject) => {
      canvas.toBlob((blob) => {
        if (blob) resolve(blob);
        else reject(new Error('PNG encoding failed'));
      }, 'image/png');
    });
  } finally {
    URL.revokeObjectURL(url);
  }
}
