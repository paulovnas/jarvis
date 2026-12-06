import { useState } from "react";
import { Check, ChevronRight, Circle, GitBranch, TriangleAlert } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverHeader, PopoverTitle, PopoverTrigger } from "@/components/ui/popover";
import { activeAgent, STATUS_LABELS, type WorkflowAgent } from "@/core/workflow";
import { cn } from "@/lib/utils";

export function SubagentActivity({ workers, onSelect }: { workers: WorkflowAgent[]; onSelect: (worker: WorkflowAgent) => void }) {
  const [open, setOpen] = useState(false);
  const running = workers.filter(activeAgent).length;
  const total = workers.length;
  if (!total) return null;
  const label = total === 1 ? "1 subagente" : `${total} subagentes`;
  return <Popover open={open} onOpenChange={setOpen}>
    <PopoverTrigger render={<Button type="button" variant="outline" size="sm" className="h-6 shrink-0 cursor-pointer gap-1.5 rounded-full border-primary/20 bg-primary/8 px-2 text-[10px] text-primary transition-colors hover:border-primary/40 hover:bg-primary/14" aria-label={`Ver ${label}${running ? `, ${running} em atividade` : ""}`} />}>
      <GitBranch aria-hidden="true" className="size-3" />
      <span>{label}</span>
      {running > 0 && <span aria-hidden="true" className="size-1.5 rounded-full bg-primary motion-safe:animate-pulse" />}
    </PopoverTrigger>
    <PopoverContent align="start" side="top" sideOffset={7} className="w-[min(20rem,calc(100vw-1.5rem))] gap-1 p-1.5">
      <PopoverHeader className="flex-row items-center justify-between gap-2 px-2 py-1.5">
        <PopoverTitle className="text-xs">Subagentes</PopoverTitle>
        <span className="text-[10px] text-muted-foreground">{running > 0 ? `${running} em atividade` : "Execuções encerradas"}</span>
      </PopoverHeader>
      <ul aria-label="Execuções dos subagentes" className="max-h-60 overflow-y-auto">
        {workers.map(worker => {
          const live = activeAgent(worker);
          const Icon = worker.status === "completed" ? Check : ["failed", "blocked"].includes(worker.status) ? TriangleAlert : Circle;
          return <li key={worker.id}>
            <Button type="button" variant="ghost" onClick={() => { setOpen(false); onSelect(worker); }} className="h-auto min-h-11 w-full cursor-pointer justify-start gap-2.5 px-2 py-1.5 text-left">
              <span className={cn("grid size-6 shrink-0 place-items-center rounded-md bg-muted text-muted-foreground", live && "bg-primary/12 text-primary", worker.status === "completed" && "text-onedark-green")}>
                <Icon aria-hidden="true" className={cn("size-3", worker.status === "running" && "fill-current motion-safe:animate-pulse")} />
              </span>
              <span className="min-w-0 flex-1">
                <span className="block truncate text-xs font-medium">{worker.title}</span>
                <span className="block truncate text-[10px] text-muted-foreground"><span className="font-mono">{worker.options.model}</span> · {STATUS_LABELS[worker.status]}</span>
              </span>
              <ChevronRight aria-hidden="true" className="size-3 shrink-0 text-muted-foreground" />
            </Button>
          </li>;
        })}
      </ul>
    </PopoverContent>
  </Popover>;
}
