import { Check, CircleAlert, CircleCheck, Gauge, ShieldCheck, SlidersHorizontal, Square, Zap } from "lucide-react";
import { useState, type ReactNode } from "react";
import { Button, Card, CardTitle, Meter, NumberField, PageHeader, Row, Segmented } from "../components/ui";
import { api } from "../lib/api";
import { formatRate } from "../lib/format";
import { useApp } from "../lib/state";
import type { GpuSettings, GpuTest, TestLoad } from "../lib/types";

const DEFAULTS: GpuSettings = { iters: 64, batch: 64, window: 16 };
const same = (a: GpuSettings | null, b: GpuSettings) => !!a && a.iters === b.iters && a.batch === b.batch && a.window === b.window;

export function GpuPage() {
  const { gpu, gpuTest: test, startGpuTest, settings, changeSettings, active } = useApp();
  const [load, setLoad] = useState<TestLoad>(test?.load ?? "start");
  const testing = !!test && test.outcome === null;
  const blocked = gpu.state !== "ready" || active || testing;
  const set = (change: Partial<GpuSettings>) => void changeSettings({ gpu: { ...settings.gpu, ...change } });
  const speed = test && test.kind !== "check" ? test : null;
  const check = test?.kind === "check" ? test : null;

  return (
    <>
      <PageHeader title="GPU" text="Tune the GPU search for your card, and check that its results are right." />
      <Card className="flex items-center gap-4 p-5">
        <div className={`grid size-11 shrink-0 place-items-center rounded-xl ${gpu.state === "ready" ? "bg-accent-soft text-accent" : "bg-raised text-text-3"}`}>
          <Zap size={20} aria-hidden />
        </div>
        <div>
          <div className="font-semibold">{gpu.state === "ready" ? gpu.name : gpu.state === "missing" ? "No GPU can be used" : "Looking for a GPU"}</div>
          <div className="text-[13px] text-text-2">
            {gpu.state === "missing"
              ? `${gpu.reason} CPU searches work without one.`
              : active
                ? "A search is running. Stop it before you start a test."
                : "Nothing that turns up during a test is kept."}
          </div>
        </div>
      </Card>

      <Section title="Settings" action={
        <Button look="ghost" size="sm" disabled={testing || same(settings.gpu, DEFAULTS)} onClick={() => set(DEFAULTS)}>
          Reset to defaults
        </Button>
      }>
        <Row label="Lookup table size" hint="In bits. A larger table means less work per address, but it should fit in the GPU's L2 cache (50 MB at 16).">
          {() => <NumberField label="Lookup table size" min={2} max={16} value={settings.gpu.window} disabled={testing} onChange={(n) => set({ window: n })} />}
        </Row>
        <Row label="Keys per inversion" hint="Keys that share one slow calculation. Higher is usually faster.">
          {() => <NumberField label="Keys per inversion" max={64} step={8} value={settings.gpu.batch} disabled={testing} onChange={(n) => set({ batch: n })} />}
        </Row>
        <Row label="Keys per launch" hint="For each GPU thread. Lower it if the screen stutters or the driver resets.">
          {() => <NumberField label="Keys per launch" max={1024} step={16} value={settings.gpu.iters} disabled={testing} onChange={(n) => set({ iters: n })} />}
        </Row>
      </Section>

      <Section title="Speed">
        <Row label="Kind of search" hint={load === "falcon" ? "The settings above make no difference to Falcon-1024 searches" : "Matches at the start are the fastest to find"}>
          {() => (
            <Segmented
              label="Kind of search to measure"
              value={load}
              disabled={testing}
              onChange={setLoad}
              options={[
                { value: "start", label: "Start" },
                { value: "end", label: "End" },
                { value: "anywhere", label: "Anywhere" },
                { value: "words", label: "Word phrases" },
                { value: "falcon", label: "Falcon-1024" },
              ]}
            />
          )}
        </Row>
        <TestRow label="Current settings" hint="Takes a few seconds" running={testing && test.kind === "speed"}>
          <Button icon={Gauge} disabled={blocked} onClick={() => void startGpuTest("speed", load)}>Measure speed</Button>
        </TestRow>
        <TestRow label="Fastest settings" hint="Tries about ten combinations, which takes a few minutes" running={testing && test.kind === "tune"}>
          <Button icon={SlidersHorizontal} disabled={blocked || load === "falcon"} onClick={() => void startGpuTest("tune", load)}>Find fastest</Button>
        </TestRow>
        {speed && <SpeedResult test={speed} current={settings.gpu} use={(best) => set(best)} />}
      </Section>

      <Section title="Accuracy">
        <TestRow label="Compare the GPU with the CPU" hint="Hundreds of thousands of calculations, for both kinds of address, and five short searches. Takes about half a minute." running={testing && test.kind === "check"}>
          <Button icon={ShieldCheck} disabled={blocked} onClick={() => void startGpuTest("check", "start")}>Check the GPU</Button>
        </TestRow>
        {check && <CheckResult test={check} />}
      </Section>
    </>
  );
}

function Section({ title, action, children }: { title: string; action?: ReactNode; children: ReactNode }) {
  return (
    <Card className="px-5 pt-4 pb-1.5">
      <div className="flex h-8 items-center justify-between">
        <CardTitle>{title}</CardTitle>
        {action}
      </div>
      <div className="mt-1 divide-y divide-line">{children}</div>
    </Card>
  );
}

function TestRow({ label, hint, running, children }: { label: string; hint: string; running: boolean; children: ReactNode }) {
  return (
    <Row label={label} hint={hint}>
      {() => (running ? <Button look="danger" icon={Square} onClick={() => void api.stopGpuTest()}>Stop</Button> : children)}
    </Row>
  );
}

function Status({ test, passed }: { test: GpuTest; passed: string }) {
  if (test.outcome === null) {
    return (
      <div className="flex items-center gap-4 text-[13px] text-text-2" role="status">
        <div className="w-48"><Meter label="Progress" value={test.rows.length / test.steps} /></div>
        {test.rows.length === 0 ? "Preparing the GPU" : `${test.rows.length} of ${test.steps} done`}
      </div>
    );
  }
  if (test.outcome === "stopped") return <p className="text-[13px] text-text-2">Stopped before the end.</p>;
  const ok = test.outcome === "passed";
  const Icon = ok ? CircleCheck : CircleAlert;
  if (ok && !passed) return null;
  return (
    <p role="status" className={`flex gap-2 rounded-lg px-3 py-2.5 text-[13px] ${ok ? "bg-accent-soft text-accent" : "bg-danger-soft text-danger select-text"}`}>
      <Icon size={16} className="mt-px shrink-0" aria-hidden /> {ok ? passed : test.message}
    </p>
  );
}

function SpeedResult({ test, current, use }: { test: GpuTest; current: GpuSettings; use: (best: GpuSettings) => void }) {
  const fastest = Math.max(...test.rows.map((r) => r.rate ?? 0));
  return (
    <div className="flex flex-col gap-3 py-4">
      <Status test={test} passed="" />
      {test.rows.length > 0 && (
        <table className="w-full text-left text-[13px] tabular-nums">
          <thead className="text-xs text-text-3">
            <tr>
              <th className="py-1 font-medium">Table size</th>
              <th className="font-medium">Per inversion</th>
              <th className="font-medium">Per launch</th>
              <th className="w-[45%] font-medium">Addresses per second</th>
            </tr>
          </thead>
          <tbody>
            {test.rows.map((r, i) => (
              <tr key={i} className="h-8 border-t border-line">
                <td>{r.settings?.window ?? "-"}</td>
                <td>{r.settings?.batch ?? "-"}</td>
                <td>{r.settings?.iters ?? "-"}</td>
                <td>
                  {r.rate === null ? (
                    <span className="text-text-3">{r.detail}</span>
                  ) : (
                    <div className="flex items-center gap-3">
                      <span className={`w-20 font-semibold ${r.rate === fastest && test.rows.length > 1 ? "text-accent" : ""}`}>{formatRate(r.rate)}</span>
                      {test.kind === "tune" && <div className="flex-1"><Meter label="Compared with the fastest" value={r.rate / fastest} /></div>}
                    </div>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {test.best && (
        <div className="flex items-center justify-between gap-4 rounded-lg bg-accent-soft px-3 py-2.5 text-[13px]">
          <span>
            Fastest: table size <b>{test.best.window}</b>, <b>{test.best.batch}</b> per inversion, <b>{test.best.iters}</b> per launch
          </span>
          {same(test.best, current) ? (
            <span className="flex items-center gap-1.5 font-semibold text-accent"><Check size={15} aria-hidden /> In use</span>
          ) : (
            <Button look="primary" size="sm" onClick={() => use(test.best!)}>Use these settings</Button>
          )}
        </div>
      )}
    </div>
  );
}

function CheckResult({ test }: { test: GpuTest }) {
  return (
    <div className="flex flex-col gap-3 py-4">
      {test.rows.length > 0 && (
        <ul className="flex flex-col gap-1.5 text-[13px]">
          {test.rows.map((r) => (
            <li key={r.name} className="grid grid-cols-[18px_150px_1fr] gap-2">
              <Check size={16} className="mt-px text-accent" aria-hidden />
              <span className="font-medium">{r.name}</span>
              <span className="text-text-2 first-letter:uppercase">{r.detail}</span>
            </li>
          ))}
        </ul>
      )}
      <Status test={test} passed="All checks passed: the GPU's results are correct." />
    </div>
  );
}
