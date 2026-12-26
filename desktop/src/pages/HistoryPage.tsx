import { History, RotateCcw, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { SearchText } from "../components/Address";
import { Button, Card, IconButton, PageHeader, PhaseBadge } from "../components/ui";
import { formatClock, formatCount, formatDateTime } from "../lib/format";
import { useApp } from "../lib/state";
import { isActive, type HistoryEntry } from "../lib/types";

export function HistoryPage() {
  const { history, active, start, setDraft, setPage, deleteHistory, settings } = useApp();
  const [clearing, setClearing] = useState(false);
  useEffect(() => {
    if (!clearing) return;
    const timer = setTimeout(() => setClearing(false), 4000);
    return () => clearTimeout(timer);
  }, [clearing]);

  const rerun = async ({ config }: HistoryEntry) => {
    setDraft(config);
    setPage("dashboard");
    await start(config);
  };
  const clear = () => {
    if (clearing) void deleteHistory(null);
    setClearing(!clearing);
  };

  return (
    <>
      <PageHeader title="Search history" text="Your previous searches. Addresses and recovery phrases are never stored here.">
        <Button look={clearing ? "danger" : "secondary"} icon={Trash2} disabled={!history.some((h) => !isActive(h.phase))} onClick={clear}>
          {clearing ? "Click again to clear" : "Clear history"}
        </Button>
      </PageHeader>
      <Card className="overflow-clip">
        {history.length === 0 ? (
          <div className="flex flex-col items-center px-5 py-16 text-center">
            <div className="grid size-12 place-items-center rounded-xl bg-raised text-text-3">
              <History size={22} aria-hidden />
            </div>
            <div className="mt-3 font-semibold">No searches yet</div>
            <p className="mt-1 text-[13px] text-text-2">
              {settings.saveHistory ? "Every search you start is listed here, so you can run it again." : "Saving searches is turned off in Settings."}
            </p>
          </div>
        ) : (
          <table className="w-full text-left">
            <thead className="border-b border-line text-xs text-text-3">
              <tr>
                <th className="py-2.5 pr-3 pl-5 font-medium">Search</th>
                <th className="px-2 @4xl:px-3 font-medium">Started</th>
                <th className="hidden px-2 @4xl:px-3 font-medium @5xl:table-cell">Searched on</th>
                <th className="hidden px-2 @4xl:px-3 text-right font-medium @5xl:table-cell">Duration</th>
                <th className="hidden px-2 @4xl:px-3 text-right font-medium @4xl:table-cell">Addresses</th>
                <th className="px-2 @4xl:px-3 text-right font-medium">Found</th>
                <th className="px-2 @4xl:px-3 font-medium">Result</th>
                <th className="pr-3 pl-1 @4xl:pr-4 @4xl:pl-3" aria-label="Actions" />
              </tr>
            </thead>
            <tbody>
              {history.map((h) => (
                <tr key={h.id} className="h-13 border-b border-line last:border-0 hover:bg-raised/40">
                  <td className="max-w-[320px] min-w-[130px] py-2 pr-2 pl-5 wrap-anywhere">
                    <SearchText config={h.config} />
                  </td>
                  <td className="px-2 @4xl:px-3 text-[13px] whitespace-nowrap text-text-2">{formatDateTime(h.startedAt)}</td>
                  <td className="hidden px-2 @4xl:px-3 text-[13px] whitespace-nowrap text-text-2 @5xl:table-cell">
                    {h.config.device === "gpu" ? "GPU" : `CPU, ${h.config.threads} ${h.config.threads === 1 ? "thread" : "threads"}`}
                  </td>
                  <td className="hidden px-2 @4xl:px-3 text-right text-[13px] tabular-nums @5xl:table-cell">{isActive(h.phase) ? "-" : formatClock(h.elapsedMs)}</td>
                  <td className="hidden px-2 @4xl:px-3 text-right text-[13px] whitespace-nowrap tabular-nums @4xl:table-cell">{isActive(h.phase) ? "-" : formatCount(h.attempts)}</td>
                  <td className="px-2 @4xl:px-3 text-right text-[13px] whitespace-nowrap tabular-nums">
                    {isActive(h.phase) ? "-" : h.found.toLocaleString() + (h.config.stop === "count" ? ` of ${h.config.count.toLocaleString()}` : "")}
                  </td>
                  <td className="px-2 @4xl:px-3"><PhaseBadge phase={h.phase} /></td>
                  <td className="pr-3 pl-1 @4xl:pr-4 @4xl:pl-3">
                    <div className="flex justify-end gap-1">
                      <Button look="ghost" size="sm" icon={RotateCcw} disabled={active} onClick={() => void rerun(h)}>
                        Run again
                      </Button>
                      <IconButton icon={Trash2} label="Delete from history" disabled={isActive(h.phase)} onClick={() => void deleteHistory(h.id)} />
                    </div>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Card>
    </>
  );
}
