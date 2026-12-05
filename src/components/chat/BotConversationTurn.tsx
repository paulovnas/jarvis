import { ChevronRight, RotateCcw } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Hint } from "@/components/ui/hint";
import { BotAvatar, type BotMotion } from "@/components/bots/BotAvatar";
import { BotPresence } from "@/components/bots/BotPresence";
import type { BotIdentity } from "@/components/bots/types";
import { ArtifactReceiptCard } from "@/components/artifacts/ArtifactReceiptCard";
import { artifactReceipt, type Artifact } from "@/core/artifacts";
import { finalTurnResponse, type AgentTurn } from "@/core/chat";
import { isRepeatedReaction, reactionKey, type ReactionTarget } from "@/core/chat-reactions";
import { questionMessageSchema, questionRequestSchema, readQuestionResponse, type PendingQuestion, type QuestionDraft } from "@/core/questions";
import type { BotGroupMessage } from "@/generated/ipc";
import { activeAgent, type WorkflowAgent } from "@/core/workflow";
import { botMotionForTurn, type BotMotions } from "@/hooks/use-bot-motions";
import type { ChatReactionController } from "@/hooks/use-chat-reactions";
import type { ChatController } from "@/hooks/use-chat";
import { executionDuration, formatExecutionDuration, useRunningClock } from "@/hooks/use-running-clock";
import { GeneratedImageCard } from "./GeneratedImageCard";
import { LazyChatMarkdown } from "./LazyChatMarkdown";
import { reasoningPreview } from "./reasoning-preview";
import { UserMessageBubble } from "./UserMessageBubble";
import { MessageReactions, ReactionPicker } from "./MessageReactions";
import { BotQuestionMessage } from "./BotQuestionMessage";

type Speaker = Pick<BotIdentity, "id" | "name">;
export type BotTranscriptMode = { fallback: BotIdentity; adminId?: string; workers?: WorkflowAgent[]; awaitingUser?: boolean };
export type ExecutionSelection = { turnId: string; name: string; botId: string; agentId?: string };
type Questions = { conversationId: string; pending?: PendingQuestion | null; chat: ChatController; drafts: Map<string, QuestionDraft> };

const time = (value: number) => new Date(value).toLocaleTimeString("pt-BR", { hour: "2-digit", minute: "2-digit" });
const notReacted = [] as const;

function reactionControls(controller: ChatReactionController | undefined, target: ReactionTarget, bots?: BotIdentity[]) {
  if (!controller) return {};
  const reactions = controller.messages.get(reactionKey(target)) ?? notReacted;
  return {
    reactionPicker: <ReactionPicker reactions={reactions} onChange={(emoji, enabled) => controller.change(target, emoji, enabled)} />,
    reactions: <MessageReactions reactions={reactions} bots={bots} />,
  };
}

function InlineActivity({ label, turn, waiting }: { label: string; turn: AgentTurn; waiting: boolean }) {
  const now = useRunningClock(turn.activeSince !== null);
  const duration = executionDuration(turn.createdAt, turn.durationMs, true, now, turn.activeSince);
  return <div className="mr-auto flex min-w-0 items-center gap-1.5 text-[11px] leading-4">
    {waiting ? <span aria-hidden="true" className="size-1.5 shrink-0 rounded-full bg-muted-foreground/60" /> : <BotPresence placement="inline" />}
    <Hint content={label} whenTruncated><span role="status" className="truncate">{label}</span></Hint>
    <span aria-label="Tempo de trabalho" className="shrink-0 font-mono text-[10px] tabular-nums">{formatExecutionDuration(duration)}</span>
  </div>;
}

function BotBubble({ speaker, recipient, content, when, bots, adminId, onOpen, activity, motion, reactionPicker, reactions }: {
  speaker: Speaker; recipient?: Speaker; content: string; when: number; bots?: BotIdentity[]; adminId?: string; onOpen: () => void;
  activity?: { label: string; turn: AgentTurn; waiting: boolean }; motion?: BotMotion;
} & ReturnType<typeof reactionControls>) {
  const author = bots?.find(bot => bot.id === speaker.id);
  const addressed = recipient && bots?.find(bot => bot.id === recipient.id);
  return <article className="my-3 flex min-w-0 items-end gap-2" aria-label={`Mensagem de ${speaker.name}`}>
    <span aria-hidden="true" className="mb-0.5 grid size-8 shrink-0 place-items-center">
      {author ? <BotAvatar appearance={author.appearance} size="small" motion={motion} /> : <span className="grid size-6 place-items-center rounded-full bg-secondary text-[10px] text-muted-foreground">{speaker.name.slice(0, 1)}</span>}
    </span>
    <div className="min-w-0 max-w-[min(88%,45rem)]">
      <div className="mb-1 flex min-w-0 items-center gap-2 px-2"><span className="truncate text-xs font-semibold text-foreground">{speaker.name}</span>{adminId === speaker.id && <Badge variant="secondary" className="h-4 px-1.5 text-[9px]">Admin</Badge>}</div>
      <div className="group/message relative flex min-w-0 flex-col">
      <div className="max-w-full rounded-2xl rounded-bl-md border border-border/70 bg-card px-3.5 py-2 text-[13px] leading-6 text-foreground">
        <div className="assistant-prose min-w-0 [overflow-wrap:anywhere] [&>[data-bot-mention]+p]:inline [&_p+p]:mt-2 [&_ul]:list-disc [&_ul]:pl-5 [&_ol]:list-decimal [&_ol]:pl-5 [&_pre]:my-2 [&_pre]:max-w-full [&_pre]:overflow-auto [&_pre]:rounded-lg [&_pre]:bg-background [&_pre]:p-2 [&_pre]:text-xs [&_table]:block [&_table]:overflow-x-auto">
          {recipient && <span data-bot-mention className="mr-1.5 inline-flex max-w-full items-center gap-1 rounded-full bg-primary/10 px-1.5 py-0.5 align-middle text-xs font-medium text-primary [&_.bot-avatar]:size-4"><span aria-hidden="true">{addressed && <BotAvatar appearance={addressed.appearance} size="small" />}</span><span className="min-w-0 truncate">@{recipient.name}</span></span>}
          <LazyChatMarkdown content={content} />
        </div>
        <div className="mt-1 flex min-w-0 items-center justify-end gap-2 text-muted-foreground">
          {activity && <InlineActivity {...activity} />}
          <Hint content="Abrir detalhes da execução"><Button type="button" variant="ghost" size="sm" onClick={onOpen} className="group/time h-5 shrink-0 cursor-pointer gap-0.5 px-1 font-mono text-[10px] tabular-nums text-muted-foreground" aria-label={`Abrir detalhes da resposta de ${speaker.name}`}><time>{time(when)}</time><ChevronRight aria-hidden="true" className="size-3 opacity-35 group-hover/time:opacity-100 group-focus-visible/time:opacity-100" /></Button></Hint>
        </div>
      </div>
      {reactionPicker}
      {reactions}
      </div>
    </div>
  </article>;
}

function ActivityLine({ name, label, bot, motion, active, waiting = false, started, activeSince, durationMs, onOpen }: { name: string; label: string; bot?: BotIdentity; motion?: BotMotion; active: boolean; waiting?: boolean; started: number; activeSince?: number | null; durationMs: number; onOpen: () => void }) {
  const now = useRunningClock(active && activeSince !== null);
  const duration = executionDuration(started, durationMs, active, now, activeSince);
  const elapsed = formatExecutionDuration(duration);
  return <div className="my-2 flex min-w-0 items-center gap-2 pl-0.5 text-xs">
    <Button type="button" variant="ghost" size="sm" aria-label={`Abrir detalhes da execução de ${name}`} aria-description={`${label} · ${elapsed}`} onClick={onOpen} className="h-8 min-w-0 max-w-full cursor-pointer justify-start gap-2 rounded-full px-2 text-xs text-muted-foreground hover:text-foreground">
      {bot && <span className="relative grid size-7 shrink-0 place-items-center">{active && !waiting && <BotPresence placement="chat" />}<BotAvatar appearance={bot.appearance} size="small" motion={active && !waiting ? motion ?? "thinking" : "idle"} /></span>}
      <span className="min-w-0 shrink-0 max-w-24 truncate font-medium text-foreground/85">{name}</span>
      <Hint content={label} whenTruncated><span aria-live={active ? "polite" : undefined} className="min-w-0 truncate">{label}</span></Hint>
      <span aria-label="Tempo de trabalho" className="shrink-0 font-mono text-[10px] tabular-nums">{elapsed}</span>
      <ChevronRight aria-hidden="true" className="size-3 shrink-0 opacity-65" />
    </Button>
  </div>;
}

const taskLabels: Record<string, string> = {
  read: "Lendo arquivos…", search: "Procurando informações…", write: "Escrevendo…", edit: "Ajustando o conteúdo…",
  apply_patch: "Aplicando mudanças…", bash: "Executando um comando…", web_search: "Pesquisando na web…",
  bot_delegate: "Chamando o grupo…", bot_wait: "Aguardando os bots…", bot_message: "Enviando uma mensagem…",
  bot_group_history: "Consultando o histórico do grupo…",
  bot_react: "Reagindo à mensagem…",
  artifact_publish: "Salvando um artefato…", artifact_open: "Abrindo um artefato…", generate_image: "Criando uma imagem…",
};

function rootActivity(turn: AgentTurn, waiting: boolean, pending: string[]) {
  if (waiting) return "Aguardando sua resposta";
  const step = turn.steps[turn.steps.length - 1];
  if (step?.retry) return `Reconectando (${step.retry.attempt}/${step.retry.maxAttempts})`;
  const activeTool = step?.tools.find(tool => tool.status === "running" || tool.status === "pending");
  if (activeTool?.name === "bot_wait" && pending.length) {
    return pending.length === 1 ? `Aguardando ${pending[0]}` : `Aguardando ${pending.length} bots`;
  }
  const action = (activeTool && taskLabels[activeTool.name]) || reasoningPreview(step?.summary ?? "") || (step?.text ? "Escrevendo…" : "Pensando…");
  if (!pending.length) return action;
  return `${action} · ${pending.length} ${pending.length === 1 ? "resposta pendente" : "respostas pendentes"}`;
}

function workerExecution(message: BotGroupMessage, messages: readonly BotGroupMessage[]) {
  if (message.kind === "reply") return message.assignmentId ?? message.replyTo;
  if (message.kind !== "message") return undefined;
  const id = message.assignmentId ?? /^post:([^:]+):/.exec(message.id)?.[1];
  return messages.some(entry => entry.kind === "assignment" && entry.id === id && entry.recipient.id === message.sender.id) ? id : undefined;
}

export function BotConversationTurn({ turn, mode, bots, motions, onOpenDetails, onOpenArtifact, reactions, questioning, onRetry, retrying }: { turn: AgentTurn; mode: BotTranscriptMode; bots?: BotIdentity[]; motions?: BotMotions; onOpenDetails: (selection: ExecutionSelection) => void; onOpenArtifact?: (artifact: Artifact) => void; reactions?: ChatReactionController; questioning?: Questions; onRetry?: () => void; retrying?: boolean }) {
  const speaker = turn.botSpeaker ?? mode.fallback;
  const profile = bots?.find(bot => bot.id === speaker.id);
  const running = turn.status === "running";
  const publicMessages = turn.botMessages ?? [];
  const tools = turn.steps.flatMap(step => step.tools);
  const oldQuestions: BotGroupMessage[] = [];
  if (questioning) {
    for (const tool of tools.filter(item => item.name === "ask_user")) {
      const request = questionRequestSchema.safeParse(tool.args);
      const response = readQuestionResponse(tool.output);
      if (!request.success || !response || publicMessages.some(message => message.kind === "question" && !message.assignmentId && message.question?.toolId === tool.id)) continue;
      oldQuestions.push({ id: `question:${turn.id}:${tool.id}`, kind: "question", sender: speaker, recipient: speaker, content: "", createdAt: turn.createdAt + 1, afterStep: null,
        question: { turnId: turn.id, toolId: tool.id, questions: request.data.questions, response, closed: true } });
    }
    const pendingQuestion = questioning.pending;
    if (pendingQuestion?.turnId === turn.id && !publicMessages.some(message => message.kind === "question" && !message.assignmentId && message.question?.toolId === pendingQuestion.toolId)) {
      oldQuestions.push({ id: `question:${turn.id}:${pendingQuestion.toolId}`, kind: "question", sender: speaker, recipient: speaker, content: "", createdAt: turn.createdAt + turn.durationMs, afterStep: null, question: { ...pendingQuestion } });
    }
  }
  const messages = [...publicMessages, ...oldQuestions];
  const events = [
    ...messages.map(message => ({ time: message.createdAt, message })),
    ...(turn.auxiliaryMessages ?? []).map(queued => ({ time: queued.sentAt ?? turn.createdAt, queued })),
  ].sort((a, b) => a.time - b.time);
  const anchor = [...events].reverse().find(event => "message" in event && event.message.kind !== "question" && event.message.sender.id === speaker.id);
  const latestFromSpeaker = anchor && "message" in anchor ? anchor.message.id : undefined;
  const rootQuestionPending = questioning?.pending?.turnId === turn.id;
  const answered = new Set(messages.filter(message => message.kind === "reply").map(message => message.assignmentId ?? message.replyTo));
  const activeWorkers = running ? (mode.workers ?? []).filter(agent => agent.id !== "main" && agent.botId && agent.botId !== speaker.id && activeAgent(agent) && !answered.has(agent.id)) : [];
  const assignments = messages.filter(message => message.kind === "assignment" && message.sender.id === speaker.id && !answered.has(message.assignmentId ?? message.id));
  const pending = [...new Map(assignments.filter(message => {
    const worker = mode.workers?.find(agent => agent.id === message.id || agent.id === message.assignmentId);
    return !worker || activeAgent(worker);
  })
    .map(message => [message.recipient.id, message.recipient.name])).values()];
  const status = running ? rootActivity(turn, Boolean(mode.awaitingUser), pending) : undefined;
  const motion = motions?.get(speaker.id)?.motion ?? botMotionForTurn(turn);
  const waiting = Boolean(mode.awaitingUser || status?.startsWith("Aguardando"));
  const openRoot = () => onOpenDetails({ turnId: turn.id, name: speaker.name, botId: speaker.id });
  const text = turn.status === "completed" ? finalTurnResponse(turn).text.trim() : "";
  const userTarget = { turnId: turn.id, kind: "user", messageId: turn.id } as const;
  const response = text === turn.error?.message.trim() || isRepeatedReaction(text, reactions?.messages.get(reactionKey(userTarget)) ?? notReacted, speaker.id) ? "" : text;
  const userDetails = !running && !latestFromSpeaker && !response && turn.steps.some(step => step.tools.length || step.summary || step.coreActivities?.length);
  return <>
    <UserMessageBubble conversational {...reactionControls(reactions, userTarget, bots)} onOpenExecution={userDetails ? openRoot : undefined} message={{ id: turn.id, role: "user", content: turn.user, parts: turn.parts, timestamp: time(turn.createdAt) }} />
    {events.map(event => {
      if ("queued" in event) return <UserMessageBubble key={event.queued.id} conversational {...reactionControls(reactions, { turnId: turn.id, kind: "correction", messageId: event.queued.id }, bots)} message={{ id: event.queued.id, role: "user", content: event.queued.content, parts: event.queued.parts, timestamp: time(event.time) }} />;
      const message = event.message;
      if (message.kind === "question") {
        const question = questionMessageSchema.safeParse(message.question);
        if (!question.success || !questioning) return null;
        const pending = message.assignmentId ? mode.workers?.find(agent => agent.id === message.assignmentId)?.pendingQuestion : questioning.pending;
        const rootResponse = !message.assignmentId && tools.find(tool => tool.id === question.data.toolId && tool.name === "ask_user");
        const data = rootResponse && !question.data.response ? { ...question.data, response: readQuestionResponse(rootResponse.output) } : question.data;
        return <BotQuestionMessage key={message.id} name={message.sender.name} bot={bots?.find(bot => bot.id === message.sender.id)} data={data} pending={pending}
          {...reactionControls(publicMessages.includes(message) ? reactions : undefined, { turnId: turn.id, kind: "group", messageId: message.id }, bots)}
          conversationId={questioning.conversationId} agentId={message.assignmentId} chat={questioning.chat} drafts={questioning.drafts} running={running} />;
      }
      const agentId = workerExecution(message, messages);
      const inlineActivity = running && !rootQuestionPending && message.id === latestFromSpeaker;
      return <BotBubble key={message.id} speaker={message.sender} recipient={message.recipient} content={message.content} when={event.time} bots={bots} adminId={mode.adminId}
        onOpen={agentId ? () => onOpenDetails({ turnId: turn.id, agentId, name: message.sender.name, botId: message.sender.id }) : openRoot}
        {...reactionControls(reactions, { turnId: turn.id, kind: "group", messageId: message.id }, bots)}
        activity={inlineActivity && status ? { label: status, turn, waiting } : undefined} motion={inlineActivity && !waiting ? motion : undefined} />;
    })}
    {activeWorkers.filter(agent => !agent.pendingQuestion || !publicMessages.some(message => message.kind === "question" && message.assignmentId === agent.id && message.question?.toolId === agent.pendingQuestion?.toolId)).map(agent => {
      const botId = agent.botId;
      if (!botId) return null;
      const worker = bots?.find(bot => bot.id === botId);
      const assignment = [...(turn.botMessages ?? [])].reverse().find(message => message.kind === "assignment" && message.recipient.id === botId);
      const name = worker?.name ?? assignment?.recipient.name ?? agent.identity?.name ?? agent.title;
      const label = agent.pendingQuestion ? "Aguardando sua resposta" : agent.status === "queued" ? "Na fila" : (agent.botTool && taskLabels[agent.botTool]) || reasoningPreview(agent.currentThought ?? "") || (agent.botReplying ? "Escrevendo…" : "Pensando…");
      return <ActivityLine key={agent.id} name={name} bot={worker} label={label} active={agent.status !== "queued"} waiting={Boolean(agent.pendingQuestion)} motion={motions?.get(botId)?.motion} started={agent.startedAt || agent.createdAt} activeSince={agent.activeSince} durationMs={agent.durationMs} onOpen={() => onOpenDetails({ turnId: turn.id, agentId: agent.id, name, botId })} />;
    })}
    {status && !rootQuestionPending && !latestFromSpeaker && <ActivityLine name={speaker.name} label={status} bot={profile} motion={motion} active waiting={waiting} started={turn.createdAt} activeSince={turn.activeSince} durationMs={turn.durationMs} onOpen={openRoot} />}
    {response && <BotBubble speaker={speaker} content={response} when={Math.max(turn.createdAt + turn.durationMs, events[events.length - 1]?.time ?? 0)} bots={bots} adminId={mode.adminId} onOpen={openRoot} {...reactionControls(reactions, { turnId: turn.id, kind: "response", messageId: turn.id }, bots)} />}
    <div className="ml-10 flex min-w-0 flex-col gap-2">
      {onOpenArtifact && tools.map(tool => { const artifact = artifactReceipt(tool); return artifact ? <ArtifactReceiptCard key={tool.id} artifact={artifact} onOpen={onOpenArtifact} /> : null; })}
      {tools.filter(tool => tool.status === "completed" && (tool.name === "generate_image" || tool.name === "image_process")).map(tool => <GeneratedImageCard key={tool.id} tool={tool} />)}
      {turn.error && <div role="alert" className="max-w-lg rounded-xl border border-destructive/25 p-3 text-xs text-destructive">{turn.error.message}{onRetry && <Button type="button" variant="outline" size="sm" className="mt-2 flex cursor-pointer" disabled={retrying} onClick={onRetry}><RotateCcw aria-hidden="true" />{retrying ? "Retomando…" : "Tentar novamente"}</Button>}</div>}
    </div>
  </>;
}
