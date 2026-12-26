import { Minus, Plus, type LucideIcon } from "lucide-react";
import { useId, useState, type ButtonHTMLAttributes, type ReactNode } from "react";
import type { Phase } from "../lib/types";

const join = (...parts: (string | false | undefined)[]) => parts.filter(Boolean).join(" ");

export function PageHeader({ title, text, children }: { title: string; text: string; children?: ReactNode }) {
  return (
    <header className="flex items-end justify-between gap-6">
      <div>
        <h1 className="font-display text-[26px] leading-tight font-semibold tracking-tight">{title}</h1>
        <p className="mt-1 text-text-2">{text}</p>
      </div>
      {children}
    </header>
  );
}

export function Card({ id, className, children }: { id?: string; className?: string; children: ReactNode }) {
  return <section id={id} className={join("rounded-xl border border-line bg-card shadow-card", className)}>{children}</section>;
}

export function CardTitle({ children }: { children: ReactNode }) {
  return <h2 className="font-display text-[15px] font-semibold">{children}</h2>;
}

const NOTICES = { plain: "bg-raised", good: "bg-accent-soft text-accent", bad: "bg-danger-soft text-danger" };

/** Something to know about, on a line of its own */
export function Notice({ icon: Icon, look = "plain", role = "status", action, children }: {
  icon: LucideIcon;
  look?: keyof typeof NOTICES;
  role?: "status" | "alert";
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div role={role} className={join("flex items-start gap-2 rounded-lg px-3 py-2.5 text-[13px] select-text", NOTICES[look])}>
      <Icon size={16} className="mt-px shrink-0" aria-hidden />
      <span className="min-w-0 flex-1 break-words">{children}</span>
      {action}
    </div>
  );
}

const BUTTONS = {
  primary: "bg-accent text-accent-ink hover:bg-accent-hover",
  secondary: "border border-line-strong bg-raised text-text hover:border-text-3",
  danger: "border border-danger/40 bg-danger-soft text-danger hover:border-danger",
  ghost: "text-text-2 hover:bg-raised hover:text-text",
};

interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  look?: keyof typeof BUTTONS;
  icon?: LucideIcon;
  size?: "sm" | "md" | "lg";
}

export function Button({ look = "secondary", icon: Icon, size = "md", className, children, ...rest }: ButtonProps) {
  const sizes = { sm: "h-8 px-3 text-[13px]", md: "h-9 px-3.5", lg: "h-11 px-5 text-[15px]" };
  return (
    <button
      type="button"
      className={join(
        "inline-flex shrink-0 items-center justify-center gap-2 rounded-lg font-semibold whitespace-nowrap transition duration-150 active:scale-[0.98] disabled:pointer-events-none disabled:opacity-40",
        sizes[size],
        BUTTONS[look],
        className,
      )}
      {...rest}
    >
      {Icon && <Icon size={size === "lg" ? 18 : 16} aria-hidden />}
      {children}
    </button>
  );
}

export function IconButton({ icon: Icon, label, className, ...rest }: { icon: LucideIcon; label: string } & ButtonHTMLAttributes<HTMLButtonElement>) {
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      className={join(
        "grid size-8 place-items-center rounded-lg text-text-3 transition duration-150 hover:bg-raised hover:text-text disabled:pointer-events-none disabled:opacity-40",
        className,
      )}
      {...rest}
    >
      <Icon size={16} aria-hidden />
    </button>
  );
}

export function Toggle({ checked, onChange, disabled, labelledBy }: { checked: boolean; onChange: (on: boolean) => void; disabled?: boolean; labelledBy: string }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-labelledby={labelledBy}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={join(
        "relative h-[22px] w-10 shrink-0 rounded-full border transition-colors duration-200 disabled:opacity-50",
        checked ? "border-accent bg-accent" : "border-line-strong bg-field",
      )}
    >
      <span
        className={join(
          "absolute top-1/2 left-0 size-3.5 -translate-y-1/2 rounded-full transition-transform duration-200",
          checked ? "translate-x-[21px] bg-accent-ink" : "translate-x-[3px] bg-text-3",
        )}
      />
    </button>
  );
}

/** A setting: name and explanation on the left, control on the right */
export function Row({ label, hint, children }: { label: string; hint?: ReactNode; children: (labelId: string) => ReactNode }) {
  const id = useId();
  return (
    <div className="flex min-h-14 items-center justify-between gap-8 py-3">
      <div className="min-w-0">
        <div id={id} className="font-medium">{label}</div>
        {hint && <div className="mt-0.5 text-[13px] text-text-2">{hint}</div>}
      </div>
      {children(id)}
    </div>
  );
}

export function Segmented<T extends string>({ options, value, onChange, disabled, label }: {
  options: { value: T; label: ReactNode; disabled?: boolean; title?: string }[];
  value: T;
  onChange: (value: T) => void;
  disabled?: boolean;
  label: string;
}) {
  return (
    <div role="radiogroup" aria-label={label} className="flex rounded-lg border border-line bg-field p-[3px]">
      {options.map((o) => (
        <button
          key={o.value}
          type="button"
          role="radio"
          aria-checked={o.value === value}
          disabled={disabled || o.disabled}
          title={o.title}
          onClick={() => onChange(o.value)}
          className={join(
            "flex h-[30px] flex-1 items-center justify-center gap-2 rounded-md px-2.5 text-[13px] font-semibold whitespace-nowrap transition duration-150 disabled:opacity-45",
            o.value === value ? "bg-selected text-text shadow-[0_0_0_1px_var(--line-strong)]" : "text-text-2 hover:text-text",
          )}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

export function NumberField({ value, min = 1, max, step = 1, onChange, disabled, label }: {
  value: number;
  min?: number;
  max: number;
  /** What the buttons add or take away */
  step?: number;
  onChange: (n: number) => void;
  disabled?: boolean;
  label: string;
}) {
  // What is being typed, which may be empty. Null while the field is not in use.
  const [text, setText] = useState<string | null>(null);
  const set = (n: number) => onChange(Math.min(max, Math.max(min, n)));
  // With large steps, stay on round numbers
  const down = (Math.ceil(value / step) - 1) * step;
  const up = (Math.floor(value / step) + 1) * step;
  return (
    <div className="flex shrink-0 items-center gap-1 rounded-lg border border-line-strong bg-field p-[3px]">
      <IconButton icon={Minus} label={`${label}: less`} className="!size-7" disabled={disabled || value <= min} onClick={() => set(down)} />
      <input
        aria-label={label}
        inputMode="numeric"
        value={text ?? value.toLocaleString()}
        disabled={disabled}
        onFocus={() => setText(String(value))}
        onChange={(e) => {
          const digits = e.target.value.replace(/\D/g, "").slice(0, String(max).length);
          setText(digits);
          if (digits) set(Number(digits));
        }}
        onBlur={() => setText(null)}
        style={{ width: `${Math.max(4, max.toLocaleString().length + 1)}ch` }}
        className="rounded bg-transparent text-center font-semibold select-text focus:outline-none disabled:opacity-60"
      />
      <IconButton icon={Plus} label={`${label}: more`} className="!size-7" disabled={disabled || value >= max} onClick={() => set(up)} />
    </div>
  );
}

export function Slider({ value, min, max, onChange, disabled, label }: { value: number; min: number; max: number; onChange: (n: number) => void; disabled?: boolean; label: string }) {
  const fill = max > min ? ((value - min) / (max - min)) * 100 : 100;
  return (
    <input
      type="range"
      aria-label={label}
      className="slider"
      style={{ "--fill": `${fill}%` } as React.CSSProperties}
      min={min}
      max={max}
      value={value}
      disabled={disabled}
      onChange={(e) => onChange(Number(e.target.value))}
    />
  );
}

/** One line of a form: name and optional explanation on the left, control on the right */
export function FormRow({ label, hint, children }: { label: string; hint?: ReactNode; children: (labelId: string) => ReactNode }) {
  const id = useId();
  return (
    <div className="flex items-center justify-between gap-4">
      <div className="min-w-0">
        <div id={id} className="font-medium">{label}</div>
        {hint && <div className="text-xs text-text-3">{hint}</div>}
      </div>
      {children(id)}
    </div>
  );
}

export function Meter({ value, label }: { value: number; label: string }) {
  const percent = Math.min(100, Math.max(0, value * 100));
  return (
    <div role="meter" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(percent)} className="h-2 overflow-hidden rounded-full bg-track">
      <div className="h-full rounded-full bg-accent transition-[width] duration-200 ease-[steps(4)]" style={{ width: `${percent}%` }} />
    </div>
  );
}

const PHASES: Record<Phase, { label: string; style: string; busy?: boolean }> = {
  idle: { label: "Ready", style: "bg-raised text-text-2" },
  preparing: { label: "Preparing GPU", style: "bg-warn-soft text-warn", busy: true },
  running: { label: "Searching", style: "bg-accent-soft text-accent", busy: true },
  stopping: { label: "Stopping", style: "bg-warn-soft text-warn", busy: true },
  complete: { label: "Complete", style: "bg-accent-soft text-accent" },
  stopped: { label: "Stopped", style: "bg-raised text-text-2" },
  failed: { label: "Failed", style: "bg-danger-soft text-danger" },
  interrupted: { label: "Interrupted", style: "bg-warn-soft text-warn" },
};

export function PhaseBadge({ phase }: { phase: Phase }) {
  const { label, style, busy } = PHASES[phase];
  return (
    <span role="status" className={join("inline-flex h-6 items-center gap-2 rounded-full px-2.5 text-xs font-semibold whitespace-nowrap", style)}>
      <span className={join("size-1.5 rounded-full bg-current", busy && "animate-pulse-dot")} />
      {label}
    </span>
  );
}
