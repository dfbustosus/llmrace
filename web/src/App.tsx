import { Play, Terminal, Upload, X } from 'lucide-react';
import { useCallback, useEffect, useRef, useState } from 'react';
import { CompareView } from './components/CompareView';
import { DecisionCharts } from './components/DecisionCharts';
import { HistoryView } from './components/HistoryView';
import { InstallModal } from './components/InstallModal';
import { LiveTrack } from './components/LiveTrack';
import { MetricsTable } from './components/MetricsTable';
import { PromptMatrix } from './components/PromptMatrix';
import { RoiSimulator } from './components/RoiSimulator';
import { ShareCardModal } from './components/ShareCardModal';
import { Sidebar } from './components/Sidebar';
import { Topbar } from './components/Topbar';
import { VerdictHeader } from './components/VerdictHeader';
import {
  cancelRaceApi,
  fetchHistoryApi,
  fetchMeta,
  hasBackendSession,
  startRaceApi,
  streamRaceEvents,
} from './lib/api';
import { buildCliCommand, buildGitHubActionYaml, downloadBlob } from './lib/export';
import { DEFAULT_WEIGHTS, sanitizeReport } from './lib/scoring';
import { buildShareUrl, decodeShareHash } from './lib/share';
import {
  buildCompletedLiveLanes,
  isScenarioId,
  runScenarioSimulation,
  SHOWCASE_HISTORY,
  SHOWCASE_SCENARIOS,
  type ShowcaseScenarioId,
} from './lib/scenarios';
import type {
  ActiveTab,
  HistoryResponse,
  LaneLiveState,
  LanePreviews,
  LaneSelection,
  RaceReport,
  StartRacePayload,
  StudioMeta,
  Weights,
} from './types';

const MAX_DROP_BYTES = 10 * 1024 * 1024;
const MAX_DROP_LANES = 256;

const FALLBACK_META: StudioMeta = {
  version: '1.62.0',
  hardware: 'Browser Sandbox',
  storage: 'jsonl',
  default_prompt: 'Write one vivid paragraph about a lighthouse at dawn.',
  providers: [
    {
      id: 'groq',
      display_name: 'Groq',
      default_model: 'llama-3.3-70b-versatile',
      wire: 'openai-chat',
      available: true,
      opt_in: false,
      experimental: false,
      custom: false,
      local: false,
      local_running: false,
      api_key_env: 'GROQ_API_KEY',
    },
    {
      id: 'anthropic',
      display_name: 'Anthropic',
      default_model: 'claude-haiku-4-5',
      wire: 'anthropic',
      available: true,
      opt_in: false,
      experimental: false,
      custom: false,
      local: false,
      local_running: false,
      api_key_env: 'ANTHROPIC_API_KEY',
    },
    {
      id: 'openai',
      display_name: 'OpenAI',
      default_model: 'gpt-4.1-mini',
      wire: 'openai-chat',
      available: true,
      opt_in: false,
      experimental: false,
      custom: false,
      local: false,
      local_running: false,
      api_key_env: 'OPENAI_API_KEY',
    },
    {
      id: 'deepseek',
      display_name: 'DeepSeek',
      default_model: 'deepseek-reasoner',
      wire: 'openai-chat',
      available: true,
      opt_in: false,
      experimental: false,
      custom: false,
      local: false,
      local_running: false,
      api_key_env: 'DEEPSEEK_API_KEY',
    },
  ],
  presets: [
    {
      id: 'coding',
      version: 1,
      prompt_count: 4,
      description: 'SQL CTE, HTTP codes, Big-O, and Rust syntax (exact/contains/regex)',
    },
    {
      id: 'reasoning',
      version: 1,
      prompt_count: 4,
      description: 'Multi-step math and logic puzzles exposing thinking-time trade-offs',
    },
    {
      id: 'tool-use',
      version: 1,
      prompt_count: 4,
      description: 'Multi-tool selection and strict JSON Schema argument validation',
    },
    {
      id: 'json-strict',
      version: 1,
      prompt_count: 4,
      description: 'Strict structured JSON extraction graded against JSON Schemas',
    },
    {
      id: 'rag-cache',
      version: 1,
      prompt_count: 4,
      description: 'Shared operations-manual system prefix for --prompt-cache cold/warm TTFT',
    },
  ],
  config_warning: null,
  limits: {
    max_providers: 16,
    max_runs: 50,
    max_warmup: 10,
    max_concurrency: 16,
    max_tokens: 8192,
    max_thinking_budget: 8192,
    max_total_calls: 512,
  },
};

function readInitialHash(): { tab: ActiveTab; scenario: ShowcaseScenarioId } {
  const raw = window.location.hash.replace(/^#/, '');
  const params = new URLSearchParams(raw);
  const rawScenario = params.get('scenario') ?? '';
  const rawTab = params.get('tab') ?? (raw === 'compare' ? 'compare' : raw === 'history' ? 'history' : '');
  const scenario: ShowcaseScenarioId = isScenarioId(rawScenario) ? rawScenario : 'coding';
  const tab: ActiveTab =
    rawTab === 'compare' || rawTab === 'history' ? rawTab : 'workbench';
  return { tab, scenario };
}

export function App() {
  const isStandalone = !hasBackendSession();
  const [initialShared] = useState(() => decodeShareHash(window.location.hash));
  const [initialHash] = useState(() =>
    isStandalone
      ? readInitialHash()
      : { tab: 'workbench' as ActiveTab, scenario: 'coding' as ShowcaseScenarioId },
  );
  const initialScenario = SHOWCASE_SCENARIOS[initialHash.scenario];

  const [theme, setTheme] = useState<'dark' | 'light'>('dark');
  const [activeTab, setActiveTab] = useState<ActiveTab>(
    initialShared ? 'workbench' : initialHash.tab,
  );
  const [scenarioId, setScenarioId] = useState<ShowcaseScenarioId>(initialHash.scenario);
  const [meta, setMeta] = useState<StudioMeta | null>(isStandalone ? FALLBACK_META : null);
  const [lanes, setLanes] = useState<LaneSelection[]>([]);
  const [preset, setPreset] = useState<string>(initialScenario.presetId);
  const [prompt, setPrompt] = useState<string>(FALLBACK_META.default_prompt);

  const initialReport = initialShared
    ? initialShared.report
    : isStandalone
      ? initialScenario.report
      : null;

  const [isRunning, setIsRunning] = useState(false);
  const [livePhase, setLivePhase] = useState(initialReport ? 'complete' : 'running');
  const [liveLanes, setLiveLanes] = useState<LaneLiveState[]>(() =>
    initialReport
      ? buildCompletedLiveLanes(initialReport, { includeSparklines: !initialShared })
      : [],
  );
  const [isShowcaseLive, setIsShowcaseLive] = useState(Boolean(isStandalone && !initialShared));

  const [liveRaceId, setLiveRaceId] = useState<string | null>(null);
  const [report, setReport] = useState<RaceReport | null>(initialReport);
  const [previews, setPreviews] = useState<LanePreviews[]>(
    initialShared ? [] : isStandalone ? initialScenario.previews : [],
  );
  const [sourceLabel, setSourceLabel] = useState<string | null>(
    initialShared
      ? 'Shared Snapshot'
      : isStandalone
        ? `Simulated example · ${initialScenario.title}`
        : null,
  );
  const [sharedHardwareTag, setSharedHardwareTag] = useState<string>(
    initialShared?.hardwareTag ?? '',
  );
  const [monthlyVolume, setMonthlyVolume] = useState<number | null>(
    initialShared ? initialShared.monthlyVolume : 1_000_000,
  );
  const [weights, setWeights] = useState<Weights>(
    initialShared ? initialShared.weights : DEFAULT_WEIGHTS,
  );
  const [error, setError] = useState<string | null>(null);

  const [history, setHistory] = useState<HistoryResponse | null>(
    isStandalone ? SHOWCASE_HISTORY : null,
  );
  const [historyLoading, setHistoryLoading] = useState(false);

  const [cardModalOpen, setCardModalOpen] = useState(false);
  const [installModalOpen, setInstallModalOpen] = useState(false);
  const [snippet, setSnippet] = useState<{ title: string; code: string } | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  const [draggingFile, setDraggingFile] = useState(false);

  const activeRaceIdRef = useRef<string | null>(null);
  const abortRef = useRef<AbortController | null>(null);
  const stopSimRef = useRef<(() => void) | null>(null);
  const tpsHistoryRef = useRef<Map<string, number[]>>(new Map());
  const fileInputRef = useRef<HTMLInputElement>(null);
  const toastTimerRef = useRef<number | null>(null);

  const showToast = useCallback((msg: string) => {
    setToast(msg);
    if (toastTimerRef.current) window.clearTimeout(toastTimerRef.current);
    toastTimerRef.current = window.setTimeout(() => setToast(null), 3000);
  }, []);

  // Theme class toggle
  useEffect(() => {
    const html = document.documentElement;
    html.classList.toggle('dark', theme === 'dark');
    html.classList.toggle('light', theme === 'light');
  }, [theme]);

  // Seed default lanes from metadata
  const seedLanesFromMeta = useCallback((m: StudioMeta) => {
    const liveReady = m.providers.filter((p) => p.available && p.id !== 'mock');
    if (liveReady.length >= 2) {
      setLanes(
        liveReady.slice(0, 4).map((p, idx) => ({
          id: `seed-${p.id}-${idx}`,
          provider: p.id,
          model: p.default_model,
        })),
      );
    } else if (liveReady.length === 1) {
      setLanes([
        { id: `seed-${liveReady[0].id}-0`, provider: liveReady[0].id, model: liveReady[0].default_model },
        { id: 'seed-mock-1', provider: 'mock', model: 'mock-baseline' },
      ]);
    } else {
      setLanes([
        { id: 'seed-mock-0', provider: 'mock', model: 'mock-fast' },
        { id: 'seed-mock-1', provider: 'mock', model: 'mock-steady' },
      ]);
    }
  }, []);

  useEffect(() => {
    if (isStandalone) {
      const seedProviders = (initialShared?.report ?? initialScenario.report).providers;
      setLanes(
        seedProviders.map((p, idx) => ({
          id: `sc-${initialShared ? 'shared' : initialScenario.id}-${p.provider}-${idx}`,
          provider: p.provider,
          model: p.model,
        })),
      );
      return;
    }
    void fetchMeta()
      .then((m) => {
        setMeta(m);
        setPrompt(m.default_prompt);
        seedLanesFromMeta(m);
      })
      .catch((e) => {
        setError(e instanceof Error ? e.message : 'Failed loading Studio metadata');
      });
  }, [initialScenario, initialShared, isStandalone, seedLanesFromMeta]);

  const loadHistory = useCallback(async () => {
    if (isStandalone) return;
    setHistoryLoading(true);
    try {
      const data = await fetchHistoryApi();
      setHistory(data);
    } catch (e) {
      showToast(e instanceof Error ? e.message : 'History load failed');
    } finally {
      setHistoryLoading(false);
    }
  }, [isStandalone, showToast]);

  useEffect(() => {
    if (activeTab === 'history' && !isStandalone) {
      void loadHistory();
    }
  }, [activeTab, isStandalone, loadHistory]);

  const handleStop = useCallback(async () => {
    if (stopSimRef.current) {
      stopSimRef.current();
      stopSimRef.current = null;
    }
    const id = activeRaceIdRef.current;
    if (id) {
      try {
        await cancelRaceApi(id);
      } catch {
        // best effort
      }
      activeRaceIdRef.current = null;
    }
    if (abortRef.current) {
      abortRef.current.abort();
      abortRef.current = null;
    }
    setIsRunning(false);
    setLivePhase('cancelled');
    showToast('Race stopped');
  }, [showToast]);

  const handleRunShowcase = useCallback(
    (requestedId?: ShowcaseScenarioId) => {
      if (stopSimRef.current) {
        stopSimRef.current();
        stopSimRef.current = null;
      }
      const targetId = requestedId ?? scenarioId;
      const scenario = SHOWCASE_SCENARIOS[targetId];
      setScenarioId(targetId);
      setSharedHardwareTag('');
      setPreset(scenario.presetId);
      setLanes(
        scenario.report.providers.map((p, idx) => ({
          id: `sc-${scenario.id}-${p.provider}-${idx}`,
          provider: p.provider,
          model: p.model,
        })),
      );
      setError(null);
      setActiveTab('workbench');
      setIsRunning(true);
      setIsShowcaseLive(true);
      setLivePhase('running');
      setLiveLanes([]);
      if (isStandalone) {
        window.history.replaceState(null, '', `#scenario=${targetId}`);
      }
      stopSimRef.current = runScenarioSimulation(
        targetId,
        (tickLanes) => setLiveLanes(tickLanes),
        (env) => {
          stopSimRef.current = null;
          setIsRunning(false);
          setLivePhase('complete');
          setLiveLanes(buildCompletedLiveLanes(env.report));
          setLiveRaceId(null);
          setReport(env.report);
          setPreviews(env.previews);
          setSourceLabel(`Simulated example · ${scenario.title}`);
          showToast('Telemetry complete — drag weight sliders or open Share Card');
        },
      );
    },
    [isStandalone, scenarioId, showToast],
  );

  const handleSelectScenario = useCallback(
    (nextId: ShowcaseScenarioId) => {
      setScenarioId(nextId);
      setSharedHardwareTag('');
      const sc = SHOWCASE_SCENARIOS[nextId];
      setPreset(sc.presetId);
      if (isStandalone) {
        window.history.replaceState(null, '', `#scenario=${nextId}`);
        setLanes(
          sc.report.providers.map((p, idx) => ({
            id: `sc-${sc.id}-${p.provider}-${idx}`,
            provider: p.provider,
            model: p.model,
          })),
        );
        setIsShowcaseLive(true);
        setLivePhase('complete');
        setLiveLanes(buildCompletedLiveLanes(sc.report));
        setLiveRaceId(null);
        setReport(sc.report);
        setPreviews(sc.previews);
        setSourceLabel(`Simulated example · ${sc.title}`);
        setActiveTab('workbench');
      }
    },
    [isStandalone],
  );

  const handleRunLive = useCallback(
    async (payload: StartRacePayload) => {
      setError(null);
      setActiveTab('workbench');
      setIsRunning(true);
      setIsShowcaseLive(false);
      setLivePhase('running');
      tpsHistoryRef.current.clear();

      try {
        const started = await startRaceApi(payload);
        activeRaceIdRef.current = started.id;
        setLiveLanes(
          started.lanes.map((l) => ({
            provider: l.provider,
            model: l.model,
            tokens: 0,
            elapsed_ms: 0,
            ttfb_ms: null,
            server_ms: null,
            live_tps: 0,
            rounds_done: 0,
            expected_rounds: payload.runs + payload.warmup,
            finished: false,
            error: null,
            ratelimit: null,
            preview: '',
            tps_history: [],
          })),
        );

        const ctrl = new AbortController();
        abortRef.current = ctrl;
        await streamRaceEvents(started.id, ctrl.signal, {
          onSnapshot: (phase, snapshotLanes) => {
            setLivePhase(phase);
            setLiveLanes(
              snapshotLanes.map((l) => ({
                ...l,
                tps_history: tpsHistoryRef.current.get(`${l.provider}\0${l.model}`) ?? [],
              })),
            );
          },
          onUpdate: (lane) => {
            const key = `${lane.provider}\0${lane.model}`;
            const hist = tpsHistoryRef.current.get(key) ?? [];
            if (lane.live_tps > 0) {
              hist.push(Number(lane.live_tps.toFixed(1)));
              if (hist.length > 28) hist.shift();
              tpsHistoryRef.current.set(key, hist);
            }
            setLiveLanes((prev) => {
              const next = [...prev];
              const idx = next.findIndex(
                (item) => item.provider === lane.provider && item.model === lane.model,
              );
              const enriched = { ...lane, tps_history: [...hist] };
              if (idx >= 0) next[idx] = enriched;
              else next.push(enriched);
              return next;
            });
          },
          onPhase: (phase) => setLivePhase(phase),
          onComplete: (env) => {
            setLivePhase('complete');
            setLiveRaceId(env.id);
            setSharedHardwareTag('');
            setReport(env.report);
            setPreviews(env.previews || []);
            setSourceLabel(null);
            if (env.record_warning) showToast(`Recorded with warning: ${env.record_warning}`);
            else showToast('Live race complete');
          },
          onCancelled: () => {
            setLivePhase('cancelled');
            showToast('Race cancelled');
          },
          onError: (msg) => {
            setLivePhase('error');
            setError(msg);
          },
        });
      } catch (e) {
        if (e instanceof DOMException && e.name === 'AbortError') return;
        setError(e instanceof Error ? e.message : 'Race failed');
      } finally {
        setIsRunning(false);
        activeRaceIdRef.current = null;
        abortRef.current = null;
      }
    },
    [showToast],
  );

  // Strict untrusted race.json parser (10 MiB cap + 256-lane cap + deep field sanitization)
  const parseReportFile = useCallback(async (file: File): Promise<RaceReport> => {
    if (file.size > MAX_DROP_BYTES) {
      throw new Error('File exceeds 10 MiB browser limit.');
    }
    const text = await file.text();
    const parsed = JSON.parse(text) as unknown;
    return sanitizeReport(parsed, MAX_DROP_LANES);
  }, []);

  const handleOpenReportFile = useCallback(
    async (file: File) => {
      try {
        const parsed = await parseReportFile(file);
        if (stopSimRef.current) {
          stopSimRef.current();
          stopSimRef.current = null;
        }
        setIsRunning(false);
        setIsShowcaseLive(false);
        setLiveRaceId(null);
        setSharedHardwareTag('');
        setLiveLanes([]);
        setReport(parsed);
        setPreviews([]);
        setSourceLabel(`Loaded: ${file.name}`);
        setActiveTab('workbench');
        showToast(`Loaded ${file.name} (${parsed.providers.length} lanes)`);
      } catch (e) {
        setError(e instanceof Error ? e.message : 'Failed loading race.json');
      }
    },
    [parseReportFile, showToast],
  );

  // Global safe drag-and-drop & keyboard shortcuts
  useEffect(() => {
    const onDragOver = (e: DragEvent) => {
      e.preventDefault();
      if (e.dataTransfer?.types.includes('Files')) setDraggingFile(true);
    };
    const onDragLeave = (e: DragEvent) => {
      if (e.relatedTarget === null) setDraggingFile(false);
    };
    const onDrop = (e: DragEvent) => {
      e.preventDefault();
      setDraggingFile(false);
      const file = e.dataTransfer?.files?.[0];
      if (file) void handleOpenReportFile(file);
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        if (installModalOpen) setInstallModalOpen(false);
        else if (cardModalOpen) setCardModalOpen(false);
        else if (isRunning) void handleStop();
      }
    };
    window.addEventListener('dragover', onDragOver);
    window.addEventListener('dragleave', onDragLeave);
    window.addEventListener('drop', onDrop);
    window.addEventListener('keydown', onKeyDown);
    return () => {
      window.removeEventListener('dragover', onDragOver);
      window.removeEventListener('dragleave', onDragLeave);
      window.removeEventListener('drop', onDrop);
      window.removeEventListener('keydown', onKeyDown);
    };
  }, [cardModalOpen, handleOpenReportFile, handleStop, installModalOpen, isRunning]);

  const copySnippet = async (title: string, code: string) => {
    setSnippet({ title, code });
    try {
      await navigator.clipboard.writeText(code);
      showToast(`Copied ${title} to clipboard`);
    } catch {
      showToast(`${title} ready below`);
    }
  };

  const defaultHardwareTag =
    sharedHardwareTag ||
    (isStandalone ? SHOWCASE_SCENARIOS[scenarioId].hardwareTag : (meta?.hardware ?? ''));

  const handleCopyShareLink = (tagOverride?: string, volOverride?: number | null) => {
    if (!report) return;
    try {
      const url = buildShareUrl(
        report,
        weights,
        tagOverride ?? defaultHardwareTag,
        volOverride !== undefined ? volOverride : monthlyVolume,
        window.location.href,
      );
      void copySnippet('Interactive Share Link (metrics only, zero backend)', url);
    } catch (e) {
      showToast(e instanceof Error ? e.message : 'Could not build share link');
    }
  };

  return (
    <div className="min-h-screen flex flex-col">
      <Topbar
        version={meta?.version ?? '1.62.0'}
        hardware={defaultHardwareTag || 'local'}
        activeTab={activeTab}
        onSelectTab={(tab) => {
          setActiveTab(tab);
          if (isStandalone && !window.location.hash.startsWith('#share=')) {
            window.history.replaceState(
              null,
              '',
              tab === 'workbench' ? `#scenario=${scenarioId}` : `#tab=${tab}`,
            );
          }
        }}
        isRunning={isRunning}
        isStandalone={isStandalone}
        theme={theme}
        onToggleTheme={() => setTheme((t) => (t === 'dark' ? 'light' : 'dark'))}
        onTriggerUpload={() => fileInputRef.current?.click()}
        onOpenInstall={isStandalone ? () => setInstallModalOpen(true) : undefined}
      />

      <input
        ref={fileInputRef}
        type="file"
        accept=".json,application/json"
        className="hidden"
        onChange={(e) => {
          const f = e.target.files?.[0];
          if (f) void handleOpenReportFile(f);
          e.target.value = '';
        }}
      />

      {/* Global Drag Overlay */}
      {draggingFile && (
        <div className="fixed inset-0 z-50 bg-blue-950/75 backdrop-blur-xs flex items-center justify-center p-6 pointer-events-none">
          <div className="rounded-2xl border-2 border-dashed border-blue-400 bg-[var(--surface-1)] px-10 py-8 text-center">
            <Upload className="w-8 h-8 text-blue-400 mx-auto mb-2" />
            <div className="text-sm font-semibold text-primary">Drop race.json to inspect</div>
            <div className="text-xs text-secondary mt-1">
              100% local client-side parsing (max 10 MiB, zero uploads)
            </div>
          </div>
        </div>
      )}

      {/* Main Content */}
      {activeTab === 'workbench' && (
        <main className="w-full max-w-[1600px] mx-auto px-4 py-4 flex flex-col lg:flex-row gap-4 flex-1">
          <Sidebar
            meta={meta}
            lanes={lanes}
            onChangeLanes={setLanes}
            preset={preset}
            onChangePreset={setPreset}
            prompt={prompt}
            onChangePrompt={setPrompt}
            isRunning={isRunning}
            isStandalone={isStandalone}
            error={error}
            scenarioId={scenarioId}
            onSelectScenario={handleSelectScenario}
            onRunLive={handleRunLive}
            onRunShowcase={handleRunShowcase}
            onStop={handleStop}
          />

          <div className="flex-1 min-w-0 flex flex-col gap-4">
            {liveLanes.length > 0 && (
              <LiveTrack
                lanes={liveLanes}
                phase={livePhase}
                isShowcase={isShowcaseLive}
                statusLabel={sourceLabel === 'Shared Snapshot' ? 'Snapshot Summary' : undefined}
              />
            )}

            {!report && liveLanes.length === 0 && (
              <section className="panel-surface rounded-2xl p-8 md:p-10 flex flex-col items-center justify-center text-center gap-5 my-auto min-h-[440px]">
                <div className="w-12 h-12 rounded-2xl bg-gradient-to-br from-blue-500/20 to-emerald-500/20 border border-blue-500/30 flex items-center justify-center">
                  <Terminal className="w-6 h-6 text-blue-400" />
                </div>
                <div className="max-w-lg">
                  <h1 className="text-lg font-bold tracking-tight text-primary">
                    Head-to-head LLM latency, goodput &amp; $/pass workbench
                  </h1>
                  <p className="text-xs text-secondary mt-2 leading-relaxed">
                    Select configured cloud providers or local engines (Ollama, MLX, vLLM, SGLang)
                    on the left to stream live SSE telemetry — or launch the 4-model showcase below
                    to inspect Welch significance, 95% CI error bars, Pareto tradeoffs, migration
                    ROI, and 2x Retina race cards immediately.
                  </p>
                </div>

                <div className="flex items-center gap-2.5 flex-wrap justify-center">
                  <button
                    type="button"
                    onClick={() => handleRunShowcase()}
                    className="inline-flex items-center gap-2 px-4 py-2.5 rounded-lg bg-blue-600 hover:bg-blue-500 text-white text-xs font-semibold shadow-sm shadow-blue-600/25 cursor-pointer"
                  >
                    <Play className="w-3.5 h-3.5 fill-current" />
                    <span>Launch 4-Model Showcase (No Keys)</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => fileInputRef.current?.click()}
                    className="inline-flex items-center gap-2 px-4 py-2.5 rounded-lg panel-elevated hover:border-blue-500/50 text-xs font-medium text-primary cursor-pointer"
                  >
                    <Upload className="w-3.5 h-3.5" />
                    <span>Open Existing race.json</span>
                  </button>
                </div>
              </section>
            )}

            {report && (
              <>
                <VerdictHeader
                  report={report}
                  sourceLabel={sourceLabel}
                  onOpenCardModal={() => setCardModalOpen(true)}
                  onCopyShareLink={() => handleCopyShareLink()}
                  onCopyCli={() =>
                    void copySnippet(
                      'Reproducible CLI Command',
                      buildCliCommand(report, weights, liveRaceId ? preset : undefined),
                    )
                  }
                  onCopyAction={() =>
                    void copySnippet(
                      'GitHub Action CI Gate YAML',
                      buildGitHubActionYaml(report, liveRaceId ? preset : undefined),
                    )
                  }
                  onDownloadJson={() => {
                    downloadBlob(
                      new Blob([JSON.stringify(report, null, 2)], { type: 'application/json' }),
                      'race.json',
                    );
                    showToast('Downloaded canonical race.json');
                  }}
                  onSendToCompare={() => setActiveTab('compare')}
                />

                {snippet && (
                  <section className="panel-surface rounded-xl p-3.5 flex flex-col gap-2 border-blue-500/35">
                    <div className="flex items-center justify-between">
                      <span className="text-xs font-mono font-semibold text-blue-400">
                        {snippet.title}
                      </span>
                      <button
                        type="button"
                        onClick={() => setSnippet(null)}
                        className="p-1 rounded panel-elevated text-muted hover:text-primary cursor-pointer"
                      >
                        <X className="w-3.5 h-3.5" />
                      </button>
                    </div>
                    <pre className="m-0 rounded-lg bg-[var(--surface-0)] border border-subtle p-3 font-mono text-[11.5px] text-secondary overflow-x-auto">
                      {snippet.code}
                    </pre>
                  </section>
                )}

                <DecisionCharts report={report} weights={weights} onChangeWeights={setWeights} />
                <RoiSimulator
                  report={report}
                  volume={monthlyVolume ?? 1_000_000}
                  onChangeVolume={(v) => setMonthlyVolume(v)}
                />
                <MetricsTable report={report} />
                <PromptMatrix previews={previews} />
              </>
            )}
          </div>
        </main>
      )}

      {activeTab === 'compare' && (
        <CompareView currentReport={report} onParseFile={parseReportFile} />
      )}

      {activeTab === 'history' && (
        <HistoryView
          history={history}
          loading={historyLoading}
          isStandalone={isStandalone}
          onRefresh={() => void loadHistory()}
          onCopyYaml={(yaml) => void copySnippet('LiteLLM Router YAML', yaml)}
        />
      )}

      {report && (
        <ShareCardModal
          open={cardModalOpen}
          onClose={() => setCardModalOpen(false)}
          report={report}
          weights={weights}
          defaultHardwareTag={defaultHardwareTag}
          monthlyVolume={monthlyVolume}
          onChangeMonthlyVolume={setMonthlyVolume}
          onCopyShareLink={(tag, vol) => handleCopyShareLink(tag, vol)}
          liveRaceId={liveRaceId}
          onToast={showToast}
        />
      )}

      {isStandalone && (
        <InstallModal
          open={installModalOpen}
          onClose={() => setInstallModalOpen(false)}
          onToast={showToast}
        />
      )}

      {toast && (
        <div
          role="status"
          aria-live="polite"
          className="fixed bottom-4 right-4 z-50 px-3.5 py-2 rounded-lg panel-surface border-blue-500/45 text-xs font-medium text-primary shadow-xl"
        >
          {toast}
        </div>
      )}
    </div>
  );
}
