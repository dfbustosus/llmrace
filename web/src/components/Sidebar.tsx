import {
  ChevronDown,
  ChevronRight,
  Cpu,
  Play,
  Plus,
  Server,
  ShieldCheck,
  Sparkles,
  Square,
  X,
} from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import {
  SHOWCASE_SCENARIO_LIST,
  SHOWCASE_SCENARIOS,
  type ShowcaseScenarioId,
} from '../lib/scenarios';
import type {
  LaneSelection,
  SloPolicyInput,
  StartRacePayload,
  StudioMeta,
} from '../types';

interface SidebarProps {
  meta: StudioMeta | null;
  lanes: LaneSelection[];
  onChangeLanes: (lanes: LaneSelection[]) => void;
  preset: string;
  onChangePreset: (preset: string) => void;
  prompt: string;
  onChangePrompt: (prompt: string) => void;
  isRunning: boolean;
  isStandalone: boolean;
  error: string | null;
  scenarioId: ShowcaseScenarioId;
  onSelectScenario: (id: ShowcaseScenarioId) => void;
  onRunLive: (payload: StartRacePayload) => void;
  onRunShowcase: (id?: ShowcaseScenarioId) => void;
  onStop: () => void;
}

export function Sidebar({
  meta,
  lanes,
  onChangeLanes,
  preset,
  onChangePreset,
  prompt,
  onChangePrompt,
  isRunning,
  isStandalone,
  error,
  scenarioId,
  onSelectScenario,
  onRunLive,
  onRunShowcase,
  onStop,
}: SidebarProps) {
  const [runs, setRuns] = useState(3);
  const [warmup, setWarmup] = useState(1);
  const [warmupMode, setWarmupMode] = useState<'same-prompt' | 'probe'>('same-prompt');
  const [concurrency, setConcurrency] = useState(1);
  const [maxTokens, setMaxTokens] = useState(256);
  const [reproducible, setReproducible] = useState(false);
  const [record, setRecord] = useState(false);
  const [systemPrompt, setSystemPrompt] = useState('');
  const [reasoningEffort, setReasoningEffort] = useState('');
  const [thinkingBudget, setThinkingBudget] = useState('');
  const [promptCache, setPromptCache] = useState('');
  const [sloTtfb, setSloTtfb] = useState('');
  const [sloGoodput, setSloGoodput] = useState('');
  const [sloErr, setSloErr] = useState('');
  const [sloCpp, setSloCpp] = useState('');
  const [judge, setJudge] = useState('');
  const [rubric, setRubric] = useState('');
  const [showAllProviders, setShowAllProviders] = useState(false);
  const [showAdvanced, setShowAdvanced] = useState(false);

  const providers = meta?.providers ?? [];
  const readyProviders = providers.filter((p) => p.available || p.id === 'mock');
  const otherProviders = providers.filter((p) => !p.available && p.id !== 'mock');
  const configuredLiveCount = providers.filter((p) => p.available && p.id !== 'mock').length;

  const totalCalls = lanes.length * (runs + warmup) * concurrency;
  const maxCalls = meta?.limits.max_total_calls ?? 512;
  const budgetRatio = Math.min(1, totalCalls / maxCalls);

  const addLane = (providerId: string, defaultModel: string) => {
    if (lanes.length >= (meta?.limits.max_providers ?? 16)) return;
    const sameProvCount = lanes.filter((l) => l.provider === providerId).length;
    const model =
      sameProvCount > 0 && providerId === 'mock'
        ? `mock-${sameProvCount + 1}`
        : defaultModel;
    onChangeLanes([
      ...lanes,
      { id: `${providerId}-${Date.now()}-${Math.random()}`, provider: providerId, model },
    ]);
  };

  const updateModel = (id: string, model: string) => {
    onChangeLanes(lanes.map((l) => (l.id === id ? { ...l, model } : l)));
  };

  const removeLane = (id: string) => {
    onChangeLanes(lanes.filter((l) => l.id !== id));
  };

  const handleSubmit = () => {
    if (isStandalone) {
      onRunShowcase();
      return;
    }
    const slo: SloPolicyInput = {};
    const parsedTtfb = parseFloat(sloTtfb);
    const parsedGp = parseFloat(sloGoodput);
    const parsedErr = parseFloat(sloErr);
    const parsedCpp = parseFloat(sloCpp);
    if (Number.isFinite(parsedTtfb) && parsedTtfb > 0) slo.max_ttfb_p95_ms = parsedTtfb;
    if (Number.isFinite(parsedGp) && parsedGp > 0) slo.min_goodput_tps = parsedGp;
    if (Number.isFinite(parsedErr) && parsedErr >= 0) slo.max_error_rate = parsedErr;
    if (Number.isFinite(parsedCpp) && parsedCpp >= 0) slo.max_cost_per_pass_usd = parsedCpp;

    const payload: StartRacePayload = {
      providers: lanes.map((l) => ({
        provider: l.provider,
        model: l.model.trim() || undefined,
      })),
      runs,
      warmup,
      warmup_mode: warmupMode,
      concurrency,
      max_tokens: maxTokens,
      reproducible,
      record,
    };
    if (preset) payload.preset = preset;
    else payload.prompt = prompt;
    if (systemPrompt.trim()) payload.system = systemPrompt.trim();
    if (reasoningEffort) payload.reasoning_effort = reasoningEffort;
    if (thinkingBudget.trim() !== '') {
      const tb = parseInt(thinkingBudget, 10);
      if (Number.isFinite(tb)) payload.thinking_budget = tb;
    }
    if (promptCache) payload.prompt_cache = promptCache;
    if (Object.keys(slo).length > 0) payload.slo = slo;
    if (judge.trim()) payload.judge = judge.trim();
    if (rubric.trim()) payload.rubric = rubric.trim();

    onRunLive(payload);
  };

  const submitRef = useRef(handleSubmit);
  submitRef.current = handleSubmit;

  // Bind Cmd+Enter / Ctrl+Enter to match the CTA shortcut badge.
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key === 'Enter' && !isRunning) {
        if (lanes.length > 0 && totalCalls <= maxCalls) {
          e.preventDefault();
          submitRef.current();
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [isRunning, lanes.length, totalCalls, maxCalls]);

  const activeScenario = SHOWCASE_SCENARIOS[scenarioId];

  return (
    <aside className="w-full lg:w-[348px] shrink-0 flex flex-col gap-3">
      {/* Showcase Callout */}
      <div className="panel-surface rounded-xl p-3.5 border-blue-500/25 bg-gradient-to-br from-blue-500/[0.08] to-emerald-500/[0.04]">
        <div className="flex items-start justify-between gap-2 mb-2">
          <div>
            <div className="text-xs font-semibold text-primary flex items-center gap-1.5">
              <Sparkles className="w-3.5 h-3.5 text-blue-400" />
              <span>Interactive 4-Model Showcase</span>
            </div>
            <p className="text-[11px] text-secondary mt-0.5 leading-relaxed">
              {isStandalone
                ? activeScenario.tagline
                : configuredLiveCount > 0
                  ? `${configuredLiveCount} live provider(s) ready below — or stream a curated shootout.`
                  : activeScenario.tagline}
            </p>
          </div>
        </div>
        <div className="grid grid-cols-3 gap-1 mb-2">
          {SHOWCASE_SCENARIO_LIST.map((sc) => (
            <button
              key={sc.id}
              type="button"
              disabled={isRunning}
              onClick={() => onSelectScenario(sc.id)}
              className={`px-2 py-1 rounded-md text-[10.5px] font-mono font-medium transition-colors cursor-pointer truncate ${
                sc.id === scenarioId
                  ? 'bg-blue-500/20 text-blue-400 border border-blue-500/40'
                  : 'panel-elevated text-secondary hover:text-primary'
              }`}
            >
              {sc.shortLabel}
            </button>
          ))}
        </div>
        <button
          type="button"
          disabled={isRunning}
          onClick={() => onRunShowcase(scenarioId)}
          className="w-full py-1.5 px-3 rounded-lg text-xs font-semibold bg-emerald-500/15 hover:bg-emerald-500/25 text-emerald-400 border border-emerald-500/35 transition-colors flex items-center justify-center gap-1.5 cursor-pointer disabled:opacity-45"
        >
          <Play className="w-3.5 h-3.5 fill-current" />
          <span>Run Interactive 4-Model Showcase</span>
        </button>
      </div>

      {/* Main Race Configuration Card */}
      <div className="panel-surface rounded-xl p-3.5 flex flex-col gap-3.5">
        {error && (
          <div className="rounded-lg bg-rose-500/10 border border-rose-500/35 px-3 py-2 text-xs text-rose-400">
            {error}
          </div>
        )}

        {/* Selected Lanes */}
        <div>
          <div className="flex items-center justify-between mb-2">
            <span className="text-[11px] font-semibold uppercase tracking-wider text-muted">
              Contestant Lanes
            </span>
            <span className="text-[11px] font-mono text-muted tabular-nums">
              {lanes.length} / {meta?.limits.max_providers ?? 16}
            </span>
          </div>

          <div className="flex flex-col gap-1.5">
            {lanes.map((lane) => (
              <div
                key={lane.id}
                className="flex items-center gap-1.5 p-1.5 rounded-lg panel-elevated"
              >
                <span className="px-2 py-1 rounded bg-blue-500/12 text-blue-400 font-mono text-[11px] font-semibold shrink-0">
                  {lane.provider}
                </span>
                <input
                  type="text"
                  value={lane.model}
                  onChange={(e) => updateModel(lane.id, e.target.value)}
                  placeholder="default model"
                  aria-label={`${lane.provider} model`}
                  className="min-w-0 flex-1 bg-transparent border border-transparent focus:border-blue-500/50 rounded px-1.5 py-0.5 text-xs font-mono text-primary outline-none"
                />
                <button
                  type="button"
                  onClick={() => removeLane(lane.id)}
                  aria-label="Remove lane"
                  className="p-1 rounded text-muted hover:text-rose-400 hover:bg-rose-500/10 transition-colors cursor-pointer"
                >
                  <X className="w-3.5 h-3.5" />
                </button>
              </div>
            ))}
            {lanes.length === 0 && (
              <div className="text-xs text-muted py-2 text-center border border-dashed border-subtle rounded-lg">
                Select providers below to populate the grid
              </div>
            )}
          </div>
        </div>

        {/* Provider Discovery Chips */}
        <div>
          <div className="flex items-center justify-between mb-1.5">
            <span className="text-[11px] font-semibold uppercase tracking-wider text-muted">
              Ready Providers &amp; Local Daemons
            </span>
          </div>
          <div className="flex flex-wrap gap-1.5">
            {readyProviders.map((p) => (
              <button
                key={p.id}
                type="button"
                onClick={() => addLane(p.id, p.default_model)}
                title={`${p.display_name} (${p.default_model})`}
                className="inline-flex items-center gap-1.5 px-2 py-1 rounded-md text-[11px] font-mono panel-elevated hover:border-blue-500/50 text-primary transition-colors cursor-pointer"
              >
                <span
                  className={`w-1.5 h-1.5 rounded-full ${
                    p.local_running || (p.available && p.id !== 'mock')
                      ? 'bg-emerald-400'
                      : 'bg-zinc-500'
                  }`}
                />
                <span>{p.id}</span>
                {p.local_running && <Server className="w-3 h-3 text-emerald-400" />}
                <Plus className="w-2.5 h-2.5 text-muted" />
              </button>
            ))}
          </div>

          {otherProviders.length > 0 && (
            <div className="mt-2">
              <button
                type="button"
                onClick={() => setShowAllProviders((v) => !v)}
                className="flex items-center gap-1 text-[11px] text-muted hover:text-secondary cursor-pointer"
              >
                {showAllProviders ? (
                  <ChevronDown className="w-3.5 h-3.5" />
                ) : (
                  <ChevronRight className="w-3.5 h-3.5" />
                )}
                <span>All {otherProviders.length} unconfigured / opt-in providers</span>
              </button>
              {showAllProviders && (
                <div className="flex flex-wrap gap-1 mt-1.5 max-h-36 overflow-y-auto pr-1">
                  {otherProviders.map((p) => (
                    <button
                      key={p.id}
                      type="button"
                      onClick={() => addLane(p.id, p.default_model)}
                      title={
                        p.api_key_env
                          ? `Requires ${p.api_key_env}`
                          : `Local daemon (${p.default_model})`
                      }
                      className="inline-flex items-center gap-1 px-2 py-0.5 rounded text-[11px] font-mono bg-[var(--surface-2)]/60 border border-subtle text-muted hover:text-primary hover:border-strong cursor-pointer"
                    >
                      <span>{p.id}</span>
                      <Plus className="w-2.5 h-2.5" />
                    </button>
                  ))}
                </div>
              )}
            </div>
          )}
        </div>

        {/* Workload / Preset */}
        <div className="flex flex-col gap-2">
          <div className="flex items-center justify-between">
            <span className="text-[11px] font-semibold uppercase tracking-wider text-muted">
              Workload
            </span>
            {preset && (
              <button
                type="button"
                onClick={() => onChangePreset('')}
                className="text-[11px] text-blue-400 hover:underline cursor-pointer"
              >
                Switch to custom prompt
              </button>
            )}
          </div>

          <div className="grid grid-cols-2 gap-1.5">
            {(meta?.presets ?? []).map((p) => {
              const active = preset === p.id;
              return (
                <button
                  key={p.id}
                  type="button"
                  onClick={() => onChangePreset(active ? '' : p.id)}
                  title={p.description}
                  className={`text-left px-2.5 py-1.5 rounded-lg border text-xs transition-colors cursor-pointer ${
                    active
                      ? 'bg-blue-500/15 border-blue-500/45 text-blue-300'
                      : 'panel-elevated text-secondary hover:text-primary hover:border-strong'
                  }`}
                >
                  <div className="font-mono font-semibold text-[11px] flex items-center justify-between">
                    <span>{p.id}</span>
                    <span className="text-[10px] opacity-70">{p.prompt_count}p</span>
                  </div>
                </button>
              );
            })}
          </div>

          {preset ? (
            <p className="text-[11px] text-secondary px-2.5 py-1.5 rounded-lg panel-elevated">
              {meta?.presets.find((p) => p.id === preset)?.description}
            </p>
          ) : (
            <textarea
              value={prompt}
              onChange={(e) => onChangePrompt(e.target.value)}
              rows={3}
              placeholder="Write one vivid paragraph about a lighthouse at dawn."
              className="w-full rounded-lg panel-elevated px-2.5 py-2 text-xs font-mono text-primary outline-none focus:border-blue-500/60 resize-y"
            />
          )}
        </div>

        {/* Rounds & Warmup */}
        <div className="grid grid-cols-3 gap-2">
          <label className="flex flex-col gap-1">
            <span className="text-[10px] font-semibold uppercase tracking-wider text-muted">
              Runs (-n)
            </span>
            <input
              type="number"
              min={1}
              max={50}
              value={runs}
              onChange={(e) => setRuns(Math.max(1, Math.min(50, parseInt(e.target.value, 10) || 1)))}
              className="rounded-lg panel-elevated px-2 py-1.5 text-xs font-mono tabular-nums text-primary outline-none focus:border-blue-500/60"
            />
          </label>
          <label className="flex flex-col gap-1">
            <span className="text-[10px] font-semibold uppercase tracking-wider text-muted">
              Warmup
            </span>
            <input
              type="number"
              min={0}
              max={10}
              value={warmup}
              onChange={(e) =>
                setWarmup(Math.max(0, Math.min(10, parseInt(e.target.value, 10) || 0)))
              }
              className="rounded-lg panel-elevated px-2 py-1.5 text-xs font-mono tabular-nums text-primary outline-none focus:border-blue-500/60"
            />
          </label>
          <label className="flex flex-col gap-1">
            <span className="text-[10px] font-semibold uppercase tracking-wider text-muted">
              Max Tok
            </span>
            <input
              type="number"
              min={1}
              max={8192}
              value={maxTokens}
              onChange={(e) =>
                setMaxTokens(Math.max(1, Math.min(8192, parseInt(e.target.value, 10) || 256)))
              }
              className="rounded-lg panel-elevated px-2 py-1.5 text-xs font-mono tabular-nums text-primary outline-none focus:border-blue-500/60"
            />
          </label>
        </div>

        {/* Collapsible Advanced Controls */}
        <div className="border-t border-subtle pt-2.5">
          <button
            type="button"
            onClick={() => setShowAdvanced((v) => !v)}
            className="w-full flex items-center justify-between text-xs font-medium text-secondary hover:text-primary cursor-pointer"
          >
            <span className="flex items-center gap-1.5">
              <ShieldCheck className="w-3.5 h-3.5 text-muted" />
              <span>Reasoning, Cache, SLO Gate &amp; Judge</span>
            </span>
            {showAdvanced ? (
              <ChevronDown className="w-3.5 h-3.5" />
            ) : (
              <ChevronRight className="w-3.5 h-3.5" />
            )}
          </button>

          {showAdvanced && (
            <div className="mt-3 flex flex-col gap-2.5">
              <div className="grid grid-cols-2 gap-2">
                <label className="flex flex-col gap-1">
                  <span className="text-[10px] uppercase text-muted font-semibold">Concurrency</span>
                  <input
                    type="number"
                    min={1}
                    max={16}
                    value={concurrency}
                    onChange={(e) =>
                      setConcurrency(Math.max(1, Math.min(16, parseInt(e.target.value, 10) || 1)))
                    }
                    className="rounded-lg panel-elevated px-2 py-1 text-xs font-mono text-primary"
                  />
                </label>
                <label className="flex flex-col gap-1">
                  <span className="text-[10px] uppercase text-muted font-semibold">Warmup Mode</span>
                  <select
                    value={warmupMode}
                    onChange={(e) => setWarmupMode(e.target.value as 'same-prompt' | 'probe')}
                    className="rounded-lg panel-elevated px-2 py-1 text-xs font-mono text-primary"
                  >
                    <option value="same-prompt">same-prompt</option>
                    <option value="probe">probe (clean cache)</option>
                  </select>
                </label>
              </div>

              <div className="grid grid-cols-2 gap-2">
                <label className="flex flex-col gap-1">
                  <span className="text-[10px] uppercase text-muted font-semibold">
                    Reasoning Effort
                  </span>
                  <select
                    value={reasoningEffort}
                    onChange={(e) => setReasoningEffort(e.target.value)}
                    className="rounded-lg panel-elevated px-2 py-1 text-xs font-mono text-primary"
                  >
                    <option value="">default</option>
                    <option value="off">off</option>
                    <option value="minimal">minimal</option>
                    <option value="low">low</option>
                    <option value="medium">medium</option>
                    <option value="high">high</option>
                  </select>
                </label>
                <label className="flex flex-col gap-1">
                  <span className="text-[10px] uppercase text-muted font-semibold">
                    Prompt Cache
                  </span>
                  <select
                    value={promptCache}
                    onChange={(e) => setPromptCache(e.target.value)}
                    className="rounded-lg panel-elevated px-2 py-1 text-xs font-mono text-primary"
                  >
                    <option value="">off</option>
                    <option value="5m">5m ephemeral</option>
                    <option value="1h">1h extended</option>
                  </select>
                </label>
              </div>

              <label className="flex flex-col gap-1">
                <span className="text-[10px] uppercase text-muted font-semibold">
                  Thinking Budget (tokens)
                </span>
                <input
                  type="number"
                  min={0}
                  max={8192}
                  value={thinkingBudget}
                  onChange={(e) => setThinkingBudget(e.target.value)}
                  placeholder="optional"
                  className="rounded-lg panel-elevated px-2 py-1 text-xs font-mono text-primary"
                />
              </label>

              <label className="flex flex-col gap-1">
                <span className="text-[10px] uppercase text-muted font-semibold">
                  System Prompt
                </span>
                <textarea
                  value={systemPrompt}
                  onChange={(e) => setSystemPrompt(e.target.value)}
                  rows={2}
                  placeholder="Optional system prompt"
                  className="rounded-lg panel-elevated px-2 py-1 text-xs font-mono text-primary"
                />
              </label>

              <div className="grid grid-cols-2 gap-2">
                <label className="flex flex-col gap-1">
                  <span className="text-[10px] uppercase text-muted font-semibold">
                    SLO TTFT p95 (ms)
                  </span>
                  <input
                    type="number"
                    step="any"
                    value={sloTtfb}
                    onChange={(e) => setSloTtfb(e.target.value)}
                    placeholder="1500"
                    className="rounded-lg panel-elevated px-2 py-1 text-xs font-mono text-primary"
                  />
                </label>
                <label className="flex flex-col gap-1">
                  <span className="text-[10px] uppercase text-muted font-semibold">
                    SLO Min tok/s
                  </span>
                  <input
                    type="number"
                    step="any"
                    value={sloGoodput}
                    onChange={(e) => setSloGoodput(e.target.value)}
                    placeholder="40"
                    className="rounded-lg panel-elevated px-2 py-1 text-xs font-mono text-primary"
                  />
                </label>
                <label className="flex flex-col gap-1">
                  <span className="text-[10px] uppercase text-muted font-semibold">
                    SLO Max Err Rate
                  </span>
                  <input
                    type="number"
                    step="0.01"
                    min={0}
                    max={1}
                    value={sloErr}
                    onChange={(e) => setSloErr(e.target.value)}
                    placeholder="0.05"
                    className="rounded-lg panel-elevated px-2 py-1 text-xs font-mono text-primary"
                  />
                </label>
                <label className="flex flex-col gap-1">
                  <span className="text-[10px] uppercase text-muted font-semibold">
                    SLO Max $/pass
                  </span>
                  <input
                    type="number"
                    step="0.0001"
                    value={sloCpp}
                    onChange={(e) => setSloCpp(e.target.value)}
                    placeholder="0.02"
                    className="rounded-lg panel-elevated px-2 py-1 text-xs font-mono text-primary"
                  />
                </label>
              </div>

              <label className="flex flex-col gap-1">
                <span className="text-[10px] uppercase text-muted font-semibold">
                  LLM Judge (built-in provider[=model])
                </span>
                <input
                  type="text"
                  value={judge}
                  onChange={(e) => setJudge(e.target.value)}
                  placeholder="openai=gpt-4o-mini or mock"
                  className="rounded-lg panel-elevated px-2 py-1 text-xs font-mono text-primary"
                />
              </label>

              <label className="flex flex-col gap-1">
                <span className="text-[10px] uppercase text-muted font-semibold">
                  Judge Rubric
                </span>
                <textarea
                  value={rubric}
                  onChange={(e) => setRubric(e.target.value)}
                  rows={2}
                  placeholder="Optional grading criteria"
                  className="rounded-lg panel-elevated px-2 py-1 text-xs font-mono text-primary"
                />
              </label>

              <div className="flex flex-col gap-1.5 pt-1">
                <label className="flex items-center gap-2 text-xs text-secondary cursor-pointer">
                  <input
                    type="checkbox"
                    checked={reproducible}
                    onChange={(e) => setReproducible(e.target.checked)}
                    className="accent-blue-500"
                  />
                  <span>Reproducible (temp=0, seed=0)</span>
                </label>
                <label className="flex items-center gap-2 text-xs text-secondary cursor-pointer">
                  <input
                    type="checkbox"
                    checked={record}
                    onChange={(e) => setRecord(e.target.checked)}
                    className="accent-blue-500"
                  />
                  <span>Record to local history ({meta?.storage ?? 'jsonl'})</span>
                </label>
              </div>
            </div>
          )}
        </div>

        {/* Call Budget Bar & Run CTA */}
        <div className="pt-2 border-t border-subtle flex flex-col gap-2">
          <div className="flex items-center justify-between text-[11px] font-mono text-muted tabular-nums">
            <span className="flex items-center gap-1">
              <Cpu className="w-3 h-3" /> Call Budget
            </span>
            <span className={totalCalls > maxCalls ? 'text-rose-400 font-semibold' : ''}>
              {totalCalls} / {maxCalls} reqs
            </span>
          </div>
          <div className="h-1 rounded-full bg-[var(--surface-3)] overflow-hidden">
            <div
              className={`h-full rounded-full transition-all ${
                totalCalls > maxCalls ? 'bg-rose-500' : 'bg-blue-500/80'
              }`}
              style={{ width: `${Math.round(budgetRatio * 100)}%` }}
            />
          </div>

          {!isRunning ? (
            <button
              type="button"
              disabled={lanes.length === 0 || totalCalls > maxCalls}
              onClick={handleSubmit}
              className="w-full py-2.5 px-4 rounded-lg bg-blue-600 hover:bg-blue-500 text-white text-xs font-semibold shadow-sm shadow-blue-600/25 transition-all flex items-center justify-center gap-2 cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed"
            >
              <Play className="w-3.5 h-3.5 fill-current" />
              <span>{isStandalone ? 'Replay Benchmark' : 'Start Live Race'}</span>
              <kbd className="ml-1 px-1.5 py-0.5 text-[10px] font-mono rounded bg-white/15 text-white/90">
                ⌘↵
              </kbd>
            </button>
          ) : (
            <button
              type="button"
              onClick={onStop}
              className="w-full py-2.5 px-4 rounded-lg bg-rose-600 hover:bg-rose-500 text-white text-xs font-semibold shadow-sm shadow-rose-600/25 transition-all flex items-center justify-center gap-2 cursor-pointer"
            >
              <Square className="w-3.5 h-3.5 fill-current" />
              <span>Stop Race</span>
              <kbd className="ml-1 px-1.5 py-0.5 text-[10px] font-mono rounded bg-white/15 text-white/90">
                Esc
              </kbd>
            </button>
          )}
        </div>
      </div>
    </aside>
  );
}
