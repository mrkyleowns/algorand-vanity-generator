import { FolderOpen } from "lucide-react";
import type { ReactNode } from "react";
import { Button, Card, CardTitle, NumberField, PageHeader, Row, Segmented, Slider, Toggle } from "../components/ui";
import { api } from "../lib/api";
import { useApp } from "../lib/state";
import type { SearchConfig, Settings } from "../lib/types";

type Switch = { [K in keyof Settings]: Settings[K] extends boolean ? K : never }[keyof Settings];

export function SettingsPage() {
  const { settings, changeSettings, setDraft, active, gpu, cpuThreads, maxCount, toast } = useApp();
  const { defaults } = settings;

  // New defaults also apply to the dashboard straight away
  const setDefault = (change: Partial<SearchConfig>) => {
    void changeSettings({ defaults: { ...defaults, ...change }, autoDevice: settings.autoDevice && !change.device });
    if (!active) setDraft(change);
  };
  const toggle = (key: Switch, label: string, hint: string) => (
    <Row label={label} hint={hint}>
      {(id) => <Toggle labelledBy={id} checked={settings[key]} onChange={(on) => void changeSettings({ [key]: on })} />}
    </Row>
  );
  const chooseFolder = async () => {
    try {
      const exportDir = await api.pickFolder();
      if (exportDir) await changeSettings({ exportDir });
    } catch (e) {
      toast("error", String(e));
    }
  };

  return (
    <>
      <PageHeader title="Settings" text="Changes are saved as you make them." />
      <Section title="Appearance">
        <Row label="Theme">
          {() => (
            <Segmented
              label="Theme"
              value={settings.theme}
              onChange={(theme) => void changeSettings({ theme })}
              options={[
                { value: "dark", label: "Dark" },
                { value: "light", label: "Light" },
                { value: "system", label: "Use Windows setting" },
              ]}
            />
          )}
        </Row>
      </Section>

      <Section title="Default search">
        <Row label="Search on" hint={gpu.state === "ready" ? `${gpu.name} is available for GPU searches` : gpu.state === "missing" ? gpu.reason : undefined}>
          {() => (
            <Segmented
              label="Default device"
              value={defaults.device}
              onChange={(device) => setDefault({ device })}
              options={[
                { value: "cpu", label: "CPU" },
                { value: "gpu", label: "GPU", disabled: gpu.state !== "ready" },
              ]}
            />
          )}
        </Row>
        <Row label="CPU threads" hint="Fewer threads leave more of the processor for other programs">
          {() => (
            <div className="flex w-[280px] items-center gap-4">
              <Slider label="Default CPU threads" min={1} max={cpuThreads} value={defaults.threads} onChange={(threads) => setDefault({ threads })} />
              <span className="w-16 shrink-0 text-right font-semibold whitespace-nowrap">{defaults.threads} of {cpuThreads}</span>
            </div>
          )}
        </Row>
        <Row label="Addresses to find">{() => <NumberField label="Default number of addresses" value={defaults.count} max={maxCount} onChange={(count) => setDefault({ count })} />}</Row>
      </Section>

      <Section title="Export">
        <Row label="Default folder" hint={<span className="break-all select-text">{settings.exportDir ?? "Documents"}</span>}>
          {() => (
            <div className="flex gap-2">
              {settings.exportDir && (
                <Button look="ghost" onClick={() => void changeSettings({ exportDir: null })}>
                  Reset
                </Button>
              )}
              <Button icon={FolderOpen} onClick={() => void chooseFolder()}>
                Choose folder
              </Button>
            </div>
          )}
        </Row>
      </Section>

      <Section title="Notifications">
        {toggle("notifyMatch", "When a wallet is found", "At most one every 10 seconds. Shows part of the public address, never the recovery phrase.")}
        {toggle("notifyFinish", "When a search ends", "When every address is found, or if a search fails")}
      </Section>

      <Section title="Application">
        {toggle("confirmClose", "Ask before closing during a search", "The app always asks when wallets have not been exported")}
        {toggle("keepAwake", "Keep the computer awake during a search", "The screen can still turn off")}
        {toggle("saveHistory", "Remember searches", "Stores the text you searched for and the totals. Never addresses or recovery phrases.")}
      </Section>
    </>
  );
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <Card className="px-5 pt-4 pb-1.5">
      <CardTitle>{title}</CardTitle>
      <div className="mt-1 divide-y divide-line">{children}</div>
    </Card>
  );
}
