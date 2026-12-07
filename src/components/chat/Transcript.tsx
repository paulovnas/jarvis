import { memo, useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ArrowDown, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Skeleton } from "@/components/ui/skeleton";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "@/components/ui/tooltip";
import { finalTurnResponse, type AgentTurn, type ChatSnapshot, type HistoryExcerpt } from "@/core/chat";
import { historyWindow, type HistoryDirection } from "@/core/chat-history";
import type { ChatController } from "@/hooks/use-chat";
import type { QuestionDraft } from "@/core/questions";
import { AssistantMessageTurn } from "./AssistantMessageTurn";
import { UserMessageBubble } from "./UserMessageBubble";
import { CompactionMarker } from "./CompactionMarker";
import { executionDuration, useRunningClock } from "@/hooks/use-running-clock";
import { executionLabel, type ExecutionChoice } from "@/core/executors";
import type { ProjectLesson } from "@/core/project-learning";
import { useChatLearning } from "@/hooks/use-chat-learning";
import { useChatReactions } from "@/hooks/use-chat-reactions";
import { useChatMessageReceipts } from "@/hooks/use-chat-message-receipts";
import { useVisibleChatMessages } from "@/hooks/use-visible-chat-messages";
import { reactionKey, type ReactionTarget } from "@/core/chat-reactions";
import { useTranscriptVirtualization } from "./use-transcript-virtualization";
import type { Artifact } from "@/core/artifacts";
import type { BotIdentity } from "@/components/bots/types";
import type { BotMotion } from "@/components/bots/BotAvatar";
import { botMotionForTurn, type BotMotions } from "@/hooks/use-bot-motions";
import { useWorkflowTranscript } from "@/hooks/use-workflow";
import { BotConversationTurn, GroupWelcomeMessage, type BotTranscriptMode, type ExecutionSelection } from "./BotConversationTurn";
import { activeAgent, STATUS_LABELS, type WorkflowAgent } from "@/core/workflow";

function retryableTurn(turn: AgentTurn): boolean {
  if (!turn.error || (turn.status !== "error" && turn.status !== "interrupted")) return false;
  const flow = turn.options.workflow;
  return flow === undefined || flow === null || flow === "standard" || flow === "designer" || flow === "video" || flow === "image_generator"
    || flow === "planned" || flow === "complete" || flow === "publication"
    || flow === "custom";
}

export const TurnBody = memo(function TurnBody({ turn, conversationId, lessons, bot, motion, onRetry, onOpenArtifact, retrying = false, expandWork }: { turn: AgentTurn; conversationId?: string; lessons?: ProjectLesson[]; bot?: BotIdentity; motion?: BotMotion; onRetry?: (turnId: string) => void; onOpenArtifact?: (artifact: Artifact) => void; retrying?: boolean; expandWork?: boolean }) {
  const running = turn.status === "running";
  const now = useRunningClock(running && turn.activeSince !== null);
  const durationMs = executionDuration(turn.createdAt, turn.durationMs, running, now, turn.activeSince);
  const timestamp = new Date(turn.createdAt).toLocaleTimeString("pt-BR", { hour: "2-digit", minute: "2-digit" });
  const errorTitle = turn.error?.code === "progress_paused"
    ? "Execução pausada"
    : turn.status === "cancelled" || turn.status === "interrupted"
      ? "Execução interrompida"
      : "Falha na execução";
  const response = finalTurnResponse(turn);
  const liveSuperseded = turn.status === "cancelled" && turn.error?.code === "impeccable_live_superseded";
  const repeatedError = turn.error?.message.trim() === response.text.trim();
  const exportFileName = `Resposta-Mutira-${new Date(turn.createdAt).toISOString().slice(0, 16).replace("T", "-").replace(":", "-")}.md`;
  const sources = new Set([turn.id, ...(turn.auxiliaryMessages?.map(message => message.id) ?? [])]);
  const author = turn.botSpeaker ? { name: turn.botSpeaker.name, appearance: bot?.appearance, motion: motion ?? (running ? botMotionForTurn(turn) : undefined) } : undefined;
  return <AssistantMessageTurn author={author} onOpenArtifact={onOpenArtifact} onRetry={onRetry && retryableTurn(turn) ? () => onRetry(turn.id) : undefined} retrying={retrying} expandWork={expandWork} message={{
    id: turn.id, role: "assistant", content: liveSuperseded ? turn.error?.message ?? "" : running || repeatedError ? "" : response.text, timestamp,
    lessons: lessons?.filter(lesson => lesson.evidence.some(source => source.conversationId === conversationId && sources.has(source.messageId))),
    model: executionLabel(turn.options), streaming: running,
    work: running || turn.auxiliaryMessages?.length || turn.steps.some((step, index) => step.summary || step.tools.length || step.coreActivities?.length || (step.text && index < response.firstStep)) ? {
      auxiliaryMessages: turn.auxiliaryMessages,
      retry: running ? turn.steps[turn.steps.length - 1]?.retry : undefined,
      durationSeconds: Math.floor(durationMs / 1000),
      detailContext: conversationId ? { conversationId, turnId: turn.id } : undefined,
      steps: turn.steps.map((step, index) => ({ thinking: step.summary, tools: step.tools, coreActivities: step.coreActivities, commentary: running || index < response.firstStep ? step.text : "" })),
    } : undefined,
    error: turn.error && !liveSuperseded ? { title: errorTitle, message: turn.error.message } : undefined,
    exportFileName,
  }} />;
});

function HistoryRail({ entries, total, active, disabled, jump }: { entries: HistoryExcerpt[]; total: number; active: number; disabled: boolean; jump: (index: number) => void }) {
  const rail = useRef<HTMLElement>(null);
  const latest = entries[entries.length - 1]?.id;
  useLayoutEffect(() => {
    const element = rail.current;
    if (element && !element.matches(":hover, :focus-within")) {
      element.scrollTop = Math.max(0, element.scrollHeight - element.clientHeight);
    }
  }, [entries.length, latest]);
  if (entries.length < 10) return null;
  const selected = [...entries].reverse().find(entry => entry.index <= active)?.id;
  return <nav ref={rail} aria-label="Navegar pela conversa" style={{ maxHeight: `min(calc(100% - 32px), ${entries.length * Math.max(8, 18 - entries.length / 4)}px)` }} className="no-scrollbar group/rail absolute top-1/2 left-0 z-10 flex w-3.5 -translate-y-1/2 flex-col items-center overflow-y-auto overscroll-y-contain transition-[width] hover:w-7 focus-within:w-7 motion-reduce:transition-none">
    <TooltipProvider delay={150}>{entries.map(entry => <Tooltip key={entry.id}>
      <TooltipTrigger render={<Button variant="ghost" size="icon" />} disabled={disabled} aria-label={`Ir para interação ${entry.index + 1}: ${entry.user}`} aria-current={selected === entry.id ? "location" : undefined} onClick={() => jump(entry.index)} className="group h-4 min-h-2 w-full shrink cursor-pointer rounded-sm px-0 py-1 hover:bg-primary/10 focus-visible:bg-primary/10">
        <span aria-hidden="true" className={`block h-px rounded-full transition-[width,background-color] group-hover/rail:w-3 group-focus-within/rail:w-3 group-hover:w-5! group-focus-visible:w-5! motion-reduce:transition-none ${selected === entry.id ? "w-2 bg-onedark-blue" : "w-1 bg-muted-foreground/60 group-hover:bg-foreground"}`} />
      </TooltipTrigger>
      <TooltipContent side="right" sideOffset={8} className="block w-72 max-w-[min(288px,70vw)] space-y-2 border border-border bg-card p-3 text-foreground shadow-xl">
        <p className="font-mono text-[10px] tabular-nums text-muted-foreground">{entry.index + 1} / {total} <span className="float-right">{new Date(entry.createdAt).toLocaleDateString("pt-BR")}</span></p>
        <p className="line-clamp-2 text-xs font-medium">{entry.user}</p>
        {entry.assistant && <p className="line-clamp-3 border-t border-border pt-2 text-xs leading-relaxed text-muted-foreground">{entry.assistant}</p>}
      </TooltipContent>
    </Tooltip>)}</TooltipProvider>
  </nav>;
}

export type LatestVisibility = (conversationId: string, visible: boolean) => void;

function WorkerExecutionTranscript({ conversationId, agentId, bot, onOpenArtifact, subagent, ended }: { conversationId: string; agentId: string; bot?: BotIdentity; onOpenArtifact?: (artifact: Artifact) => void; subagent?: WorkflowAgent; ended?: boolean }) {
  const worker = useWorkflowTranscript(conversationId, agentId);
  const root = useRef<HTMLDivElement>(null);
  const follow = useRef(true);
  useLayoutEffect(() => {
    const viewport = root.current?.querySelector<HTMLElement>('[data-slot="scroll-area-viewport"]');
    if (viewport && follow.current) viewport.scrollTop = viewport.scrollHeight;
  }, [worker.data]);
  return <div ref={root} className="flex min-h-0 flex-1 flex-col">
    {subagent && !worker.data && (ended || subagent.status === "queued") ? <div className="space-y-4 overflow-auto px-5 py-4 text-sm">
      <div><p className="mb-1 text-xs font-medium text-muted-foreground">Tarefa delegada</p><p className="whitespace-pre-wrap break-words">{subagent.managedTask}</p></div>
      {subagent.handoff && <div><p className="mb-1 text-xs font-medium text-muted-foreground">Entrega</p><p className="whitespace-pre-wrap break-words">{subagent.handoff.summary}</p></div>}
      {subagent.error && <p className="text-xs text-destructive">{subagent.error}</p>}
    </div> : worker.error && !(subagent && worker.data) ? <div className="space-y-3 p-5"><p role="alert" className="text-sm text-destructive">{worker.error}</p><Button variant="outline" size="sm" className="cursor-pointer" onClick={worker.retry}>Tentar novamente</Button></div>
      : !worker.data ? <div role="status" aria-label="Carregando execução" className="space-y-3 p-6"><Skeleton className="ml-auto h-16 w-2/3" /><Skeleton className="h-6 w-1/3" /><Skeleton className="h-24 w-3/4" /></div>
      : <ScrollArea className="min-h-0 flex-1" onScrollCapture={event => { const view = event.target; if (view instanceof HTMLElement && view.dataset.slot === "scroll-area-viewport") follow.current = view.scrollHeight - view.scrollTop - view.clientHeight < 100; }}>
        <div className="px-5" aria-label="Histórico de execução do bot">{worker.data.turns.map(turn => <div key={turn.id}>
          <UserMessageBubble message={{ id: turn.id, role: "user", content: turn.user, parts: turn.parts, timestamp: new Date(turn.createdAt).toLocaleTimeString("pt-BR", { hour: "2-digit", minute: "2-digit" }) }} />
          <TurnBody turn={turn} bot={bot} expandWork onOpenArtifact={onOpenArtifact} />
        </div>)}</div>
      </ScrollArea>}
  </div>;
}

export function Transcript({ snapshot, chat, retryChoice, projectId, onLatestVisibility, bots, botMotions, onOpenArtifact, compact, initialTurnId, questionDrafts, receiptObscured }: { snapshot: ChatSnapshot; chat: ChatController; retryChoice?: ExecutionChoice | null; projectId?: string; onLatestVisibility?: LatestVisibility; bots?: BotIdentity[]; botMotions?: BotMotions; onOpenArtifact?: (artifact: Artifact) => void; compact?: BotTranscriptMode; initialTurnId?: string; questionDrafts?: Map<string, QuestionDraft>; receiptObscured?: boolean }) {
  const dock = compact?.presentation === "dock";
  const lessons = useChatLearning(projectId, snapshot);
  const root = useRef<HTMLDivElement>(null);
  const initiallyFollowing = !initialTurnId || initialTurnId === snapshot.activeTurnId;
  const follow = useRef(initiallyFollowing);
  const initial = useRef(initiallyFollowing ? undefined : initialTurnId);
  const inFlight = useRef(false);
  const restoring = useRef(false);
  const lastScroll = useRef(0);
  const anchor = useRef<{ id?: string; offset: number; target?: number; latest?: boolean; ready: boolean } | null>(null);
  const [restoreVersion, setRestoreVersion] = useState(0);
  const [visible, setVisible] = useState<number | null>(null);
  const [execution, setExecution] = useState<ExecutionSelection | null>(null);
  const [localQuestionDrafts] = useState(() => new Map<string, QuestionDraft>());
  const window = historyWindow(snapshot);
  const hasOlder = window.start > 0;
  const hasNewer = window.start + snapshot.turns.length < window.total;
  const viewport = useCallback(() => root.current?.querySelector<HTMLElement>('[data-slot="scroll-area-viewport"]'), []);
  const reportLatest = useCallback(() => {
    const view = root.current?.querySelector<HTMLElement>('[data-slot="scroll-area-viewport"]');
    onLatestVisibility?.(snapshot.conversationId, Boolean(view && view.clientHeight > 0 && !hasNewer && !chat.historyLoading && !anchor.current
      && view.scrollHeight - view.scrollTop - view.clientHeight < 80));
  }, [onLatestVisibility, snapshot.conversationId, hasNewer, chat.historyLoading]);
  const adjusted = useCallback((top: number) => { lastScroll.current = top; reportLatest(); }, [reportLatest]);
  const turns = useMemo(() => chat.pendingTurn && !snapshot.turns.some(turn => turn.id === chat.pendingTurn?.id) ? [...snapshot.turns, chat.pendingTurn] : snapshot.turns, [snapshot.turns, chat.pendingTurn]);
  const ids = useMemo(() => turns.map(turn => turn.id), [turns]);
  const reactions = useChatReactions(compact ? snapshot.conversationId : null, snapshot.turns.map(turn => turn.id));
  const receipts = useChatMessageReceipts(compact ? snapshot.conversationId : null, snapshot.turns.map(turn => turn.id));
  useVisibleChatMessages({
    conversationId: compact && !receiptObscured && !execution && !chat.historyLoading ? snapshot.conversationId : null,
    scope: receipts.scope,
    getViewport: viewport,
    markSeen: receipts.markSeen,
    focused: receipts.focused,
  });
  const receiptFor = (target: ReactionTarget) => receipts.messages.get(reactionKey(target));
  const retained = turns.filter(turn => turn.status === "running" || turn.id === snapshot.activeTurnId || turn.id === chat.pendingTurn?.id).map(turn => turn.id);
  const { list, height, rows: virtualRows, update: updateWindow, jump } = useTranscriptVirtualization(root, ids, retained, follow, !hasNewer, adjusted);
  useLayoutEffect(() => () => onLatestVisibility?.(snapshot.conversationId, false), [onLatestVisibility, snapshot.conversationId]);
  const rows = () => Array.from(root.current?.querySelectorAll<HTMLElement>('[data-turn-id]') ?? []);
  const navigate = async (direction: HistoryDirection) => {
    if (inFlight.current) return;
    const view = viewport();
    const top = view?.getBoundingClientRect().top ?? 0;
    const row = rows().find(row => row.getBoundingClientRect().bottom > top);
    anchor.current = { id: row?.dataset.turnId, offset: (row?.getBoundingClientRect().top ?? top) - top, target: typeof direction === "number" ? direction : undefined, latest: direction === "latest", ready: false };
    follow.current = false; inFlight.current = true;
    onLatestVisibility?.(snapshot.conversationId, false);
    const ok = await chat.loadHistory(direction);
    inFlight.current = false;
    if (ok && anchor.current) { anchor.current.ready = true; setRestoreVersion(version => version + 1); }
    else anchor.current = null;
  };
  useLayoutEffect(() => {
    const view = viewport(); if (!view) return;
    if (initial.current) {
      jump(initial.current, 12);
      lastScroll.current = view.scrollTop;
      initial.current = undefined;
    }
    const saved = anchor.current;
    if (saved?.ready) {
      restoring.current = true;
      const id = saved.target !== undefined ? snapshot.turns[saved.target - window.start]?.id : saved.id;
      if (saved.latest) { view.scrollTop = view.scrollHeight; follow.current = true; updateWindow(); }
      else if (id) jump(id, saved.target !== undefined ? 12 : saved.offset);
      lastScroll.current = view.scrollTop;
      anchor.current = null;
      requestAnimationFrame(() => {
        restoring.current = false;
        if (saved.latest) setVisible(window.total - 1);
        else if (saved.target !== undefined) setVisible(saved.target);
        reportLatest();
      });
    } else if (follow.current && !hasNewer) { view.scrollTop = view.scrollHeight; lastScroll.current = view.scrollTop; }
    reportLatest();
  }, [snapshot.turns, chat.pendingTurn, hasNewer, restoreVersion, window.start, window.total, reportLatest, jump, updateWindow, viewport]);

  const subagent = execution?.subagent && (compact?.workers?.find(agent => agent.id === execution.agentId) ?? execution.subagent);
  const workerEnded = subagent && (!activeAgent(subagent) || snapshot.activeTurnId !== execution?.turnId);
  return <div ref={root} className="relative flex min-h-0 flex-1 flex-col overflow-hidden">
    {!dock && <HistoryRail entries={snapshot.navigation ?? []} total={window.total} active={visible ?? window.total - 1} disabled={chat.historyLoading} jump={index => { void navigate(index); }} />}
    <ScrollArea className="transcript-scroll h-0 min-h-0 flex-1 overflow-hidden" onScrollCapture={event => {
      const target = event.target;
      if (!(target instanceof HTMLElement) || target.dataset.slot !== "scroll-area-viewport" || restoring.current) return;
      // WebKit can emit elastic overscroll positions outside the content bounds.
      if (target.scrollTop < 0 || target.scrollTop > Math.max(0, target.scrollHeight - target.clientHeight)) return;
      const previous = lastScroll.current; lastScroll.current = target.scrollTop;
      const remaining = target.scrollHeight - target.scrollTop - target.clientHeight;
      if (!hasNewer && remaining < 80) follow.current = true;
      else if (target.scrollTop < previous) follow.current = false;
      const index = updateWindow();
      if (index !== undefined) setVisible(index < snapshot.turns.length ? window.start + index : window.total);
      reportLatest();
      if (dock || chat.historyLoading || chat.historyError) return;
      if (hasOlder && target.scrollTop < 160 && target.scrollTop < previous) void navigate("older");
      else if (hasNewer && remaining < 160 && target.scrollTop > previous) void navigate("newer");
    }}>
      <div className={`mx-auto w-full max-w-4xl min-w-0 ${dock ? "px-3" : "px-5"}`} aria-label="Histórico de mensagens">
        {compact?.welcome && window.start === 0 && <GroupWelcomeMessage welcome={compact.welcome} dock={dock} bots={bots} />}
        {!dock && hasOlder && <div data-history-older className="flex justify-center py-3"><Button variant="ghost" size="sm" className="cursor-pointer text-xs text-muted-foreground" disabled={chat.historyLoading} onClick={() => { void navigate("older"); }}>Mensagens anteriores</Button></div>}
        {chat.historyLoading && <div role="status" aria-label="Carregando trecho" className="space-y-2 py-3 pl-4"><Skeleton className="h-3 w-1/3" /><Skeleton className="h-3 w-2/3" /></div>}
        {chat.historyError && <p role="alert" className="px-4 py-2 text-xs text-destructive">{chat.historyError}</p>}
        <div ref={list} data-virtual-turns role="list" aria-label="Interações" className="relative [overflow-anchor:none]" style={{ height }}>
        {virtualRows.map(row => {
          const turn = turns[row.index];
          const activity = turn.botSpeaker ? botMotions?.get(turn.botSpeaker.id) : undefined;
          const absoluteIndex = row.index < snapshot.turns.length ? window.start + row.index : window.total;
          const retry = retryChoice && !hasNewer && !snapshot.activeTurnId && !chat.pending && !chat.pendingTurn && absoluteIndex === window.total - 1 && retryableTurn(turn) ? () => { void chat.retryTurn(turn.id, retryChoice); } : undefined;
          return <div key={turn.id} role="listitem" aria-posinset={absoluteIndex + 1} aria-setsize={window.total + turns.length - snapshot.turns.length} data-turn-id={turn.id} data-turn-index={absoluteIndex} className="absolute inset-x-0 flow-root [overflow-anchor:none]" style={{ top: row.top }}>
          {compact ? <BotConversationTurn turn={turn} mode={compact} bots={bots} motions={botMotions} reactions={row.index < snapshot.turns.length ? reactions : undefined} receiptFor={row.index < snapshot.turns.length ? receiptFor : undefined} questioning={{ conversationId: snapshot.conversationId, pending: snapshot.pendingQuestion, chat, drafts: questionDrafts ?? localQuestionDrafts }} onOpenDetails={dock ? undefined : setExecution} onOpenArtifact={onOpenArtifact} retrying={chat.retryingTurnIds.has(turn.id)} onRetry={dock ? undefined : retry} /> : <>
            <UserMessageBubble message={{ id: turn.id, role: "user", content: turn.user, parts: turn.parts, timestamp: new Date(turn.createdAt).toLocaleTimeString("pt-BR", { hour: "2-digit", minute: "2-digit" }) }} />
            {snapshot.compactions?.filter(event => event.turnId === turn.id && !event.afterTurn).map(event => <CompactionMarker key={event.id} event={event} />)}
            <TurnBody turn={turn} onOpenArtifact={onOpenArtifact} conversationId={snapshot.conversationId} lessons={lessons} bot={bots?.find(bot => bot.id === turn.botSpeaker?.id)} motion={activity?.turnId === turn.id ? activity.motion : undefined} retrying={chat.retryingTurnIds.has(turn.id)} expandWork={initialTurnId === turn.id} onRetry={retry} />
            {snapshot.compactions?.filter(event => event.turnId === turn.id && event.afterTurn).map(event => <CompactionMarker key={event.id} event={event} />)}
          </>}
        </div>; })}
        </div>
        {!dock && hasNewer && <div data-history-newer className="flex justify-center py-3"><Button variant="ghost" size="sm" className="cursor-pointer text-xs text-muted-foreground" disabled={chat.historyLoading} onClick={() => { void navigate("newer"); }}>Mensagens seguintes</Button></div>}
      </div>
    </ScrollArea>
    {!dock && hasNewer && <Button variant="outline" size="sm" disabled={chat.historyLoading} className="absolute bottom-3 left-1/2 -translate-x-1/2 cursor-pointer gap-2 bg-card shadow-lg" onClick={() => { void navigate("latest"); }}><ArrowDown className="size-3.5" />Voltar ao presente</Button>}
    {!dock && execution && <Dialog open onOpenChange={open => { if (!open) setExecution(null); }}>
      <DialogContent showCloseButton={false} className="dark scheme-dark flex h-[min(85dvh,720px)] min-h-0 flex-col gap-0 overflow-hidden p-0 sm:max-w-3xl">
        <DialogHeader className="shrink-0 border-b border-border px-5 py-4 pr-12">
          <DialogTitle>{subagent ? execution.name : `Execução de ${execution.name}`}</DialogTitle>
          <DialogDescription>{subagent ? <><span className="font-mono">{subagent.options.model}</span> · {workerEnded && activeAgent(subagent) ? "Sessão encerrada" : STATUS_LABELS[subagent.status]}</> : "Histórico detalhado da conversa e das ferramentas que o bot usou."}</DialogDescription>
        </DialogHeader>
        <DialogClose render={<Button type="button" variant="ghost" size="icon-sm" />} className="absolute right-3 top-3 cursor-pointer" aria-label="Fechar execução"><X aria-hidden="true" /></DialogClose>
        {execution.agentId ? <WorkerExecutionTranscript key={execution.agentId} conversationId={snapshot.conversationId} agentId={execution.agentId} subagent={subagent} ended={workerEnded} bot={subagent ? undefined : bots?.find(bot => bot.id === execution.botId)} onOpenArtifact={onOpenArtifact ? artifact => { setExecution(null); onOpenArtifact(artifact); } : undefined} />
          : <Transcript snapshot={snapshot} chat={chat} retryChoice={retryChoice} projectId={projectId} bots={bots} botMotions={botMotions} initialTurnId={execution.turnId} onOpenArtifact={onOpenArtifact ? artifact => { setExecution(null); onOpenArtifact(artifact); } : undefined} />}
      </DialogContent>
    </Dialog>}
  </div>;
}
