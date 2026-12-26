import { History, Info, LayoutDashboard, Settings, Zap, type LucideIcon } from "lucide-react";
import { formatRate } from "../lib/format";
import { useApp, useLive, type Page } from "../lib/state";
import { Logo } from "./Logo";
import { PhaseBadge } from "./ui";

const PAGES: { page: Page; label: string; icon: LucideIcon }[] = [
  { page: "dashboard", label: "Dashboard", icon: LayoutDashboard },
  { page: "history", label: "Search history", icon: History },
  { page: "gpu", label: "GPU", icon: Zap },
  { page: "settings", label: "Settings", icon: Settings },
  { page: "about", label: "About", icon: Info },
];

export function Sidebar() {
  const { page, setPage } = useApp();
  return (
    <aside className="flex w-[232px] shrink-0 flex-col px-3 pt-3 pb-4">
      <div className="mb-6 flex items-center gap-3 px-2">
        <Logo size={36} />
        <div className="font-display leading-tight font-semibold">
          Algorand
          <br />
          Vanity Generator
        </div>
      </div>
      <nav aria-label="Pages" className="flex flex-col gap-1">
        {PAGES.map(({ page: target, label, icon: Icon }) => (
          <button
            key={target}
            type="button"
            aria-current={page === target ? "page" : undefined}
            onClick={() => setPage(target)}
            className={`relative flex h-10 items-center gap-3 rounded-lg px-3 text-left font-medium transition duration-150 ${
              page === target ? "bg-selected text-text shadow-card" : "text-text-2 hover:bg-raised/60 hover:text-text"
            }`}
          >
            <span
              className={`absolute left-0 h-4 w-[3px] rounded-full bg-accent transition-transform duration-200 ${page === target ? "" : "scale-y-0"}`}
            />
            <Icon size={18} aria-hidden />
            {label}
          </button>
        ))}
      </nav>
      <SearchSummary />
    </aside>
  );
}

/** Keeps a running search in view on every page */
function SearchSummary() {
  const { active, setPage } = useApp();
  const { progress } = useLive();
  if (!active) return null;
  return (
    <button
      type="button"
      onClick={() => setPage("dashboard")}
      className="mt-auto animate-page rounded-xl border border-line bg-panel p-3 text-left transition hover:border-line-strong"
    >
      <PhaseBadge phase={progress.phase} />
      <div className="mt-2.5 font-semibold">{formatRate(progress.rate)}</div>
      <div className="text-[13px] text-text-2">
        {progress.done.toLocaleString()} {progress.goal !== null && `of ${progress.goal.toLocaleString()} `}found
      </div>
    </button>
  );
}
