import { Check, Copy, ExternalLink, ShieldCheck, Terminal, X } from 'lucide-react';
import { useState } from 'react';

interface InstallModalProps {
  open: boolean;
  onClose: () => void;
  onToast: (msg: string) => void;
}

interface InstallChannel {
  id: string;
  label: string;
  note: string;
  command: string;
}

const INSTALL_CHANNELS: InstallChannel[] = [
  {
    id: 'brew',
    label: 'Homebrew',
    note: 'macOS & Linux — installs single static binary, then launches Studio locally',
    command: 'brew install dfbustosus/tap/llmrace\nllmrace --ui',
  },
  {
    id: 'uvx',
    label: 'uvx / Python',
    note: 'Zero-install via uv (or pip install llmrace for typed Python API)',
    command: 'uvx llmrace --ui',
  },
  {
    id: 'cargo',
    label: 'Cargo Binstall',
    note: 'Prebuilt static binary — zero Rust compile wait',
    command: 'cargo binstall llmrace\nllmrace --ui',
  },
  {
    id: 'curl',
    label: 'Shell / Nix',
    note: 'SHA-256 verified prebuilt binary installer (macOS & Linux)',
    command:
      'curl -fsSL https://raw.githubusercontent.com/dfbustosus/llmrace/main/install.sh | sh\nllmrace --ui',
  },
  {
    id: 'docker',
    label: 'Docker (GHCR)',
    note: 'Multi-arch amd64/arm64 container (3 MB scratch image also available)',
    command: 'docker run --rm -e OPENAI_API_KEY ghcr.io/dfbustosus/llmrace openai -n 5 --card',
  },
  {
    id: 'local',
    label: 'Local GPU / Apple Silicon',
    note: 'Auto-discover running Ollama, MLX, llama.cpp, vLLM, SGLang, or LM Studio',
    command: 'llmrace --local --winner --card',
  },
  {
    id: 'mcp',
    label: 'MCP (Claude / Cursor)',
    note: 'Give coding agents live LLM benchmarking & CI SLO gate tools',
    command: 'claude mcp add llmrace -- uvx llmrace --mcp',
  },
];

export function InstallModal({ open, onClose, onToast }: InstallModalProps) {
  const [channelId, setChannelId] = useState<string>('brew');
  const [copied, setCopied] = useState(false);

  if (!open) return null;

  const active = INSTALL_CHANNELS.find((c) => c.id === channelId) ?? INSTALL_CHANNELS[0];

  const handleCopy = async () => {
    try {
      await navigator.clipboard.writeText(active.command);
      setCopied(true);
      onToast(`Copied ${active.label} command`);
      window.setTimeout(() => setCopied(false), 1800);
    } catch {
      onToast('Select and copy the command below');
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 bg-black/75 backdrop-blur-xs flex items-center justify-center p-4"
      onClick={onClose}
    >
      <div
        className="w-full max-w-xl panel-surface rounded-2xl p-5 flex flex-col gap-4 shadow-2xl border-strong"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center justify-between gap-3">
          <div className="flex items-center gap-2">
            <Terminal className="w-4 h-4 text-blue-400" />
            <h2 className="text-sm font-semibold text-primary">
              Run llmrace Studio Locally on Your Own Models
            </h2>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close install modal"
            className="p-1.5 rounded-lg panel-elevated text-muted hover:text-primary cursor-pointer"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <p className="text-xs text-secondary leading-relaxed">
          Race 26+ cloud providers (OpenAI, Anthropic, Groq, Gemini, OpenRouter, Bedrock, Vertex)
          and local engines (MLX, Ollama, llama.cpp, vLLM, SGLang) head-to-head on your own
          machine. API keys stay strictly in your local environment.
        </p>

        <div className="flex flex-wrap gap-1.5">
          {INSTALL_CHANNELS.map((ch) => (
            <button
              key={ch.id}
              type="button"
              onClick={() => setChannelId(ch.id)}
              className={`px-2.5 py-1 rounded-lg text-xs font-medium cursor-pointer transition-colors ${
                ch.id === active.id
                  ? 'bg-blue-500/20 text-blue-400 border border-blue-500/40'
                  : 'panel-elevated text-secondary hover:text-primary'
              }`}
            >
              {ch.label}
            </button>
          ))}
        </div>

        <div className="rounded-xl bg-[var(--surface-0)] border border-subtle p-3.5 flex flex-col gap-2">
          <div className="flex items-center justify-between gap-2">
            <span className="text-[11px] text-muted">{active.note}</span>
            <button
              type="button"
              onClick={() => void handleCopy()}
              className="inline-flex items-center gap-1 px-2.5 py-1 rounded-md panel-elevated hover:border-blue-500/50 text-[11px] font-medium text-primary cursor-pointer shrink-0"
            >
              {copied ? (
                <>
                  <Check className="w-3 h-3 text-emerald-400" />
                  <span>Copied</span>
                </>
              ) : (
                <>
                  <Copy className="w-3 h-3" />
                  <span>Copy</span>
                </>
              )}
            </button>
          </div>
          <pre className="m-0 font-mono text-xs text-emerald-400 overflow-x-auto leading-relaxed">
            {active.command}
          </pre>
        </div>

        <div className="flex items-center justify-between gap-3 flex-wrap pt-1 border-t border-subtle">
          <span className="inline-flex items-center gap-1.5 text-[11px] text-muted">
            <ShieldCheck className="w-3.5 h-3.5 text-emerald-400" />
            100% safe Rust · zero telemetry · strictly 127.0.0.1
          </span>
          <a
            href="https://github.com/dfbustosus/llmrace"
            target="_blank"
            rel="noopener noreferrer"
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-blue-600 hover:bg-blue-500 text-white text-xs font-semibold"
          >
            <span>Star on GitHub</span>
            <ExternalLink className="w-3.5 h-3.5" />
          </a>
        </div>
      </div>
    </div>
  );
}
