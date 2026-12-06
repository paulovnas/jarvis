import { useEffect, useRef, useState, type ComponentProps, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Ban, Check, ChevronDown, Circle, CircleDot, PanelRight, Target, Trash2, Users, X } from "lucide-react";
import { toast } from "sonner";
import { AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger } from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { Progress } from "@/components/ui/progress";
import { ScrollArea } from "@/components/ui/scroll-area";
import type { DirectTask } from "@/core/chat";
import { executionSelection, executorOf } from "@/core/executors";
import { libraryError } from "@/core/library";
import { reasoningLabel } from "@/core/reasoning";
import type { BotMotions } from "@/hooks/use-bot-motions";
import { BotAvatar } from "./BotAvatar";
import { BotProfileForm } from "./BotDialogs";
import type { BotDraft, BotItem } from "./types";

type ConversationGoal = { id: string; request: string; tasks: DirectTask[]; active: boolean };

const goalSteps = {
  completed: { icon: Check, label: "Concluída", tone: "text-onedark-green" },
  in_progress: { icon: CircleDot, label: "Em andamento", tone: "text-onedark-blue" },
  blocked: { icon: Ban, label: "Bloqueada", tone: "text-destructive" },
  pending: { icon: Circle, label: "Pendente", tone: "text-muted-foreground" },
} as const;

function GoalTimeline({ goal, completed }: { goal: ConversationGoal; completed: number }) {
  const title = goal.request.trim().replace(/\s+/g, " ");
  const active = goal.active ? goal.tasks.find(task => task.status === "in_progress") : undefined;
  // Measure the text at the open width so line breaks don't change the animated height.
  return <section aria-label="Andamento da meta" className="w-[calc(min(28rem,100cqw)-2px)] border-t border-border/70 px-3.5 pb-3.5 pt-3">
    <div className="mb-3 space-y-2">
      <div className="flex min-w-0 items-start justify-between gap-3">
        <h2 className="line-clamp-2 min-w-0 text-xs font-medium leading-5" title={title}>{title || "Meta da conversa"}</h2>
        <span className="shrink-0 pt-0.5 font-mono text-[10px] tabular-nums text-muted-foreground">{completed} de {goal.tasks.length}</span>
      </div>
      <Progress aria-label="Progresso da meta" value={completed * 100 / goal.tasks.length} className="[&_[data-slot=progress-indicator]]:transition-[width] motion-reduce:[&_[data-slot=progress-indicator]]:transition-none" />
    </div>
    <ol aria-label="Etapas da meta" className="max-h-[min(32dvh,14rem)] overflow-y-auto overscroll-contain pl-1 pr-1">
      {goal.tasks.map(task => {
        const step = goalSteps[task.status];
        return <li key={task.id} aria-current={active?.id === task.id ? "step" : undefined} className="group/step relative grid grid-cols-[1.25rem_1fr] gap-2 pb-2.5 last:pb-0">
          <div className="relative flex justify-center"><span aria-hidden="true" className="absolute bottom-0 top-3 w-px translate-y-2.5 bg-border group-last/step:hidden" /><step.icon aria-hidden="true" className={`relative z-10 mt-1 size-3.5 bg-card ${step.tone}`} /></div>
          <div className="min-w-0"><p className={`break-words text-xs leading-5 ${task.status === "pending" ? "text-muted-foreground" : "text-foreground"}`}>{task.title}</p><span className={`block text-[10px] leading-4 ${step.tone}`}>{step.label}</span></div>
        </li>;
      })}
    </ol>
  </section>;
}

export function ConversationIdentity({ name, participants, motions, expanded, group, onToggle, goal }: { name: string; participants: BotItem[]; motions: BotMotions; expanded: boolean; group: boolean; onToggle: () => void; goal?: ConversationGoal }) {
  const [openGoal, setOpenGoal] = useState<string | null>(null);
  const plan = goal?.tasks.length ? goal : undefined;
  const showingGoal = Boolean(plan && openGoal === plan.id);
  const completed = plan?.tasks.filter(task => task.status === "completed").length ?? 0;
  const done = completed === plan?.tasks.length;
  const island = useRef<HTMLDivElement>(null);
  const goalTrigger = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    const element = island.current;
    if (!showingGoal || !element) return;
    const owner = element.ownerDocument;
    const dismissPointer = (event: PointerEvent) => {
      if (!event.composedPath().includes(element)) setOpenGoal(null);
    };
    const dismissEscape = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || event.isComposing) return;
      setOpenGoal(null);
      if (element.contains(owner.activeElement)) goalTrigger.current?.focus();
    };
    owner.addEventListener("pointerdown", dismissPointer, true);
    owner.addEventListener("keydown", dismissEscape);
    return () => {
      owner.removeEventListener("pointerdown", dismissPointer, true);
      owner.removeEventListener("keydown", dismissEscape);
    };
  }, [showingGoal]);

  return <header className="@container relative z-10 flex min-h-12 shrink-0 justify-center px-3 py-2">
    <Collapsible render={<div ref={island} />} open={showingGoal} onOpenChange={open => setOpenGoal(open ? plan?.id ?? null : null)}
      className={`pointer-events-auto min-w-0 overflow-hidden border border-border bg-card shadow-sm transition-[max-width,box-shadow] duration-300 ease-[cubic-bezier(.22,1,.36,1)] motion-reduce:transition-none ${plan ? `w-full rounded-2xl ${showingGoal ? "max-w-[28rem] shadow-lg" : "max-w-72"}` : "max-w-full rounded-full"}`}>
      <div className="flex min-w-0 items-center gap-0.5 p-0.5">
        <Button type="button" variant="ghost" aria-expanded={expanded} aria-controls="inspector-panel-content" aria-label={`Detalhes ${group ? "do grupo" : "do bot"} ${name}`} onClick={onToggle} className="h-8 min-w-0 flex-1 cursor-pointer justify-start gap-2 rounded-full px-2.5 text-sm transition-[padding,background-color,transform] hover:bg-accent active:scale-[.97] aria-expanded:bg-accent aria-expanded:px-3.5 motion-reduce:transition-none motion-reduce:active:scale-100">
          <span aria-hidden="true" className="flex shrink-0 items-center -space-x-1.5">
            {participants.length ? participants.slice(0, 3).map(bot => <BotAvatar key={bot.id} appearance={bot.appearance} size="small" motion={motions.get(bot.id)?.motion ?? "idle"} />) : <Users className="size-4 text-muted-foreground" />}
          </span>
          <span className="min-w-0 truncate">{name}</span>
          <PanelRight aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />
        </Button>
        {plan && <>
          <span aria-hidden="true" className="h-4 w-px shrink-0 bg-border" />
          <CollapsibleTrigger render={<Button ref={goalTrigger} type="button" variant="ghost" />} aria-label={`Meta da conversa, ${completed} de ${plan.tasks.length} etapas concluídas`} className="group h-8 shrink-0 cursor-pointer gap-1.5 rounded-full px-2.5 text-xs text-muted-foreground aria-expanded:bg-accent">
            {done ? <Check aria-hidden="true" className="size-3.5 text-onedark-green" /> : <Target aria-hidden="true" className="size-3.5 text-onedark-blue" />}
            <span className="font-mono text-[10px] tabular-nums">{completed}/{plan.tasks.length}</span>
            <ChevronDown aria-hidden="true" className="size-3 transition-transform group-aria-expanded:rotate-180 motion-reduce:transition-none" />
          </CollapsibleTrigger>
        </>}
      </div>
      {plan && <CollapsibleContent className="h-(--collapsible-panel-height) overflow-hidden transition-[height,opacity] duration-300 ease-[cubic-bezier(.22,1,.36,1)] [transition-delay:0ms,65ms] data-starting-style:h-0 data-starting-style:opacity-0 data-ending-style:h-0 data-ending-style:opacity-0 data-ending-style:[transition-delay:0ms] motion-reduce:transition-none">
        <GoalTimeline goal={plan} completed={completed} />
      </CollapsibleContent>}
    </Collapsible>
  </header>;
}

export function ConversationDetails({ name, title = "Detalhes", onClose, children }: { name: string; title?: string; onClose: () => void; children: ReactNode }) {
  return <aside aria-label={`Detalhes de ${name}`} className="flex h-full min-h-0 min-w-0 flex-col overflow-hidden bg-sidebar">
    <header className="flex h-10 shrink-0 items-center justify-between border-b border-border px-3">
      <h2 className="truncate text-xs font-semibold">{title}</h2>
      <Button type="button" variant="ghost" size="icon-sm" aria-label="Fechar detalhes" onClick={onClose} className="cursor-pointer"><X aria-hidden="true" /></Button>
    </header>
    {children}
  </aside>;
}

type BotProfileProps = ComponentProps<typeof BotProfileForm>;

export function BotConversationProfile({ bot, motions, conversationId, busy, modelGroups, groups, pending, error, onSave, onDelete, onCleared }: {
  bot: BotItem; motions: BotMotions; conversationId: string; busy: boolean; onCleared: (snapshot: unknown) => void; onSave: (draft: BotDraft) => Promise<boolean>;
} & Pick<BotProfileProps, "modelGroups" | "groups" | "pending" | "error" | "onDelete">) {
  const [editing, setEditing] = useState(false);
  const model = bot.model;
  const modelLabel = (configured: BotDraft["model"]) => {
    const selection = executionSelection(configured);
    const match = selection && modelGroups.filter(entry => executorOf(entry) === executorOf(selection)).flatMap(entry => entry.models).find(item => item.value === selection.model);
    return match?.label ?? configured?.model ?? "Padrão do Mutira";
  };
  const save = async (draft: BotDraft) => {
    if (await onSave(draft)) setEditing(false);
  };
  if (editing) {
    return <BotProfileForm bot={bot} groups={groups} modelGroups={modelGroups} pending={pending} error={error} onClose={() => setEditing(false)} onSave={draft => void save(draft)} onDelete={onDelete} />;
  }
  return <ScrollArea className="min-h-0 flex-1">
    <div className="space-y-4 p-4">
      <div className="flex flex-col items-center gap-2 text-center"><BotAvatar appearance={bot.appearance} size="large" motion={motions.get(bot.id)?.motion ?? "idle"} /><h3 className="max-w-full break-words text-base font-semibold">{bot.name}</h3>{bot.description && <p className="whitespace-pre-wrap break-words text-sm text-muted-foreground">{bot.description}</p>}</div>
      <dl className="divide-y divide-border rounded-xl border border-border bg-card text-xs">
        <div className="space-y-1 p-3"><dt className="text-muted-foreground">Modelo</dt><dd className="break-words font-mono text-foreground">{modelLabel(model)}</dd></div>
        {model?.reasoning && <div className="space-y-1 p-3"><dt className="text-muted-foreground">Raciocínio</dt><dd className="text-foreground">{reasoningLabel(model.reasoning)}</dd></div>}
        {model?.fallback && <div className="space-y-1 p-3"><dt className="text-muted-foreground">Modelo reserva</dt><dd className="break-words font-mono text-foreground">{modelLabel(model.fallback)}{model.fallback.reasoning && ` · ${reasoningLabel(model.fallback.reasoning)}`}</dd></div>}
      </dl>
      <Button type="button" variant="outline" size="sm" onClick={() => setEditing(true)} className="w-full cursor-pointer">Editar perfil</Button>
      <ResetBotChat bot={bot} conversationId={conversationId} busy={busy} onCleared={onCleared} />
    </div>
  </ScrollArea>;
}

function ResetBotChat({ bot, conversationId, busy, onCleared }: { bot: BotItem; conversationId: string; busy: boolean; onCleared: (snapshot: unknown) => void }) {
  const [open, setOpen] = useState(false);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string>();
  const inFlight = useRef(false);
  const clear = async () => {
    if (busy || inFlight.current) return;
    inFlight.current = true;
    setPending(true);
    setError(undefined);
    try {
      const snapshot = await invoke<unknown>("clear_bot_chat", { botId: bot.id, conversationId, confirmed: true });
      onCleared(snapshot);
      setOpen(false);
      toast.success("Conversa limpa");
    } catch (cause) {
      setError(libraryError(cause, "Não foi possível limpar esta conversa."));
    } finally {
      inFlight.current = false;
      setPending(false);
    }
  };
  return <div className="space-y-1 border-t border-border pt-3"><AlertDialog open={open} onOpenChange={next => { if (!inFlight.current) { setOpen(next); setError(undefined); } }}>
    <AlertDialogTrigger disabled={busy} render={<Button type="button" variant="ghost" size="sm" className="w-full cursor-pointer justify-start text-destructive" />}><Trash2 aria-hidden="true" />Limpar conversa</AlertDialogTrigger>
    <AlertDialogContent className="dark scheme-dark">
      <AlertDialogHeader><AlertDialogTitle>Limpar a conversa com {bot.name}?</AlertDialogTitle><AlertDialogDescription>O histórico deste chat será apagado. O perfil, a memória e os artefatos do bot serão preservados.</AlertDialogDescription></AlertDialogHeader>
      {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
      <AlertDialogFooter><AlertDialogCancel disabled={pending} className="cursor-pointer">Cancelar</AlertDialogCancel><AlertDialogAction disabled={pending || busy} variant="destructive" className="cursor-pointer" onClick={() => void clear()}>{pending ? "Limpando…" : "Limpar conversa"}</AlertDialogAction></AlertDialogFooter>
    </AlertDialogContent>
  </AlertDialog>{busy && <p className="px-2 text-xs text-muted-foreground">Disponível quando o chat estiver ocioso.</p>}</div>;
}
