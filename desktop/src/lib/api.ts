import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Exported, GpuInfo, GpuTest, HistoryEntry, Outlook, Progress, SearchConfig, Settings, Snapshot, TestKind, TestLoad, Wallet } from "./types";

/** Every call the page makes to the Rust backend */
export const api = {
  snapshot: () => invoke<Snapshot>("snapshot"),
  gpuInfo: () => invoke<GpuInfo>("gpu_info"),
  checkSearch: (config: SearchConfig) => invoke<Outlook>("check_search", { config }),
  /** Patterns from a file that the user picks, one per line. Null if they cancel. */
  loadPatterns: () => invoke<string | null>("load_patterns"),
  pickWordFile: () => invoke<string | null>("pick_word_file"),
  startSearch: (config: SearchConfig) => invoke<Progress>("start_search", { config }),
  stopSearch: () => invoke<void>("stop_search"),
  startGpuTest: (kind: TestKind, load: TestLoad) => invoke<GpuTest>("start_gpu_test", { kind, load }),
  stopGpuTest: () => invoke<void>("stop_gpu_test"),
  /** Asks for confirmation in a Windows dialog. Null if the user says no. */
  revealPhrase: (id: number) => invoke<string[] | null>("reveal_phrase", { id }),
  hidePhrase: () => invoke<void>("hide_phrase"),
  /** All wallets if `ids` is null. Null if the user cancels. */
  exportWallets: (ids: number[] | null, withPhrases: boolean) =>
    invoke<Exported | null>("export_wallets", { ids, withPhrases }),
  removeWallets: (ids: number[] | null) => invoke<boolean>("remove_wallets", { ids }),
  history: () => invoke<HistoryEntry[]>("history"),
  deleteHistory: (id: number | null) => invoke<HistoryEntry[]>("delete_history", { id }),
  saveSettings: (settings: Settings) => invoke<Settings>("save_settings", { settings }),
  pickFolder: () => invoke<string | null>("pick_folder"),

  onProgress: (handle: (p: Progress) => void) => listen<Progress>("search-progress", (e) => handle(e.payload)),
  onWallets: (handle: (w: Wallet[]) => void) => listen<Wallet[]>("wallets-found", (e) => handle(e.payload)),
  onGpuTest: (handle: (t: GpuTest) => void) => listen<GpuTest>("gpu-test", (e) => handle(e.payload)),
};
