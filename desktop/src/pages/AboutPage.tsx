import falconLicense from "../../../vendor/falcon/LICENSE?raw";
import { Logo } from "../components/Logo";
import { Card, CardTitle, PageHeader } from "../components/ui";
import { useApp } from "../lib/state";

const TECHNOLOGY: [string, string][] = [
  ["Key generation", "ed25519-dalek, or the Falcon code that Algorand uses, with random numbers from Windows through a ChaCha12 generator"],
  ["Address format", "SHA-512/256 checksum and base32 (sha2, data-encoding)"],
  ["Recovery phrase", "Standard 25-word Algorand phrase (bip39 word list)"],
  ["GPU search", "NVIDIA CUDA through cudarc. The CPU recalculates every match."],
  ["Interface", "Tauri 2, React, TypeScript, Tailwind CSS and Lucide icons"],
];

export function AboutPage() {
  const { version } = useApp();
  return (
    <>
      <PageHeader title="About" text="What this app does, and what to know before you use a wallet from it." />
      <Card className="flex items-center gap-5 p-5">
        <Logo size={64} />
        <div>
          <div className="font-display text-lg font-semibold">Algorand Vanity Generator</div>
          <div className="text-[13px] text-text-2">Version {version}</div>
          <p className="mt-2 max-w-2xl text-text-2">
            Creates random Algorand wallets on this computer until one contains the text you want. Each result is an ordinary Algorand account, or a Falcon-1024 account if you turn that on.
          </p>
        </div>
      </Card>

      <Card className="p-5">
        <CardTitle>Before you use a wallet</CardTitle>
        <ul className="mt-3 flex max-w-3xl list-disc flex-col gap-2 pl-5 text-text-2 marker:text-warn">
          <li><b className="font-semibold text-text">The recovery phrase is the wallet.</b> Anyone who has it can take everything, and nobody can restore it if you lose it.</li>
          <li><b className="font-semibold text-text">Nothing is saved for you.</b> Phrases stay in memory until you export them, and are wiped when the app closes.</li>
          <li><b className="font-semibold text-text">Exported phrases are not encrypted.</b> Keep the file off synced folders and shared computers.</li>
          <li><b className="font-semibold text-text">Test before you fund.</b> Import the phrase into your wallet app and check that it shows the same address.</li>
          <li><b className="font-semibold text-text">Falcon-1024 accounts need a wallet that supports them.</b> An ordinary wallet accepts their phrases too, but opens a different, empty address.</li>
          <li><b className="font-semibold text-text">A familiar prefix proves nothing.</b> Others can make addresses that look like yours, so always compare the whole address.</li>
        </ul>
        <p className="mt-4 max-w-3xl text-[13px] text-text-3">
          The app makes no network connections and collects no data. It is provided without any warranty, has not been independently audited, and is not affiliated with the Algorand Foundation.
        </p>
      </Card>

      <Card className="p-5">
        <CardTitle>Technology</CardTitle>
        <dl className="mt-3 grid grid-cols-[160px_1fr] gap-y-2">
          {TECHNOLOGY.map(([name, text]) => (
            <div key={name} className="contents">
              <dt className="text-text-3">{name}</dt>
              <dd className="text-text-2">{text}</dd>
            </div>
          ))}
        </dl>
      </Card>

      <Card className="p-5">
        <CardTitle>License</CardTitle>
        <p className="mt-3 max-w-3xl text-text-2 select-text">
          Free software under the GNU General Public License v3.0: you may use, study, share and change it.
        </p>
        <details className="mt-3 max-w-3xl text-[13px] text-text-2">
          <summary className="font-medium hover:text-text">License of the Falcon code</summary>
          <p className="mt-2 whitespace-pre-line text-text-3 select-text">{falconLicense}</p>
        </details>
      </Card>
    </>
  );
}
