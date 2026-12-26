import { useEffect, useRef } from "react";
import { formatCount } from "../lib/format";

const STEP_MS = 50;
const STEPS = 5;

/**
 * Counts up between updates. Writes to the page directly, so React stays idle, and in a few steps
 * instead of on every frame: on a 240 Hz screen, drawing each frame slowed GPU searches by up to 10%.
 */
export function AnimatedNumber({ value }: { value: number }) {
  const span = useRef<HTMLSpanElement>(null);
  const shown = useRef(value);

  useEffect(() => {
    const draw = (n: number) => {
      shown.current = n;
      if (span.current) span.current.textContent = formatCount(n);
    };
    const from = shown.current;
    if (value <= from || matchMedia("(prefers-reduced-motion: reduce)").matches) {
      draw(value);
      return;
    }
    let step = 0;
    const timer = setInterval(() => {
      draw(from + ((value - from) * ++step) / STEPS);
      if (step === STEPS) clearInterval(timer);
    }, STEP_MS);
    return () => clearInterval(timer);
  }, [value]);

  return <span ref={span}>{formatCount(shown.current)}</span>;
}
