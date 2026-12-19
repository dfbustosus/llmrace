import {
  Activity,
  ExternalLink,
  GitCompareArrows,
  History,
  Moon,
  Sun,
  Terminal,
  Upload,
} from 'lucide-react';
import type { ActiveTab } from '../types';

interface TopbarProps {
  version: string;
  hardware: string;
  activeTab: ActiveTab;
  onSelectTab: (tab: ActiveTab) => void;
  isRunning: boolean;
  isStandalone: boolean;
  theme: 'dark' | 'light';
  onToggleTheme: () => void;
  onTriggerUpload: () => void;
  onOpenInstall?: () => void;
}

export function Topbar({
  version,
  hardware,
  activeTab,
  onSelectTab,
  isRunning,
  isStandalone,
  theme,
  onToggleTheme,
  onTriggerUpload,
  onOpenInstall,
}: TopbarProps) {
  const navItems: Array<{ id: ActiveTab; label: string; icon: typeof Activity }> = [
    { id: 'workbench', label: 'Workbench', icon: Activity },
    { id: 'compare', label: 'Regression Diff', icon: GitCompareArrows },
    { id: 'history', label: 'History & Router', icon: History },
  ];

  const brandMark = (
    <>
      <svg viewBox="0 0 32 32" className="w-7 h-7 shrink-0" fill="none" aria-hidden="true">
        <rect width="32" height="32" rx="8" fill="#121622" />
        <rect
          x="0.75"
          y="0.75"
          width="30.5"
          height="30.5"
          rx="7.25"
          stroke="rgba(255,255,255,0.14)"
          strokeWidth="1.5"
        />
        <rect x="6" y="8" width="17" height="3.6" rx="1.8" fill="#34d399" />
        <circle cx="25.2" cy="9.8" r="1.8" fill="#6ee7b7" />
        <rect x="6" y="14.2" width="14.5" height="3.6" rx="1.8" fill="#38bdf8" />
        <rect x="6" y="20.4" width="9.5" height="3.6" rx="1.8" fill="#64748b" />
      </svg>
      <span className="font-bold tracking-tight text-sm text-primary">llmrace</span>
      <span className="px-1.5 py-0.5 text-[10px] font-mono font-semibold uppercase tracking-wider rounded bg-sky-500/12 text-sky-400 border border-sky-500/30">
        Studio
      </span>
    </>
  );

  return (
    <header className="sticky top-0 z-30 h-13 border-b border-subtle bg-[var(--surface-1)]/95 backdrop-blur-sm px-4 flex items-center justify-between gap-3">
      <div className="flex items-center gap-3 min-w-0">
        {isStandalone ? (
          <a
            href="../"
            className="flex items-center gap-2 shrink-0 hover:opacity-90 transition-opacity"
            title="llmrace home"
          >
            {brandMark}
          </a>
        ) : (
          <div className="flex items-center gap-2 shrink-0">{brandMark}</div>
        )}

        <div className="hidden md:flex items-center gap-1.5 text-[11px] font-mono text-muted">
          <span className="px-2 py-0.5 rounded-md panel-elevated">v{version}</span>
          <span className="px-2 py-0.5 rounded-md panel-elevated truncate max-w-[200px]">
            {hardware}
          </span>
        </div>
      </div>

      <nav
        aria-label="Primary navigation"
        className="flex items-center gap-1 p-1 rounded-lg bg-[var(--surface-2)] border border-subtle"
      >
        {navItems.map(({ id, label, icon: Icon }) => {
          const active = activeTab === id;
          return (
            <button
              key={id}
              type="button"
              onClick={() => onSelectTab(id)}
              className={`flex items-center gap-1.5 px-2.5 py-1 rounded-md text-xs font-medium transition-colors cursor-pointer ${
                active
                  ? 'bg-blue-500/15 text-blue-400 border border-blue-500/30 shadow-xs'
                  : 'text-secondary hover:text-primary border border-transparent'
              }`}
            >
              <Icon className="w-3.5 h-3.5" />
              <span>{label}</span>
            </button>
          );
        })}
      </nav>

      <div className="flex items-center gap-2 shrink-0">
        <button
          type="button"
          onClick={onTriggerUpload}
          className="hidden sm:inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg text-xs font-medium panel-elevated hover:border-blue-500/50 transition-colors cursor-pointer text-secondary hover:text-primary"
          title="Drop or select any race.json file (client-side only)"
        >
          <Upload className="w-3.5 h-3.5" />
          <span>Open JSON</span>
        </button>

        {isStandalone ? (
          <>
            <a
              href="../leaderboard/"
              className="hidden xl:inline-flex items-center gap-1 px-2.5 py-1.5 rounded-lg text-xs font-medium text-secondary hover:text-primary transition-colors"
            >
              Leaderboard
            </a>
            <a
              href="../docs/"
              className="hidden xl:inline-flex items-center gap-1 px-2.5 py-1.5 rounded-lg text-xs font-medium text-secondary hover:text-primary transition-colors"
            >
              Docs
            </a>
            {onOpenInstall && (
              <button
                type="button"
                onClick={onOpenInstall}
                className="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg text-xs font-semibold bg-sky-500 hover:bg-sky-400 text-slate-950 shadow-xs transition-colors cursor-pointer"
              >
                <Terminal className="w-3.5 h-3.5" />
                <span>Run Locally</span>
              </button>
            )}
            <a
              href="https://github.com/dfbustosus/llmrace"
              target="_blank"
              rel="noopener noreferrer"
              className="hidden lg:inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg text-xs font-medium panel-elevated hover:border-sky-500/50 text-secondary hover:text-primary transition-colors"
            >
              <span>GitHub</span>
              <ExternalLink className="w-3 h-3" />
            </a>
          </>
        ) : (
          <div className="hidden lg:inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full text-[11px] font-mono panel-elevated text-secondary">
            <span
              className={`w-1.5 h-1.5 rounded-full ${
                isRunning ? 'bg-emerald-400 animate-pulse' : 'bg-emerald-500/80'
              }`}
            />
            <span>{isRunning ? 'Streaming SSE' : '127.0.0.1 Live'}</span>
          </div>
        )}

        <button
          type="button"
          onClick={onToggleTheme}
          className="p-1.5 rounded-lg panel-elevated text-secondary hover:text-primary transition-colors cursor-pointer"
          aria-label="Toggle color theme"
          title="Toggle dark / light mode"
        >
          {theme === 'dark' ? <Sun className="w-4 h-4" /> : <Moon className="w-4 h-4" />}
        </button>
      </div>
    </header>
  );
}
