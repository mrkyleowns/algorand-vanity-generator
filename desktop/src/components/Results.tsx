import { Check, ChevronDown, Copy, Download, Eye, FileKey, FileText, ShieldAlert, Trash2, Wallet as WalletIcon } from "lucide-react";
import { memo, useCallback, useEffect, useRef, useState } from "react";
import { api } from "../lib/api";
import { formatTime } from "../lib/format";
import { useApp } from "../lib/state";
import type { Account, Wallet } from "../lib/types";
import { Address, MatchText } from "./Address";
import { PhraseDialog } from "./PhraseDialog";
import { Button, Card, CardTitle, IconButton } from "./ui";

const PAGE = 25;

export function Results() {
  const { wallets, exportWallets, removeWallets, toast } = useApp();
  const [shown, setShown] = useState(PAGE);
  // The only place in the page that ever holds a recovery phrase, and only while it is on screen
  const [phrase, setPhrase] = useState<{ address: string; account: Account; words: string[] } | null>(null);
  const unsaved = wallets.filter((w) => !w.exported).length;

  const reveal = async (wallet: Wallet) => {
    try {
      const words = await api.revealPhrase(wallet.id);
      if (words) setPhrase({ address: wallet.address, account: wallet.account, words });
    } catch (e) {
      toast("error", String(e));
    }
  };

  const hide = useCallback(() => {
    setPhrase(null);
    void api.hidePhrase();
  }, []);

  return (
    <Card id="wallets" className="scroll-mt-7 overflow-clip">
      <div className="flex items-center gap-3 px-5 py-4">
        <CardTitle>Matching wallets</CardTitle>
        {wallets.length > 0 && <span className="rounded-full bg-raised px-2 text-xs font-semibold text-text-2">{wallets.length.toLocaleString()}</span>}
        <div className="ml-auto flex gap-2">
          <Button look="ghost" size="sm" icon={Trash2} disabled={!wallets.length} onClick={() => void removeWallets(null)}>
            Clear list
          </Button>
          <ExportMenu disabled={!wallets.length} onExport={(withPhrases) => void exportWallets(null, withPhrases)} />
        </div>
      </div>

      {unsaved > 0 && (
        <p className="flex items-center gap-2.5 border-t border-line bg-warn-soft px-5 py-2.5 text-[13px]">
          <ShieldAlert size={16} className="shrink-0 text-warn" aria-hidden />
          {unsaved === 1 ? "1 wallet is" : `${unsaved.toLocaleString()} wallets are`} only in this app's memory. Export the recovery phrases you want to keep before closing the app.
        </p>
      )}

      {wallets.length === 0 ? (
        <div className="flex flex-col items-center border-t border-line px-5 py-12 text-center">
          <div className="grid size-12 place-items-center rounded-xl bg-raised text-text-3">
            <WalletIcon size={22} aria-hidden />
          </div>
          <div className="mt-3 font-semibold">No wallets yet</div>
          <p className="mt-1 max-w-sm text-[13px] text-text-2">Enter the text you want and start a search. Matching wallets show up here as soon as they are found.</p>
        </div>
      ) : (
        <table className="w-full table-fixed text-left">
          <thead className="border-y border-line text-xs text-text-3">
            <tr>
              <th className="py-2 pr-3 pl-5 font-medium">Public address</th>
              <th className="hidden w-[17%] px-3 font-medium @4xl:table-cell">Match</th>
              <th className="w-[120px] px-3 font-medium">Found at</th>
              <th className="w-[128px] px-3 font-medium">Phrase</th>
              <th className="w-[164px] pr-4 pl-3 text-right font-medium">Actions</th>
            </tr>
          </thead>
          <tbody>
            {wallets.slice(-shown).reverse().map((w) => (
              <WalletRow key={w.id} wallet={w} onReveal={reveal} onExport={exportWallets} onRemove={removeWallets} />
            ))}
          </tbody>
        </table>
      )}
      {wallets.length > shown && (
        <div className="border-t border-line p-3 text-center">
          <Button look="ghost" size="sm" onClick={() => setShown(shown + 4 * PAGE)}>
            Show more ({(wallets.length - shown).toLocaleString()} hidden)
          </Button>
        </div>
      )}
      {phrase && <PhraseDialog {...phrase} onClose={hide} />}
    </Card>
  );
}

interface RowProps {
  wallet: Wallet;
  onReveal: (wallet: Wallet) => void;
  onExport: (ids: number[], withPhrases: boolean) => void;
  onRemove: (ids: number[]) => void;
}

const WalletRow = memo(function WalletRow({ wallet: w, onReveal, onExport, onRemove }: RowProps) {
  return (
    <tr className="h-12 animate-row border-b border-line last:border-0 hover:bg-raised/40">
      <td className="pr-3 pl-5">
        <div className="flex items-center gap-2">
          <Address address={w.address} spans={w.spans} />
          {w.account === "falcon-1024" && (
            <span className="shrink-0 rounded-full bg-raised px-2 py-0.5 text-[11px] font-semibold text-text-2" title="A Falcon-1024 account. Import its phrase only as that kind of account.">
              Falcon
            </span>
          )}
        </div>
      </td>
      <td className="hidden truncate px-3 @4xl:table-cell" title={w.label}>
        <MatchText text={w.label} />
      </td>
      <td className="px-3 text-[13px] text-text-2 tabular-nums">{formatTime(w.foundAt)}</td>
      <td className="px-3">
        <span className={`inline-flex h-6 items-center rounded-full px-2.5 text-xs font-semibold ${w.exported ? "bg-accent-soft text-accent" : "bg-warn-soft text-warn"}`}>
          {w.exported ? "Exported" : "Not exported"}
        </span>
      </td>
      <td className="pr-4 pl-3">
        <div className="flex justify-end gap-0.5">
          <CopyButton text={w.address} />
          <IconButton icon={Eye} label="Show recovery phrase" onClick={() => onReveal(w)} />
          <IconButton icon={Download} label="Export with recovery phrase" onClick={() => onExport([w.id], true)} />
          <IconButton icon={Trash2} label="Remove from list" onClick={() => onRemove([w.id])} />
        </div>
      </td>
    </tr>
  );
});

function CopyButton({ text }: { text: string }) {
  const { toast } = useApp();
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 1600);
    return () => clearTimeout(timer);
  }, [copied]);
  const copy = () =>
    navigator.clipboard.writeText(text).then(
      () => setCopied(true),
      () => toast("error", "Windows did not let the app use the clipboard. Try again."),
    );
  return <IconButton icon={copied ? Check : Copy} label={copied ? "Copied" : "Copy public address"} className={copied ? "!text-accent" : ""} onClick={() => void copy()} />;
}

function ExportMenu({ disabled, onExport }: { disabled: boolean; onExport: (withPhrases: boolean) => void }) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const outside = (e: PointerEvent) => !root.current?.contains(e.target as Node) && setOpen(false);
    const escape = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("pointerdown", outside);
    document.addEventListener("keydown", escape);
    return () => {
      document.removeEventListener("pointerdown", outside);
      document.removeEventListener("keydown", escape);
    };
  }, [open]);
  const choose = (withPhrases: boolean) => {
    setOpen(false);
    onExport(withPhrases);
  };
  const item = "flex w-full gap-3 rounded-lg px-3 py-2.5 text-left transition hover:bg-raised";
  return (
    <div ref={root} className="relative">
      <Button size="sm" icon={Download} disabled={disabled} aria-haspopup="menu" aria-expanded={open} onClick={() => setOpen(!open)}>
        Export <ChevronDown size={14} aria-hidden />
      </Button>
      {open && (
        <div role="menu" className="absolute right-0 z-20 mt-1.5 w-[310px] animate-pop rounded-xl border border-line-strong bg-card p-1.5 shadow-pop">
          <button type="button" role="menuitem" className={item} onClick={() => choose(false)}>
            <FileText size={18} className="mt-0.5 shrink-0 text-text-3" aria-hidden />
            <span>
              <span className="block font-semibold">Public addresses only</span>
              <span className="text-[13px] text-text-2">CSV or JSON. Safe to share.</span>
            </span>
          </button>
          <button type="button" role="menuitem" className={item} onClick={() => choose(true)}>
            <FileKey size={18} className="mt-0.5 shrink-0 text-warn" aria-hidden />
            <span>
              <span className="block font-semibold">Wallets with recovery phrases</span>
              <span className="text-[13px] text-text-2">JSON, not encrypted. Keep it private.</span>
            </span>
          </button>
        </div>
      )}
    </div>
  );
}
