import { CircleAlert, Cpu, FolderOpen, Play, Square, Zap } from "lucide-react";
import { useEffect, useId, useMemo, useState, type ReactNode } from "react";
import { api } from "../lib/api";
import { formatAbout, formatCount } from "../lib/format";
import { useApp, useLive, type Gpu } from "../lib/state";
import type { Device, HistoryEntry, Outlook, SearchConfig, WordOptions } from "../lib/types";
import { Button, Card, CardTitle, FormRow, NumberField, Segmented, Slider, Toggle } from "./ui";

/** Checks the search as you type. The rules live in the Rust backend. */
function useOutlook(draft: SearchConfig): Outlook | null {
  const [outlook, setOutlook] = useState<Outlook | null>(null);
  // Threads change nothing, and a slider sends many changes
  const key = useMemo(() => JSON.stringify({ ...draft, threads: 1 }), [draft]);
  useEffect(() => {
    let current = true;
    api.checkSearch(JSON.parse(key) as SearchConfig).then((o) => current && setOutlook(o), console.error);
    return () => {
      current = false;
    };
  }, [key]);
  return outlook;
}

/** Word phrases are only searched for on the GPU */
const deviceOf = (c: SearchConfig): Device => (c.mode === "words" ? "gpu" : c.device);

/** Addresses per second from one CPU thread, very roughly. A Ryzen 7 9800X3D does 61,000 and 2,400 with every thread busy. */
const THREAD_RATE = { ed25519: 40_000, "falcon-1024": 1_500 };
/** How many times faster a GPU makes ordinary addresses */
const GPU_FALCON = 750;

/** Speed to expect from this search, going by the last one like it, or else by the hardware */
function expectedRate(draft: SearchConfig, history: HistoryEntry[], gpu: Gpu): { rate: number; measured: boolean } | null {
  const device = deviceOf(draft);
  const usable = history.filter((h) => h.config.account === draft.account && deviceOf(h.config) === device && h.elapsedMs >= 1000 && h.attempts > 0);
  const alike = usable.find((h) => h.config.mode === draft.mode && (draft.mode !== "patterns" || h.config.place === draft.place));
  const last = alike ?? usable[0];
  if (last) {
    const rate = last.attempts / (last.elapsedMs / 1000);
    return { rate: device === "gpu" ? rate : (rate * draft.threads) / last.config.threads, measured: true };
  }
  if (device === "cpu") return { rate: THREAD_RATE[draft.account] * draft.threads, measured: false };
  return gpu.state === "ready" ? { rate: draft.account === "ed25519" ? gpu.rate : gpu.rate / GPU_FALCON, measured: false } : null;
}

interface PanelProps {
  draft: SearchConfig;
  setDraft: (change: Partial<SearchConfig>) => void;
  errors: Outlook["errors"];
  locked: boolean;
}

export function SearchForm() {
  const { draft, setDraft, start, stop, active, gpu, cpuThreads, maxCount } = useApp();
  const { progress } = useLive();
  const outlook = useOutlook(draft);
  const [starting, setStarting] = useState(false);
  const device = deviceOf(draft);
  const usable = !!outlook?.chance && !(device === "gpu" && gpu.state !== "ready");
  const locked = active || starting;
  const panel = { draft, setDraft, errors: outlook?.errors ?? {}, locked };

  const submit = async () => {
    if (!usable || locked) return;
    setStarting(true);
    await start(draft);
    setStarting(false);
  };

  return (
    <Card className="flex flex-col p-5">
      <CardTitle>Search configuration</CardTitle>
      <form
        className="mt-4 flex flex-1 flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        <Segmented
          label="Kind of search"
          value={draft.mode}
          disabled={locked}
          onChange={(mode) => setDraft({ mode, ...(mode !== "patterns" && draft.stop === "eachOnce" && { stop: "count" }) })}
          options={[
            { value: "ends", label: "Prefix / suffix", title: "One address with the text you want at the start, at the end, or both" },
            { value: "patterns", label: "Patterns", title: "Any of several texts, at the start, at the end or anywhere" },
            { value: "words", label: "Word phrases", title: "Any readable phrase made of common words" },
          ]}
        />
        {draft.mode === "ends" && <EndsPanel {...panel} />}
        {draft.mode === "patterns" && <PatternsPanel {...panel} submit={submit} />}
        {draft.mode === "words" && <WordsPanel {...panel} />}
        {draft.mode !== "words" && (
          <FormRow label="Look-alike digits" hint="Also accept A=4  E=3  G=6  S=5  T=7  Z=2">
            {(id) => <Toggle labelledBy={id} checked={draft.lookalikes} disabled={locked} onChange={(lookalikes) => setDraft({ lookalikes })} />}
          </FormRow>
        )}
        <FormRow label="Falcon-1024 addresses" hint="Made to resist quantum computers. Slower, and not every wallet app supports them.">
          {(id) => <Toggle labelledBy={id} checked={draft.account === "falcon-1024"} disabled={locked} onChange={(on) => setDraft({ account: on ? "falcon-1024" : "ed25519" })} />}
        </FormRow>
        <Expectation draft={draft} outlook={outlook} />

        <Labelled label="Search on">
          <Segmented
            label="Search on"
            value={device}
            disabled={locked}
            onChange={(value) => setDraft({ device: value })}
            options={[
              {
                value: "cpu",
                label: <><Cpu size={15} aria-hidden /> CPU</>,
                disabled: draft.mode === "words",
                title: draft.mode === "words" ? "Word phrases need the GPU" : undefined,
              },
              {
                value: "gpu",
                label: <><Zap size={15} aria-hidden /> GPU</>,
                disabled: gpu.state !== "ready",
                title: gpu.state === "ready" ? gpu.name : gpu.state === "missing" ? gpu.reason : "Looking for a GPU",
              },
            ]}
          />
          {gpu.state === "missing" && (
            <p className="text-xs text-text-3">
              {draft.mode === "words" ? "Word phrases need the GPU, which is unavailable." : "GPU search is unavailable."} {gpu.reason}
            </p>
          )}
        </Labelled>
        {device === "cpu" && (
          <Labelled label="CPU threads" value={`${draft.threads} of ${cpuThreads}`}>
            <Slider label="CPU threads" min={1} max={cpuThreads} value={draft.threads} disabled={locked} onChange={(threads) => setDraft({ threads })} />
          </Labelled>
        )}

        <Labelled label="Stop when">
          <Segmented
            label="Stop when"
            value={draft.stop}
            disabled={locked}
            onChange={(value) => setDraft({ stop: value })}
            options={[
              { value: "count" as const, label: "Enough found" },
              ...(draft.mode === "patterns" ? [{ value: "eachOnce" as const, label: "Each found once" }] : []),
              { value: "never" as const, label: "I press Stop" },
            ]}
          />
        </Labelled>
        {draft.stop === "count" && (
          <FormRow label="Addresses to find">
            {() => <NumberField label="Number of addresses to find" value={draft.count} max={maxCount} disabled={locked} onChange={(count) => setDraft({ count })} />}
          </FormRow>
        )}

        {/* Stays in view when the form is taller than the window */}
        <div className="sticky bottom-0 -mx-5 mt-auto -mb-5 flex gap-3 rounded-b-xl bg-card px-5 pt-2 pb-5">
          <Button type="submit" look="primary" size="lg" icon={Play} className="flex-1" disabled={!usable || locked}>
            Start search
          </Button>
          <Button look="danger" size="lg" icon={Square} disabled={!active || progress.phase === "stopping"} onClick={stop}>
            Stop
          </Button>
        </div>
      </form>
    </Card>
  );
}

function EndsPanel({ draft, setDraft, errors, locked }: PanelProps) {
  return (
    <div className="grid grid-cols-2 gap-3">
      <TextField label="Prefix" hint="starts with" value={draft.prefix} error={errors.prefix} disabled={locked} onChange={(prefix) => setDraft({ prefix })} autoFocus />
      <TextField label="Suffix" hint="ends with" value={draft.suffix} error={errors.suffix} disabled={locked} onChange={(suffix) => setDraft({ suffix })} />
    </div>
  );
}

const FIELD = "w-full rounded-lg border bg-field px-3 font-mono text-base font-semibold transition select-text placeholder:font-normal placeholder:text-text-3 focus:outline-2 focus:-outline-offset-1 disabled:opacity-60";
const fieldColors = (error: boolean) => (error ? "border-danger focus:outline-danger" : "border-line-strong hover:border-text-3 focus:outline-accent");

function PatternsPanel({ draft, setDraft, errors, locked, submit }: PanelProps & { submit: () => Promise<void> }) {
  const { toast } = useApp();
  const id = useId();
  // An empty field is not a mistake yet
  const error = draft.patterns.trim() ? errors.patterns : undefined;
  const load = async () => {
    try {
      const patterns = await api.loadPatterns();
      if (patterns) setDraft({ patterns });
    } catch (e) {
      toast("error", String(e));
    }
  };
  return (
    <>
      <div>
        <div className="mb-1 flex items-center justify-between">
          <label htmlFor={id} className="font-medium">Look for any of these</label>
          <Button look="ghost" size="sm" icon={FolderOpen} className="-mr-2" disabled={locked} title="A JSON list such as [&quot;algo&quot;, &quot;rand&quot;], or a text file with one pattern per line" onClick={() => void load()}>
            Load file
          </Button>
        </div>
        <textarea
          id={id}
          rows={3}
          value={draft.patterns}
          disabled={locked}
          onChange={(e) => setDraft({ patterns: e.target.value })}
          onKeyDown={(e) => {
            if (e.key === "Enter" && e.ctrlKey) void submit();
          }}
          aria-invalid={!!error}
          aria-describedby={error ? PROBLEM : undefined}
          placeholder="ALGO RAND ROCKS"
          spellCheck={false}
          autoComplete="off"
          className={`${FIELD} ${fieldColors(!!error)} block resize-none py-2 uppercase placeholder:normal-case`}
        />
      </div>
      <Labelled label="Position in the address">
        <Segmented
          label="Position in the address"
          value={draft.place}
          disabled={locked}
          onChange={(place) => setDraft({ place })}
          options={[
            { value: "start", label: "Start" },
            { value: "end", label: "End" },
            { value: "either", label: "Start or end" },
            { value: "anywhere", label: "Anywhere" },
          ]}
        />
      </Labelled>
    </>
  );
}

function WordsPanel({ draft, setDraft, locked }: PanelProps) {
  const { words } = draft;
  const { toast } = useApp();
  const set = (change: Partial<WordOptions>) => setDraft({ words: { ...words, ...change } });
  const pick = async () => {
    try {
      const file = await api.pickWordFile();
      if (file) set({ source: "file", file });
    } catch (e) {
      toast("error", String(e));
    }
  };
  const number = (key: "phraseLen" | "maxParts" | "minWordLen" | "maxWords" | "maxPhrases", label: string, max: number, hint?: string, step?: number) => (
    <FormRow label={label} hint={hint}>
      {() => <NumberField label={label} value={words[key]} max={max} step={step} disabled={locked} onChange={(n) => set({ [key]: n })} />}
    </FormRow>
  );
  return (
    <>
      <Labelled label="Word list">
        <Segmented
          label="Word list"
          value={words.source}
          disabled={locked}
          onChange={(source) => (source === "file" && !words.file ? void pick() : set({ source }))}
          options={[
            { value: "builtIn", label: "Common words" },
            { value: "bip39", label: "BIP-39" },
            { value: "file", label: "My file" },
          ]}
        />
        {words.source === "file" && (
          <div className="flex items-center gap-2 text-[13px] text-text-2">
            <span className="min-w-0 flex-1 truncate" title={words.file ?? undefined}>{words.file}</span>
            <Button look="ghost" size="sm" icon={FolderOpen} className="-mr-2" disabled={locked} onClick={() => void pick()}>
              Change
            </Button>
          </div>
        )}
      </Labelled>
      {number("phraseLen", "Letters in the phrase", 40)}
      {number("maxParts", "Words per phrase, at most", 4)}
      <details className="group rounded-lg border border-line">
        <summary className="px-3 py-2 text-[13px] font-medium text-text-2 hover:text-text">More word options</summary>
        <div className="flex flex-col gap-3 border-t border-line p-3">
          {number("minWordLen", "Shortest word", 40)}
          {number("maxWords", "Words to use", 100_000, "From the top of the list", 500)}
          {number("maxPhrases", "Phrase limit", 1_000_000_000, "Many phrases need a lot of memory", 10_000_000)}
          <FormRow label="Keep all words" hint="Also filler words and blocked ones">
            {(id) => <Toggle labelledBy={id} checked={words.keepAll} disabled={locked} onChange={(keepAll) => set({ keepAll })} />}
          </FormRow>
        </div>
      </details>
    </>
  );
}

function Labelled({ label, value, children }: { label: string; value?: string; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex justify-between">
        <span className="font-medium">{label}</span>
        {value && <span className="text-text-2">{value}</span>}
      </div>
      {children}
    </div>
  );
}

function TextField({ label, hint, value, error, disabled, onChange, autoFocus }: {
  label: string;
  hint: string;
  value: string;
  error?: string;
  disabled: boolean;
  onChange: (value: string) => void;
  autoFocus?: boolean;
}) {
  const id = useId();
  return (
    <div className="min-w-0">
      <label htmlFor={id} className="mb-1.5 flex items-baseline justify-between font-medium">
        {label} <span className="text-xs font-normal text-text-3">{hint}</span>
      </label>
      <input
        id={id}
        value={value}
        disabled={disabled}
        autoFocus={autoFocus}
        onChange={(e) => onChange(e.target.value)}
        aria-invalid={!!error}
        aria-describedby={error ? PROBLEM : undefined}
        placeholder={label === "Prefix" ? "ALGO" : "Optional"}
        maxLength={58}
        spellCheck={false}
        autoComplete="off"
        className={`${FIELD} ${fieldColors(!!error)} h-11 uppercase placeholder:normal-case`}
      />
    </div>
  );
}

/** Where a problem with the fields above is explained */
const PROBLEM = "search-problem";

/** How rare a match is, and how long it should take */
function Expectation({ draft, outlook }: { draft: SearchConfig; outlook: Outlook | null }) {
  const { history, gpu } = useApp();
  // Room for two lines, so that the form does not move while someone is typing
  const box = "min-h-[calc(2lh+1.25rem)] rounded-lg px-3 py-2.5 text-[13px]";
  const plain = `${box} content-center bg-raised/60 text-text-2`;
  const empty = draft.mode === "ends" ? !draft.prefix.trim() && !draft.suffix.trim() : draft.mode === "patterns" && !draft.patterns.trim();
  const hint = <p className={plain}>Use the letters A-Z and the digits 2-7. Each extra character makes a match 32 times rarer.</p>;
  if (empty || !outlook) return hint;
  const { prefix, suffix, both, patterns, words } = outlook.errors;
  const problem = prefix && suffix && prefix !== suffix ? `Prefix: ${prefix}` : prefix ?? suffix ?? both ?? patterns ?? words;
  if (problem) {
    return (
      <p id={PROBLEM} className={`${box} flex gap-2 bg-danger-soft text-danger`}>
        <CircleAlert size={16} className="mt-px shrink-0" aria-hidden /> <span className="min-w-0 break-words">{problem}</span>
      </p>
    );
  }
  if (!outlook.chance) return hint;
  const strong = (text: string) => <b className="font-semibold text-text">{text}</b>;
  const speed = expectedRate(draft, history, gpu);
  const addresses = outlook.addresses ?? 1 / outlook.chance;
  const seconds = speed && addresses / speed.rate;
  const many = outlook.patterns > 1;
  const what = draft.mode === "words"
    ? "starts with one of them"
    : many
      ? `matches one of your ${outlook.patterns.toLocaleString()} patterns`
      : draft.mode === "ends" && draft.prefix.trim() && draft.suffix.trim() ? "matches both" : "matches";
  const goal = draft.stop === "never" ? " between matches" : draft.stop === "eachOnce" ? (many ? " until each one is found" : "") : draft.count > 1 ? " for all of them" : "";
  return (
    <p className={plain}>
      {outlook.phrases !== null && <>{strong((outlook.words ?? 0).toLocaleString())} words make {strong(formatCount(outlook.phrases))} phrases. </>}
      About {strong(`1 in ${formatCount(1 / outlook.chance)}`)} addresses {what}
      {outlook.spellings !== null && outlook.spellings > 1 && <>, in any of {strong(formatCount(outlook.spellings))} spellings</>}.
      {seconds !== null && (
        <> Expect {seconds < 1 ? "less than" : speed?.measured ? "about" : "roughly"} {strong(seconds < 1 ? "a second" : formatAbout(seconds))}{goal}.</>
      )}
    </p>
  );
}
