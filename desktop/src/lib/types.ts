// Mirrors src-tauri/src/model.rs, query.rs, bench.rs and commands.rs

export type Device = "cpu" | "gpu";
/** Ordinary accounts, or those that should withstand quantum computers */
export type Account = "ed25519" | "falcon-1024";
export type Theme = "dark" | "light" | "system";

/** A prefix and suffix, any of several patterns, or any phrase of common words */
export type Mode = "ends" | "patterns" | "words";
export type Place = "start" | "end" | "either" | "anywhere";
export type StopWhen = "count" | "eachOnce" | "never";
export type WordSource = "builtIn" | "bip39" | "file";

export interface WordOptions {
  source: WordSource;
  file: string | null;
  phraseLen: number;
  maxParts: number;
  minWordLen: number;
  maxWords: number;
  /** Also use filler words and the blocked ones */
  keepAll: boolean;
  maxPhrases: number;
}

export interface SearchConfig {
  account: Account;
  mode: Mode;
  prefix: string;
  suffix: string;
  /** As typed: separated by spaces, commas or new lines */
  patterns: string;
  place: Place;
  lookalikes: boolean;
  words: WordOptions;
  stop: StopWhen;
  /** Number of addresses to find */
  count: number;
  threads: number;
  device: Device;
}

export type Phase =
  | "idle"
  | "preparing"
  | "running"
  | "stopping"
  | "complete"
  | "stopped"
  | "failed"
  | "interrupted";

export interface Progress {
  phase: Phase;
  message: string | null;
  config: SearchConfig;
  attempts: number;
  /** Addresses per second, smoothed */
  rate: number;
  averageRate: number;
  elapsedMs: number;
  /** Wallets found */
  found: number;
  /** Progress towards the goal: wallets, or patterns if each is wanted once */
  done: number;
  /** Null if the search only ends when the user stops it */
  goal: number | null;
  /** Chance that one address matches something that is still wanted */
  chance: number;
  /** The first few patterns still being searched for */
  bars: Bar[];
  /** Patterns that are not in `bars` */
  more: number;
  /** The last wallet that was found */
  newest: number | null;
}

export interface Bar {
  name: string;
  chance: number;
  /** Chance that a match would have turned up since the last one */
  chanceByNow: number;
}

/** The public side of a wallet. Recovery phrases stay in the Rust backend. */
export interface Wallet {
  id: number;
  account: Account;
  address: string;
  /** What matches, such as "ALGO..." or "LETTERS RAP" */
  label: string;
  /** The matching characters of the address, as start and end */
  spans: [number, number][];
  foundAt: number;
  exported: boolean;
}

export interface HistoryEntry {
  id: number;
  config: SearchConfig;
  startedAt: number;
  elapsedMs: number;
  attempts: number;
  found: number;
  phase: Phase;
}

/** A GPU that searches can use */
export interface GpuInfo {
  name: string;
  /** Addresses per second to expect, very roughly */
  rate: number;
}

export interface GpuSettings {
  /** Keys per thread per launch */
  iters: number;
  /** Keys sharing one inversion */
  batch: number;
  /** Bits of the lookup table's window */
  window: number;
}

export type TestKind = "speed" | "tune" | "check";
export type TestLoad = "start" | "end" | "anywhere" | "words" | "falcon";

export interface GpuTest {
  kind: TestKind;
  load: TestLoad;
  rows: { name: string | null; settings: GpuSettings | null; rate: number | null; detail: string | null }[];
  /** How many rows there will be */
  steps: number;
  best: GpuSettings | null;
  /** Null while it is running */
  outcome: "passed" | "failed" | "stopped" | null;
  message: string | null;
}

export interface Settings {
  theme: Theme;
  defaults: SearchConfig;
  /** Search on the GPU if there is one that can be used. Off once the user has chosen a default. */
  autoDevice: boolean;
  gpu: GpuSettings;
  exportDir: string | null;
  notifyMatch: boolean;
  notifyFinish: boolean;
  confirmClose: boolean;
  keepAwake: boolean;
  saveHistory: boolean;
}

export interface Snapshot {
  progress: Progress;
  wallets: Wallet[];
  settings: Settings;
  history: HistoryEntry[];
  version: string;
  cpuThreads: number;
  maxCount: number;
  gpuTest: GpuTest | null;
}

/** What the form says about a search before it starts */
export interface Outlook {
  errors: Partial<Record<"prefix" | "suffix" | "both" | "patterns" | "words", string>>;
  chance: number | null;
  /** Addresses to check, on average, until the search ends by itself */
  addresses: number | null;
  patterns: number;
  /** Ways to write the text that count as a match, if it is a single one */
  spellings: number | null;
  words: number | null;
  phrases: number | null;
}

export interface Exported {
  path: string;
  count: number;
  /** The wallets were added to a file that already had some */
  added: boolean;
}

export const isActive = (phase: Phase) => phase === "preparing" || phase === "running" || phase === "stopping";
