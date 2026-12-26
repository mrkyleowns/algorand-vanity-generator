import { EyeOff, ShieldAlert } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { Account } from "../lib/types";
import { Button } from "./ui";

const SHOW_SECONDS = 120;

/** Shows a recovery phrase for a short time. It can't be selected or copied: Windows keeps a clipboard history. */
export function PhraseDialog({ address, account, words, onClose }: { address: string; account: Account; words: string[]; onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [left, setLeft] = useState(SHOW_SECONDS);

  useEffect(() => {
    dialog.current?.showModal();
    const timer = setInterval(() => setLeft((s) => s - 1), 1000);
    return () => clearInterval(timer);
  }, []);
  useEffect(() => {
    if (left <= 0) onClose();
  }, [left, onClose]);

  return (
    <dialog
      ref={dialog}
      onClose={onClose}
      aria-labelledby="phrase-title"
      className="m-auto w-[640px] animate-pop rounded-2xl border border-line-strong bg-card p-6 text-text shadow-pop backdrop:bg-black/60 backdrop:backdrop-blur-sm"
    >
      <h2 id="phrase-title" className="font-display text-lg font-semibold">Recovery phrase</h2>
      <p className="mt-1 font-mono text-xs break-all text-text-2">{address}</p>
      <p className="mt-4 flex gap-2.5 rounded-lg bg-warn-soft px-3 py-2.5 text-[13px]">
        <ShieldAlert size={16} className="mt-px shrink-0 text-warn" aria-hidden />
        These 25 words are the wallet. Write them down in order, and never type them into a website or send them to anyone.
      </p>
      <ol className="mt-4 grid grid-cols-5 gap-2">
        {words.map((word, i) => (
          <li key={i} className="flex items-baseline gap-2 rounded-lg border border-line bg-field px-2.5 py-2">
            <span className="w-4 text-right text-[11px] text-text-3 tabular-nums">{i + 1}</span>
            <span className="font-mono text-[13px] font-semibold">{word}</span>
          </li>
        ))}
      </ol>
      {account === "falcon-1024" && (
        <p className="mt-4 text-[13px] text-text-2">
          <b className="font-semibold text-text">This is a Falcon-1024 account.</b> Note that down with the words, and import them only as that kind of account. As an ordinary account, they open a different, empty address.
        </p>
      )}
      <div className="mt-5 flex items-center justify-between">
        <span className="text-[13px] text-text-2">
          Hides in {Math.floor(left / 60)}:{String(left % 60).padStart(2, "0")}. Left out of screenshots.
        </span>
        <Button look="primary" icon={EyeOff} onClick={() => dialog.current?.close()} autoFocus>
          Hide
        </Button>
      </div>
    </dialog>
  );
}
