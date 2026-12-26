import { CircleAlert, CircleCheck, Cpu, Gauge, Hash, Hourglass, Timer, Wallet, Zap, type LucideIcon } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { formatAbout, formatChance, formatClock, formatRate, shortAddress, splitRate } from "../lib/format";
import { useApp, useLive } from "../lib/state";
import type { Bar } from "../lib/types";
import { AnimatedNumber } from "./AnimatedNumber";
import { Sparkline } from "./Sparkline";
import { Card, CardTitle, Meter, Notice, PhaseBadge } from "./ui";

/** True once this has been the case for a while, so that nothing flashes by */
function useLasting(now: boolean, ms: number): boolean {
  const [lasting, setLasting] = useState(false);
  useEffect(() => {
    if (!now) return;
    const timer = setTimeout(() => setLasting(true), ms);
    return () => {
      clearTimeout(timer);
      setLasting(false);
    };
  }, [now, ms]);
  return now && lasting;
}

export function LiveStats() {
  const { gpu, wallets } = useApp();
  const { progress: p, samples } = useLive();
  const running = p.phase === "running" || p.phase === "stopping";
  // After a search, its average is the figure that still means something
  const ended = !running && p.averageRate > 0;
  const speed = ended ? p.averageRate : p.rate;
  const [value, unit] = splitRate(speed);
  const waiting = p.attempts > 0 && p.phase !== "complete";
  const onGpu = p.config.device === "gpu";
  const perMatch = p.chance > 0 && speed > 0 ? 1 / (p.chance * speed) : null;
  // Only the first start of a GPU takes long
  const preparing = useLasting(p.phase === "preparing", 500);
  // The list of wallets can be below the edge of the window
  const newest = running ? undefined : wallets.find((w) => w.id === p.newest);

  return (
    <Card className="flex flex-col gap-5 p-5">
      <div className="flex items-center justify-between">
        <CardTitle>Live statistics</CardTitle>
        <PhaseBadge phase={p.phase} />
      </div>

      {p.message && <Notice icon={CircleAlert} role="alert" look={p.phase === "failed" ? "bad" : "plain"}>{p.message}</Notice>}
      {preparing && <Notice icon={Zap}>Getting the GPU ready. The first time, this can take a minute.</Notice>}
      {newest && (
        <Notice icon={CircleCheck} look="good" action={<button type="button" className="shrink-0 font-semibold underline-offset-2 hover:underline" onClick={showWallets}>Show</button>}>
          {p.found === 1 ? <>Found <span className="font-mono font-semibold" title={newest.address}>{shortAddress(newest.address)}</span></> : `Found ${p.found.toLocaleString()} wallets`}
        </Notice>
      )}

      <div>
        <div className="text-[13px] text-text-2">{ended ? "Average speed" : "Current speed"}</div>
        <div className="mt-0.5 flex items-baseline gap-2">
          <span className="font-display text-[52px] leading-none font-semibold tracking-tight">
            {value}
            {unit && <span className="ml-1.5 text-[28px] text-text-2">{unit}</span>}
          </span>
          <span className="text-[13px] text-text-2">addresses per second</span>
        </div>
      </div>
      <Sparkline samples={samples} />

      <div className="grid grid-cols-2 gap-6">
        {p.goal === null && p.phase !== "idle" ? (
          <div className="text-[13px]">
            <div className="mb-1 flex justify-between">
              <span className="text-text-2">Wallets found</span>
              <b className="font-semibold">{p.found.toLocaleString()}</b>
            </div>
            <span className="text-text-3">{waiting && running ? "Runs until you press Stop" : "No limit was set"}</span>
          </div>
        ) : (
          <Goal
            label={p.config.stop === "eachOnce" ? "Patterns found" : "Wallets found"}
            value={p.goal === null ? "-" : `${p.done.toLocaleString()} of ${p.goal.toLocaleString()}`}
            share={p.goal === null ? 0 : p.done / p.goal}
          />
        )}
        {p.bars.length > 1 && waiting ? (
          <Bars bars={p.bars} more={p.more} speed={speed} />
        ) : (
          <Goal
            label="Chance of a match by now"
            value={waiting && p.bars[0] ? formatChance(p.bars[0].chanceByNow) : "-"}
            share={waiting && p.bars[0] ? p.bars[0].chanceByNow : 0}
            title={CHANCE}
          />
        )}
      </div>

      <div className="grid grid-cols-3 gap-3">
        <Stat icon={Hash} label="Addresses generated"><AnimatedNumber value={p.attempts} /></Stat>
        <Stat icon={Gauge} label="Average speed">{p.averageRate > 0 ? formatRate(p.averageRate) : "-"}</Stat>
        <Stat icon={Timer} label="Elapsed time">{formatClock(p.elapsedMs)}</Stat>
        <Stat icon={Wallet} label="Matching wallets">{p.found.toLocaleString()}</Stat>
        <Stat icon={Cpu} label="CPU threads in use" note={running && onGpu && gpu.state === "ready" ? gpu.name.replace(/^NVIDIA /, "") : undefined}>
          {running ? (onGpu ? 1 : p.config.threads) : 0}
        </Stat>
        <Stat icon={Hourglass} label="Average per match">{perMatch ? formatAbout(perMatch) : "-"}</Stat>
      </div>
    </Card>
  );
}

function showWallets() {
  const calm = matchMedia("(prefers-reduced-motion: reduce)").matches;
  document.getElementById("wallets")?.scrollIntoView({ behavior: calm ? "auto" : "smooth" });
}

const CHANCE = "How likely a match was within the addresses checked since the last one. It never reaches 100%: every address is a fresh random try.";

/** Several patterns, each with its own chance */
function Bars({ bars, more, speed }: { bars: Bar[]; more: number; speed: number }) {
  return (
    <div className="min-w-0 text-[13px]">
      <div className="mb-1.5 text-text-2" title={CHANCE}>Chance of a match by now</div>
      <div className="grid grid-cols-[minmax(0,auto)_1fr_auto] items-center gap-x-3 gap-y-1">
        {bars.map((b) => (
          <div key={b.name} className="contents" title={speed > 0 ? `On average one in ${formatAbout(1 / (b.chance * speed))}` : undefined}>
            <span className="max-w-32 truncate font-mono text-xs font-semibold">{b.name}</span>
            <Meter label={`Chance of ${b.name} by now`} value={b.chanceByNow} />
            <b className="text-right font-semibold">{formatChance(b.chanceByNow)}</b>
          </div>
        ))}
      </div>
      {more > 0 && <div className="mt-1 text-xs text-text-3">and {more.toLocaleString()} more</div>}
    </div>
  );
}

function Goal({ label, value, share, title }: { label: string; value: string; share: number; title?: string }) {
  return (
    <div title={title}>
      <div className="mb-2 flex justify-between text-[13px]">
        <span className="text-text-2">{label}</span>
        <b className="font-semibold">{value}</b>
      </div>
      <Meter label={label} value={share} />
    </div>
  );
}

function Stat({ icon: Icon, label, note, children }: { icon: LucideIcon; label: string; note?: string; children: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col justify-between rounded-lg border border-line bg-panel px-4 py-3.5">
      <div className="flex items-center justify-between gap-2">
        <Icon size={18} className="shrink-0 text-accent" aria-hidden />
        {note && <span className="truncate text-xs text-text-3">{note}</span>}
      </div>
      <div className="mt-2.5">
        <div className="text-[13px] text-text-2">{label}</div>
        <div className="mt-0.5 truncate font-display text-xl font-semibold">{children}</div>
      </div>
    </div>
  );
}
