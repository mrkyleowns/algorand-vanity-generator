const LARGE: [number, string][] = [
  [1e15, "quadrillion"],
  [1e12, "trillion"],
  [1e9, "billion"],
];

/** A count in full, or in words once it gets too long to read */
export function formatCount(n: number): string {
  if (n >= 1e18) {
    const power = Math.floor(Math.log10(n));
    return `${(n / 10 ** power).toFixed(1)} × 10^${power}`;
  }
  for (const [size, name] of LARGE) {
    if (n >= size) return `${(n / size).toFixed(2)} ${name}`;
  }
  return Math.round(n).toLocaleString();
}

/** A speed as a number and a unit prefix, such as 735.3 and M */
export function splitRate(perSecond: number): [string, string] {
  if (perSecond >= 1e9) return [(perSecond / 1e9).toFixed(2), "B"];
  if (perSecond >= 1e6) return [(perSecond / 1e6).toFixed(1), "M"];
  if (perSecond >= 1e4) return [(perSecond / 1e3).toFixed(1), "K"];
  return [Math.round(perSecond).toLocaleString(), ""];
}

export function formatRate(perSecond: number): string {
  const [value, unit] = splitRate(perSecond);
  return `${value}${unit && ` ${unit}`}/s`;
}

/** A running clock: 7.2 s, 0:34, 12:34, 1:02:03, 3d 04:05:06 */
export function formatClock(ms: number): string {
  if (ms < 10_000) return `${(ms / 1000).toFixed(1)} s`;
  const total = Math.floor(ms / 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  const [d, h, m, s] = [Math.floor(total / 86400), Math.floor(total / 3600) % 24, Math.floor(total / 60) % 60, total % 60];
  if (d > 0) return `${d}d ${pad(h)}:${pad(m)}:${pad(s)}`;
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`;
}

/** A rough time, for estimates. Short enough for a small tile. */
export function formatAbout(seconds: number): string {
  const units: [number, string][] = [
    [365 * 86400, "year"],
    [86400, "day"],
    [3600, "hour"],
    [60, "minute"],
    [1, "second"],
  ];
  if (seconds >= 1e6 * 365 * 86400) return ">1 million years";
  for (const [size, name] of units) {
    if (seconds >= size) {
      const n = seconds / size;
      const shown = n < 10 ? Number(n.toFixed(1)) : Math.round(n);
      return `${shown.toLocaleString()} ${name}${shown === 1 ? "" : "s"}`;
    }
  }
  return "<1 second";
}

/** Never says 0% or 100%, because neither is ever true */
export function formatChance(chance: number): string {
  const percent = chance * 100;
  if (percent < 0.1) return "<0.1%";
  if (percent > 99.9) return ">99.9%";
  return `${percent.toFixed(percent >= 10 && percent < 99 ? 0 : 1)}%`;
}

/** Enough of an address to recognise it */
export const shortAddress = (address: string) => `${address.slice(0, 14)}\u2026${address.slice(-6)}`;

const time = new Intl.DateTimeFormat(undefined, { timeStyle: "medium" });
const dateTime = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });

export const formatTime = (ms: number) => time.format(ms);
export const formatDateTime = (ms: number) => dateTime.format(ms);
