import type {
  HistoryResponse,
  LaneLiveState,
  RaceCompleteEnvelope,
  StartRacePayload,
  StudioMeta,
  Weights,
} from '../types';
import { MAX_MONTHLY_VOLUME } from './roi';

function extractAndScrubSessionToken(): string {
  const meta = document.querySelector('meta[name="llmrace-token"]');
  const value = meta?.getAttribute('content') ?? '';
  meta?.parentNode?.removeChild(meta);
  if (value === '{{CSRF_TOKEN}}') return '';
  return value;
}

const SESSION_TOKEN = extractAndScrubSessionToken();

export function hasBackendSession(): boolean {
  return SESSION_TOKEN.length >= 32;
}

async function apiFetch(path: string, init?: RequestInit): Promise<Response> {
  const headers = new Headers(init?.headers);
  headers.set('X-Llmrace-Token', SESSION_TOKEN);
  if (init?.body && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json');
  }
  return fetch(path, { ...init, headers });
}

export async function fetchMeta(): Promise<StudioMeta> {
  const res = await apiFetch('/api/meta');
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return (await res.json()) as StudioMeta;
}

export async function startRaceApi(
  payload: StartRacePayload,
): Promise<{ id: string; lanes: Array<{ provider: string; model: string }> }> {
  const res = await apiFetch('/api/races', {
    method: 'POST',
    body: JSON.stringify(payload),
  });
  const data = (await res.json()) as {
    id?: string;
    lanes?: Array<{ provider: string; model: string }>;
    error?: string;
  };
  if (!res.ok || !data.id) {
    throw new Error(data.error || `HTTP ${res.status}`);
  }
  return { id: data.id, lanes: data.lanes ?? [] };
}

export async function cancelRaceApi(raceId: string): Promise<boolean> {
  const res = await apiFetch(`/api/races/${encodeURIComponent(raceId)}/cancel`, {
    method: 'POST',
    body: '{}',
  });
  if (!res.ok) return false;
  const data = (await res.json()) as { cancelled?: boolean };
  return Boolean(data.cancelled);
}

export async function fetchHistoryApi(): Promise<HistoryResponse> {
  const res = await apiFetch('/api/history');
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return (await res.json()) as HistoryResponse;
}

export async function fetchServerCardSvg(
  raceId: string,
  weights: Weights,
  tag?: string,
  monthlyRequests?: number,
): Promise<string> {
  const payload: {
    race_id: string;
    weights: Weights;
    tag?: string;
    monthly_requests?: number;
  } = { race_id: raceId, weights };
  const cleanTag = tag?.trim();
  if (cleanTag) payload.tag = cleanTag;
  if (monthlyRequests !== undefined && Number.isFinite(monthlyRequests)) {
    const rounded = Math.round(monthlyRequests);
    if (rounded >= 1 && rounded <= MAX_MONTHLY_VOLUME) {
      payload.monthly_requests = rounded;
    }
  }
  const res = await apiFetch('/api/export/card', {
    method: 'POST',
    body: JSON.stringify(payload),
  });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return await res.text();
}

export interface StreamCallbacks {
  onSnapshot: (phase: string, lanes: LaneLiveState[]) => void;
  onUpdate: (lane: LaneLiveState) => void;
  onPhase: (phase: string) => void;
  onComplete: (envelope: RaceCompleteEnvelope) => void;
  onCancelled: (message: string) => void;
  onError: (message: string) => void;
}

export async function streamRaceEvents(
  raceId: string,
  signal: AbortSignal,
  cb: StreamCallbacks,
): Promise<void> {
  const res = await apiFetch(`/api/races/${encodeURIComponent(raceId)}/stream`, { signal });
  if (!res.ok || !res.body) {
    let msg = `Stream failed (HTTP ${res.status})`;
    try {
      const err = (await res.json()) as { error?: string };
      if (err.error) msg = err.error;
    } catch {
      // ignore non-JSON body
    }
    throw new Error(msg);
  }

  const reader = res.body.getReader();
  const decoder = new TextDecoder();
  let buffer = '';
  let eventName = 'message';
  let dataLines: string[] = [];

  const flush = () => {
    if (dataLines.length === 0) return;
    const raw = dataLines.join('\n');
    dataLines = [];
    let parsed: unknown;
    try {
      parsed = JSON.parse(raw);
    } catch {
      eventName = 'message';
      return;
    }
    const name = eventName;
    eventName = 'message';

    if (name === 'snapshot') {
      const s = parsed as { phase?: string; lanes?: LaneLiveState[] };
      cb.onSnapshot(s.phase || 'running', s.lanes || []);
    } else if (name === 'update') {
      cb.onUpdate(parsed as LaneLiveState);
    } else if (name === 'phase') {
      const p = parsed as { phase?: string };
      cb.onPhase(p.phase || 'running');
    } else if (name === 'complete') {
      cb.onComplete(parsed as RaceCompleteEnvelope);
    } else if (name === 'cancelled') {
      const c = parsed as { message?: string };
      cb.onCancelled(c.message || 'Race cancelled');
    } else if (name === 'error') {
      const e = parsed as { message?: string };
      cb.onError(e.message || 'Race failed');
    }
  };

  while (true) {
    const { value, done } = await reader.read();
    if (done) break;
    buffer += decoder.decode(value, { stream: true });
    let nl = buffer.indexOf('\n');
    while (nl !== -1) {
      const line = buffer.slice(0, nl).replace(/\r$/, '');
      buffer = buffer.slice(nl + 1);
      if (line === '') {
        flush();
      } else if (line.startsWith(':')) {
        // heartbeat
      } else if (line.startsWith('event:')) {
        eventName = line.slice(6).trim();
      } else if (line.startsWith('data:')) {
        dataLines.push(line.slice(5).trim());
      }
      nl = buffer.indexOf('\n');
    }
  }
  flush();
}
