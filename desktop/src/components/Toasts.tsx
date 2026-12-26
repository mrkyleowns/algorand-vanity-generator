import { CircleAlert, CircleCheck, X } from "lucide-react";
import { useApp } from "../lib/state";
import { IconButton } from "./ui";

export function Toasts() {
  const { toasts, dismissToast } = useApp();
  return (
    <div aria-live="polite" className="fixed right-6 bottom-6 z-30 flex w-[400px] flex-col gap-2.5">
      {toasts.map((t) => (
        <div key={t.id} className="flex animate-page items-start gap-3 rounded-xl border border-line-strong bg-card py-2.5 pr-2 pl-4 shadow-pop">
          {t.kind === "error" ? (
            <CircleAlert size={18} className="mt-1.5 shrink-0 text-danger" aria-hidden />
          ) : (
            <CircleCheck size={18} className="mt-1.5 shrink-0 text-accent" aria-hidden />
          )}
          <span className="min-w-0 flex-1 py-1 break-words select-text">{t.text}</span>
          <IconButton icon={X} label="Dismiss" onClick={() => dismissToast(t.id)} />
        </div>
      ))}
    </div>
  );
}
