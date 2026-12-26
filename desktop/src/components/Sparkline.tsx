import { useState, type PointerEvent } from "react";
import { formatClock, formatRate } from "../lib/format";
import type { Sample } from "../lib/state";

const W = 600;
const H = 84;
const SLOTS = 60;

/** Speed over the last minute, from zero. Takes the height that is left over. Hover for the value at a moment. */
export function Sparkline({ samples }: { samples: Sample[] }) {
  const [hover, setHover] = useState<number | null>(null);
  if (samples.length < 2) {
    return (
      <div className="grid max-h-[220px] min-h-16 flex-1 place-items-center rounded-lg border border-dashed border-line text-[13px] text-text-3">
        Speed over the last minute appears here
      </div>
    );
  }
  const max = Math.max(...samples.map((s) => s.rate)) * 1.15;
  const x = (i: number) => ((SLOTS - samples.length + i) / (SLOTS - 1)) * W;
  const y = (rate: number) => H - (rate / max) * (H - 4);
  const line = samples.map((s, i) => `${i ? "L" : "M"}${x(i).toFixed(1)},${y(s.rate).toFixed(1)}`).join("");
  const last = samples.length - 1;
  const area = `${line}L${W},${H}L${x(0).toFixed(1)},${H}Z`;

  const move = (e: PointerEvent<HTMLDivElement>) => {
    const box = e.currentTarget.getBoundingClientRect();
    const slot = Math.round(((e.clientX - box.left) / box.width) * (SLOTS - 1));
    setHover(Math.min(last, Math.max(0, slot - (SLOTS - samples.length))));
  };
  const at = hover === null ? null : samples[Math.min(hover, last)];
  const left = hover === null ? 0 : (x(Math.min(hover, last)) / W) * 100;

  return (
    <div
      className="relative max-h-[220px] min-h-16 flex-1"
      role="img"
      aria-label={`Speed over the last minute, now ${formatRate(samples[last]!.rate)}`}
      onPointerMove={move}
      onPointerLeave={() => setHover(null)}
    >
      <svg viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" className="absolute inset-0 size-full overflow-visible" aria-hidden>
        <defs>
          <linearGradient id="speed" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0" stopColor="var(--accent)" stopOpacity="0.22" />
            <stop offset="1" stopColor="var(--accent)" stopOpacity="0" />
          </linearGradient>
        </defs>
        <line x1="0" x2={W} y1={H} y2={H} stroke="var(--line)" vectorEffect="non-scaling-stroke" />
        <path d={area} fill="url(#speed)" />
        <path d={line} fill="none" stroke="var(--accent)" strokeWidth="2" strokeLinejoin="round" vectorEffect="non-scaling-stroke" />
      </svg>
      {at && (
        <>
          <span className="pointer-events-none absolute inset-y-0 w-px bg-line-strong" style={{ left: `${left}%` }} />
          <span
            className="pointer-events-none absolute size-2.5 -translate-1/2 rounded-full border-2 border-card bg-accent"
            style={{ left: `${left}%`, top: `${(y(at.rate) / H) * 100}%` }}
          />
          <span
            className="pointer-events-none absolute top-1 z-10 rounded-lg border border-line bg-raised px-2.5 py-1.5 text-xs whitespace-nowrap shadow-pop"
            style={left > 60 ? { right: `calc(${100 - left}% + 10px)` } : { left: `calc(${left}% + 10px)` }}
          >
            <b className="font-semibold">{formatRate(at.rate)}</b> <span className="text-text-2">at {formatClock(at.elapsedMs)}</span>
          </span>
        </>
      )}
    </div>
  );
}
