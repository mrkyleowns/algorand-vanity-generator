import { Component, type ReactNode } from "react";
import { Sidebar } from "./components/Sidebar";
import { Toasts } from "./components/Toasts";
import { Button } from "./components/ui";
import { useApp } from "./lib/state";
import { AboutPage } from "./pages/AboutPage";
import { Dashboard } from "./pages/Dashboard";
import { GpuPage } from "./pages/GpuPage";
import { HistoryPage } from "./pages/HistoryPage";
import { SettingsPage } from "./pages/SettingsPage";

const PAGES = { dashboard: Dashboard, history: HistoryPage, gpu: GpuPage, settings: SettingsPage, about: AboutPage };

export function App() {
  const { page } = useApp();
  const Page = PAGES[page];
  return (
    <div className="flex h-full">
      <Sidebar />
      <main key={page} className="@container flex-1 overflow-y-auto rounded-tl-xl border-t border-l border-line bg-panel">
        <div className="mx-auto flex max-w-[1320px] animate-page flex-col gap-5 px-8 py-7">
          <Page />
        </div>
      </main>
      <Toasts />
    </div>
  );
}

export function Problem({ text }: { text: string }) {
  return (
    <div className="grid h-full place-items-center">
      <div className="max-w-md text-center">
        <h1 className="font-display text-xl font-semibold">The window ran into a problem</h1>
        <p className="mt-2 mb-5 text-text-2">{text} Reloading keeps your wallets and any running search.</p>
        <Button look="primary" onClick={() => location.reload()}>
          Reload
        </Button>
      </div>
    </div>
  );
}

/** A mistake in the interface must not cost anyone their wallets: those are in the backend, so reload */
export class ErrorBoundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  render() {
    return this.state.failed ? <Problem text="Something could not be displayed." /> : this.props.children;
  }
}
