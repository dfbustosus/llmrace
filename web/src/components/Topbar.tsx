import {
  Activity,
  GitCompareArrows,
  History,
  Moon,
  Sun,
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
}: TopbarProps) {
  const navItems: Array<{ id: ActiveTab; label: string; icon: typeof Activity }> = [
    { id: 'workbench', label: 'Workbench', icon: Activity },
    { id: 'compare', label: 'Regression Diff', icon: GitCompareArrows },
    { id: 'history', label: 'History & Router', icon: History },
  ];

  return (
    <header className="sticky top-0 z-30 h-13 border-b border-subtle bg-[var(--surface-1)]/95 backdrop-blur-sm px-4 flex items-center justify-between gap-3">
      <div className="flex items-center gap-3 min-w-0">
        <div className="flex items-center gap-2 shrink-0">
          <div className="w-7 h-7 rounded-lg bg-gradient-to-br from-blue-500 to-cyan-400 flex items-center justify-center shadow-sm shadow-blue-500/25">
            <svg viewBox="0 0 20 20" className="w-4 h-4 text-white" fill="none">
              <path
                d="M3 15V4.5m0 0h10.5l-2 3.75 2 3.75H3"
                stroke="currentColor"
                strokeWidth="2"
                strokeLinecap="round"
                strokeLinejoin="round"
              />
            </svg>
          </div>
          <span className="font-bold tracking-tight text-sm text-primary">llmrace</span>
          <span className="px-1.5 py-0.5 text-[10px] font-mono font-semibold uppercase tracking-wider rounded bg-blue-500/15 text-blue-400 border border-blue-500/30">
            Studio
          </span>
        </div>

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

        <div className="hidden lg:inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full text-[11px] font-mono panel-elevated text-secondary">
          <span
            className={`w-1.5 h-1.5 rounded-full ${
              isRunning
                ? 'bg-emerald-400 animate-pulse'
                : isStandalone
                  ? 'bg-violet-400'
                  : 'bg-emerald-500/80'
            }`}
          />
          <span>
            {isRunning ? 'Streaming SSE' : isStandalone ? 'Browser Sandbox' : '127.0.0.1 Live'}
          </span>
        </div>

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
