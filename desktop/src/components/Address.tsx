import type { ReactNode } from "react";
import type { SearchConfig } from "../lib/types";

type Span = [number, number];

/** Part of an address, with the matching characters highlighted */
function Characters({ address, from, to, spans }: { address: string; from: number; to: number; spans: Span[] }) {
  const parts: ReactNode[] = [];
  let at = from;
  for (const [start, end] of spans) {
    const [a, b] = [Math.max(start, at), Math.min(end, to)];
    if (b <= a) continue;
    parts.push(address.slice(at, a), <b key={a} className="font-semibold text-accent">{address.slice(a, b)}</b>);
    at = b;
  }
  return <>{parts}{address.slice(at, to)}</>;
}

/** An address on one line. If there is no room for it, it is shortened where nothing matches. */
export function Address({ address, spans }: { address: string; spans: Span[] }) {
  const sorted = [...spans].sort((a, b) => a[0] - b[0]);
  // The characters before the cut are the first to go
  const spare = 16;
  const free = (cut: number) => cut >= spare && sorted.every(([a, b]) => b <= cut - spare || a >= cut);
  const cut = [address.length - 10, ...sorted.map(([a]) => a)].find(free) ?? address.length - 10;
  return (
    <span className="flex min-w-0 overflow-hidden font-mono text-[13px] text-text-2" title={address}>
      <span className="truncate">
        <Characters address={address} from={0} to={cut} spans={sorted} />
      </span>
      <span className="shrink-0">
        <Characters address={address} from={cut} to={address.length} spans={sorted} />
      </span>
    </span>
  );
}

/** What was searched for or found, such as ALGO...MOON */
export function MatchText({ text }: { text: string }) {
  return (
    <span className="font-mono text-[13px] font-semibold">
      {text.split("...").map((part, i) => (
        <span key={i}>
          {i > 0 && <span className="font-normal text-text-3">…</span>}
          {part}
        </span>
      ))}
    </span>
  );
}

const PLACES = { start: "at the start", end: "at the end", either: "at the start or end", anywhere: "anywhere" };

const fileName = (path: string | null) => path?.split(/[\\/]/).pop() ?? "a file";

/** The text of a search, with its options underneath */
export function SearchText({ config: c }: { config: SearchConfig }) {
  let text: string;
  const options: string[] = [];
  if (c.mode === "words") {
    const w = c.words;
    text = "Word phrases";
    options.push(
      `${w.phraseLen} letters`,
      w.maxParts === 1 ? "1 word" : `up to ${w.maxParts} words`,
      { builtIn: "common words", bip39: "BIP\u201139 list", file: fileName(w.file) }[w.source],
    );
  } else if (c.mode === "patterns") {
    const all = c.patterns.split(" ");
    text = all.slice(0, 3).join(", ") + (all.length > 3 ? ` and ${(all.length - 3).toLocaleString()} more` : "");
    options.push(PLACES[c.place]);
    if (c.stop === "eachOnce" && all.length > 1) options.push("each once");
  } else {
    text = `${c.prefix}...${c.suffix}`;
  }
  if (c.lookalikes && c.mode !== "words") options.push("look-alikes");
  if (c.account === "falcon-1024") options.push("Falcon\u20111024");
  return (
    <>
      <MatchText text={text} />
      {options.length > 0 && <div className="text-xs text-text-3 first-letter:uppercase">{options.join(", ")}</div>}
    </>
  );
}
