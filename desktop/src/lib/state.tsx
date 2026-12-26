import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { api } from "./api";
import {
  isActive, type Device, type GpuInfo, type GpuTest, type HistoryEntry, type Progress, type SearchConfig, type Settings,
  type Snapshot, type TestKind, type TestLoad, type Wallet,
} from "./types";

export type Page = "dashboard" | "history" | "gpu" | "settings" | "about";
export type Gpu = { state: "checking" } | ({ state: "ready" } & GpuInfo) | { state: "missing"; reason: string };
export interface Toast {
  id: number;
  kind: "success" | "error";
  text: string;
}
/** Speed at a moment of the current search */
export interface Sample {
  elapsedMs: number;
  rate: number;
}

interface App {
  page: Page;
  setPage: (page: Page) => void;
  version: string;
  cpuThreads: number;
  maxCount: number;
  gpu: Gpu;
  /** The latest speed test, tuning run or accuracy check */
  gpuTest: GpuTest | null;
  startGpuTest: (kind: TestKind, load: TestLoad) => Promise<void>;
  /** Is a search being prepared, running or stopping? */
  active: boolean;
  wallets: Wallet[];
  history: HistoryEntry[];
  settings: Settings;
  /** What is filled in on the dashboard */
  draft: SearchConfig;
  setDraft: (change: Partial<SearchConfig>) => void;
  start: (config: SearchConfig) => Promise<boolean>;
  stop: () => void;
  changeSettings: (change: Partial<Settings>) => Promise<void>;
  deleteHistory: (id: number | null) => Promise<void>;
  exportWallets: (ids: number[] | null, withPhrases: boolean) => Promise<void>;
  removeWallets: (ids: number[] | null) => Promise<void>;
  toasts: Toast[];
  toast: (kind: Toast["kind"], text: string) => void;
  dismissToast: (id: number) => void;
}

/** Changes four times a second during a search, so it is kept apart from the rest */
interface Live {
  progress: Progress;
  samples: Sample[];
}

const AppContext = createContext<App | null>(null);
const LiveContext = createContext<Live | null>(null);

function useRequired<T>(value: T | null): T {
  if (value === null) throw new Error("used outside AppProvider");
  return value;
}
export const useApp = () => useRequired(useContext(AppContext));
export const useLive = () => useRequired(useContext(LiveContext));

const MAX_SAMPLES = 60;

function addSample(samples: Sample[], p: Progress): Sample[] {
  const last = samples.at(-1);
  if (last && p.elapsedMs < last.elapsedMs) samples = []; // a new search
  if (p.phase !== "running" || p.rate <= 0) return p.attempts === 0 ? [] : samples;
  if (last && samples.length > 0 && p.elapsedMs - last.elapsedMs < 1000) return samples;
  return [...samples, { elapsedMs: p.elapsedMs, rate: p.rate }].slice(-MAX_SAMPLES);
}

export function AppProvider({ snapshot, children }: { snapshot: Snapshot; children: ReactNode }) {
  const [page, setPage] = useState<Page>("dashboard");
  const [live, setLive] = useState<Live>({ progress: snapshot.progress, samples: [] });
  const [wallets, setWallets] = useState(snapshot.wallets);
  const [history, setHistory] = useState(snapshot.history);
  const [settings, setSettings] = useState(snapshot.settings);
  const [draft, setDraftState] = useState<SearchConfig>(
    snapshot.progress.phase === "idle" ? snapshot.settings.defaults : snapshot.progress.config,
  );
  const [gpu, setGpu] = useState<Gpu>({ state: "checking" });
  const [gpuTest, setGpuTest] = useState(snapshot.gpuTest);
  const [toasts, setToasts] = useState<Toast[]>([]);
  const nextToast = useRef(1);
  const active = isActive(live.progress.phase);

  const dismissToast = useCallback((id: number) => setToasts((all) => all.filter((t) => t.id !== id)), []);
  const toast = useCallback(
    (kind: Toast["kind"], text: string) => {
      const id = nextToast.current++;
      setToasts((all) => [...all.slice(-2), { id, kind, text }]);
      setTimeout(() => dismissToast(id), kind === "error" ? 12_000 : 6_000);
    },
    [dismissToast],
  );
  const showError = useCallback((e: unknown) => toast("error", e instanceof Error ? e.message : String(e)), [toast]);

  const onProgress = useCallback(
    (progress: Progress) => setLive((old) => ({ progress, samples: addSample(old.samples, progress) })),
    [],
  );

  useEffect(() => {
    const subscriptions = [
      api.onProgress(onProgress),
      api.onWallets((found) =>
        setWallets((all) => {
          const known = new Set(all.map((w) => w.id));
          return [...all, ...found.filter((w) => !known.has(w.id))];
        }),
      ),
      api.onGpuTest(setGpuTest),
    ];
    // Catch up with anything that happened before the events were connected
    Promise.all(subscriptions)
      .then(api.snapshot)
      .then((s) => {
        onProgress(s.progress);
        setWallets(s.wallets);
        setGpuTest(s.gpuTest);
      })
      .catch(showError);
    return () => subscriptions.forEach((s) => void s.then((unlisten) => unlisten()));
  }, [onProgress, showError]);

  // The history changes when a search starts and when it ends
  useEffect(() => {
    api.history().then(setHistory, showError);
  }, [active, showError]);

  useEffect(() => {
    const dark = matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const theme = settings.theme === "system" ? (dark.matches ? "dark" : "light") : settings.theme;
      document.documentElement.dataset.theme = theme;
    };
    apply();
    dark.addEventListener("change", apply);
    return () => dark.removeEventListener("change", apply);
  }, [settings.theme]);

  const setDraft = useCallback((change: Partial<SearchConfig>) => setDraftState((d) => ({ ...d, ...change })), []);

  // Once there has been a search, the form shows that one
  const used = useRef(snapshot.progress.phase !== "idle");
  const start = useCallback(
    async (config: SearchConfig) => {
      used.current = true;
      try {
        onProgress(await api.startSearch(config));
        return true;
      } catch (e) {
        showError(e);
        return false;
      }
    },
    [onProgress, showError],
  );
  const stop = useCallback(() => void api.stopSearch().catch(showError), [showError]);
  const startGpuTest = useCallback(
    (kind: TestKind, load: TestLoad) => api.startGpuTest(kind, load).then(setGpuTest, showError),
    [showError],
  );

  // A change shows at once. Saving follows one at a time, skipping to the newest, so that a slider
  // being dragged neither jumps back nor loses steps.
  const newest = useRef(settings);
  const saving = useRef(false);
  const show = useCallback((s: Settings) => setSettings((newest.current = s)), []);
  const changeSettings = useCallback(
    async (change: Partial<Settings>) => {
      show({ ...newest.current, ...change });
      if (saving.current) return;
      saving.current = true;
      try {
        let sent: Settings, saved: Settings;
        do {
          sent = newest.current;
          saved = await api.saveSettings(sent);
        } while (newest.current !== sent);
        show(saved);
      } catch (e) {
        showError(e);
        await api.snapshot().then((s) => show(s.settings), showError);
      } finally {
        saving.current = false;
      }
    },
    [show, showError],
  );

  useEffect(() => {
    // A GPU is far faster than the CPU, so searches use it unless the user has chosen a default
    const pick = (device: Device) => {
      const { autoDevice, defaults } = newest.current;
      if (!autoDevice) return;
      show({ ...newest.current, defaults: { ...defaults, device } });
      if (!used.current) setDraft({ device });
    };
    api.gpuInfo().then(
      (found) => {
        setGpu({ state: "ready", ...found });
        pick("gpu");
      },
      (reason) => {
        setGpu({ state: "missing", reason: String(reason) });
        pick("cpu");
      },
    );
  }, [setDraft, show]);

  const deleteHistory = useCallback(
    (id: number | null) => api.deleteHistory(id).then(setHistory, showError),
    [showError],
  );

  const exportWallets = useCallback(
    async (ids: number[] | null, withPhrases: boolean) => {
      try {
        const done = await api.exportWallets(ids, withPhrases);
        if (!done) return;
        const what = done.count === 1 ? "1 wallet" : `${done.count} wallets`;
        toast("success", done.added ? `Added ${what} to ${done.path}` : `Saved ${what} to ${done.path}`);
        setWallets((await api.snapshot()).wallets);
      } catch (e) {
        showError(e);
      }
    },
    [showError, toast],
  );

  const removeWallets = useCallback(
    async (ids: number[] | null) => {
      try {
        if (await api.removeWallets(ids)) setWallets((await api.snapshot()).wallets);
      } catch (e) {
        showError(e);
      }
    },
    [showError],
  );

  const { version, cpuThreads, maxCount } = snapshot;
  const app = useMemo<App>(
    () => ({
      page, setPage, version, cpuThreads, maxCount, gpu, gpuTest, startGpuTest, active, wallets, history, settings, draft, setDraft, start,
      stop, changeSettings, deleteHistory, exportWallets, removeWallets, toasts, toast, dismissToast,
    }),
    [
      page, version, cpuThreads, maxCount, gpu, gpuTest, startGpuTest, active, wallets, history, settings, draft, setDraft, start, stop,
      changeSettings, deleteHistory, exportWallets, removeWallets, toasts, toast, dismissToast,
    ],
  );

  return (
    <AppContext.Provider value={app}>
      <LiveContext.Provider value={live}>{children}</LiveContext.Provider>
    </AppContext.Provider>
  );
}
