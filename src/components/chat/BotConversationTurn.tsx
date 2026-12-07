import { ChevronRight, FileText, ImageIcon, RotateCcw } from "lucide-react";
import type { ReactNode } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Hint } from "@/components/ui/hint";
import { BotAvatar, type BotMotion } from "@/components/bots/BotAvatar";
import { botColors } from "@/components/bots/bot-colors";
import { BotPresence } from "@/components/bots/BotPresence";
import type { BotIdentity } from "@/components/bots/types";
import { ArtifactReceiptCard } from "@/components/artifacts/ArtifactReceiptCard";
import { artifactReceipt, type Artifact } from "@/core/artifacts";
import { finalTurnResponse, type AgentTurn } from "@/core/chat";
import { isRepeatedReaction, reactionKey, type ReactionEmoji, type ReactionTarget } from "@/core/chat-reactions";
import type { MessageReceiptLookup } from "@/core/chat-message-receipts";
import { readGeneratedImages } from "@/core/image-generation";
import { questionMessageSchema, questionRequestSchema, readQuestionResponse, type PendingQuestion, type QuestionDraft } from "@/core/questions";
import type { BotGroupMessage } from "@/generated/ipc";
import { activeAgent, type WorkflowAgent } from "@/core/workflow";
import type { GroupWelcome } from "@/core/bots";
import { botMotionForTurn, type BotMotions } from "@/hooks/use-bot-motions";
import type { ChatReactionController } from "@/hooks/use-chat-reactions";
import type { ChatController } from "@/hooks/use-chat";
import { executionDuration, formatExecutionDuration, useRunningClock } from "@/hooks/use-running-clock";
import { GeneratedImageCard } from "./GeneratedImageCard";
import { LazyChatMarkdown } from "./LazyChatMarkdown";
import { reasoningPreview } from "./reasoning-preview";
import { UserMessageBubble } from "./UserMessageBubble";
import { MessageReactions, ReactionPicker } from "./MessageReactions";
import { MessageReceipt } from "./MessageReceipt";
import { BotQuestionMessage } from "./BotQuestionMessage";
import { SubagentActivity } from "./SubagentActivity";
import type { ToolCallItem } from "./types";

type Speaker = Pick<BotIdentity, "id" | "name">;
export type BotTranscriptMode = { fallback: BotIdentity; adminId?: string; group?: boolean; workers?: WorkflowAgent[]; awaitingUser?: boolean; presentation?: "dock"; welcome?: GroupWelcome | null };
export type ExecutionSelection = { turnId: string; name: string; botId: string; agentId?: string; subagent?: WorkflowAgent };
type Questions = { conversationId: string; pending?: PendingQuestion | null; chat: ChatController; drafts: Map<string, QuestionDraft> };

const time = (value: number) => new Date(value).toLocaleTimeString("pt-BR", { hour: "2-digit", minute: "2-digit" });
const notReacted = [] as const;

function reactionControls(controller: ChatReactionController | undefined, target: ReactionTarget, bots?: BotIdentity[], dock = false) {
  if (!controller) return {};
  const reactions = controller.messages.get(reactionKey(target)) ?? notReacted;
  const onChange = (emoji: ReactionEmoji, enabled: boolean) => controller.change(target, emoji, enabled);
  return {
    reactionPicker: dock ? undefined : <ReactionPicker reactions={reactions} onChange={onChange} />,
    reactions: <MessageReactions reactions={reactions} bots={bots} onChange={dock ? undefined : onChange} />,
  };
}

function InlineActivity({ label, turn, waiting, dock, subagents }: { label: string; turn: AgentTurn; waiting: boolean; dock: boolean; subagents?: ReactNode }) {
  const now = useRunningClock(!dock && turn.activeSince !== null);
  const duration = executionDuration(turn.createdAt, turn.durationMs, true, now, turn.activeSince);
  const status = <span role="status" className="truncate">{label}</span>;
  return <div className="mr-auto flex min-w-0 items-center gap-1.5 text-[11px] leading-4">
    {waiting ? <span aria-hidden="true" className="size-1.5 shrink-0 rounded-full bg-muted-foreground/60" /> : <BotPresence placement="inline" />}
    {dock ? status : <Hint content={label} whenTruncated>{status}</Hint>}
    {!dock && <span aria-label="Tempo de trabalho" className="shrink-0 font-mono text-[10px] tabular-nums">{formatExecutionDuration(duration)}</span>}
    {subagents}
  </div>;
}

function BotBubble({ speaker, recipient, content, quote, when, bots, adminId, onOpen, activity, motion, dock, group, reactionPicker, reactions, receipt }: {
  speaker: Speaker; recipient?: Speaker; content: string; when: number; bots?: BotIdentity[]; adminId?: string; onOpen?: () => void; dock: boolean; group: boolean;
  quote?: { name: string; text: string };
  activity?: { label: string; turn: AgentTurn; waiting: boolean; subagents?: ReactNode }; motion?: BotMotion;
  receipt?: ReactNode;
} & ReturnType<typeof reactionControls>) {
  const author = bots?.find(bot => bot.id === speaker.id);
  const addressed = recipient && bots?.find(bot => bot.id === recipient.id);
  const authorColor = group && author ? botColors(author.appearance.color).text : undefined;
  const mentionColors = group && addressed ? botColors(addressed.appearance.color) : undefined;
  return <article className={`${dock ? "my-2" : "my-3"} flex min-w-0 items-end gap-2`} aria-label={`Mensagem de ${speaker.name}`}>
    <span aria-hidden="true" className="mb-0.5 grid size-8 shrink-0 place-items-center">
      {author ? <BotAvatar appearance={author.appearance} size="small" motion={motion} /> : <span className="grid size-6 place-items-center rounded-full bg-secondary text-[10px] text-muted-foreground">{speaker.name.slice(0, 1)}</span>}
    </span>
    <div className="min-w-0 max-w-[min(88%,45rem)]">
      <div className="mb-1 flex min-w-0 items-center gap-2 px-2"><span className="truncate text-xs font-semibold text-foreground" style={{ color: authorColor }}>{speaker.name}</span>{adminId === speaker.id && <Badge variant="secondary" className="h-4 px-1.5 text-[9px]">Admin</Badge>}</div>
      <div className="group/message relative flex min-w-0 flex-col">
      <div className={`max-w-full border border-border/70 bg-card text-foreground ${dock ? "rounded-xl rounded-bl-sm px-3 py-1.5 text-xs leading-5" : "rounded-2xl rounded-bl-md px-3.5 py-2 text-[13px] leading-6"}`}>
        {quote && <blockquote aria-label={`Em resposta a ${quote.name}`} className="mb-1.5 min-w-0 rounded-r-md border-l-2 border-primary/55 bg-background/50 px-2 py-1 text-xs leading-4">
          <span className="block truncate font-medium">{quote.name}</span>
          <span className="block truncate text-muted-foreground">{quote.text}</span>
        </blockquote>}
        <div className="assistant-prose min-w-0 [overflow-wrap:anywhere] [&>[data-bot-mention]+p]:inline [&_p+p]:mt-2 [&_ul]:list-disc [&_ul]:pl-5 [&_ol]:list-decimal [&_ol]:pl-5 [&_pre]:my-2 [&_pre]:max-w-full [&_pre]:overflow-auto [&_pre]:rounded-lg [&_pre]:bg-background [&_pre]:p-2 [&_pre]:text-xs [&_table]:block [&_table]:overflow-x-auto">
          {recipient && <span data-bot-mention
            className="mr-1.5 inline-flex max-w-full items-center gap-1 rounded-full bg-primary/10 px-1.5 py-0.5 align-middle text-xs font-medium text-primary [&_.bot-avatar]:size-4"
            style={mentionColors && { color: mentionColors.text, backgroundColor: `color-mix(in srgb, ${mentionColors.fill} 10%, transparent)` }}>
            {addressed && <BotAvatar appearance={addressed.appearance} size="small" />}
            <span className="min-w-0 truncate">@{recipient.name}</span>
          </span>}
          <LazyChatMarkdown content={content} interactive={!dock} />
        </div>
        <div className="mt-1 flex min-w-0 items-center justify-end gap-2 text-muted-foreground">
          {activity && <InlineActivity {...activity} dock={dock} />}
          {onOpen ? <Hint content="Abrir detalhes da execução"><Button type="button" variant="ghost" size="sm" onClick={onOpen} className="group/time h-5 shrink-0 cursor-pointer gap-0.5 px-1 font-mono text-[10px] tabular-nums text-muted-foreground" aria-label={`Abrir detalhes da resposta de ${speaker.name}`}><time>{time(when)}</time><ChevronRight aria-hidden="true" className="size-3 opacity-35 group-hover/time:opacity-100 group-focus-visible/time:opacity-100" /></Button></Hint>
            : <time className="shrink-0 font-mono text-[10px] tabular-nums">{time(when)}</time>}
          {receipt}
        </div>
      </div>
      {reactionPicker}
      {reactions}
      </div>
    </div>
  </article>;
}

function ActivityLine({ name, label, bot, motion, active, waiting = false, started, activeSince, durationMs, onOpen, subagents, group }: { name: string; label: string; bot?: BotIdentity; motion?: BotMotion; active: boolean; waiting?: boolean; started: number; activeSince?: number | null; durationMs: number; onOpen?: () => void; subagents?: ReactNode; group: boolean }) {
  const now = useRunningClock(Boolean(onOpen) && active && activeSince !== null);
  const duration = executionDuration(started, durationMs, active, now, activeSince);
  const elapsed = formatExecutionDuration(duration);
  const identity = <>
    {bot && <span className="relative grid size-7 shrink-0 place-items-center">{active && !waiting && <BotPresence placement="chat" />}<BotAvatar appearance={bot.appearance} size="small" motion={active ? waiting ? "waiting" : motion ?? "thinking" : "idle"} /></span>}
    <span className="min-w-0 shrink-0 max-w-24 truncate font-medium text-foreground/85" style={{ color: group && bot ? botColors(bot.appearance.color).text : undefined }}>{name}</span>
  </>;
  if (!onOpen) return <p role="status" className="my-2 flex min-w-0 items-center gap-2 text-xs text-muted-foreground">
    {identity}<span className="min-w-0 truncate">{label}</span>
  </p>;
  return <div className="my-2 flex min-w-0 items-center gap-2 pl-0.5 text-xs">
    <Button type="button" variant="ghost" size="sm" aria-label={`Abrir detalhes da execução de ${name}`} aria-description={`${label} · ${elapsed}`} onClick={onOpen} className="h-8 min-w-0 max-w-full cursor-pointer justify-start gap-2 rounded-full px-2 text-xs text-muted-foreground hover:text-foreground">
      {identity}
      <Hint content={label} whenTruncated><span aria-live={active ? "polite" : undefined} className="min-w-0 truncate">{label}</span></Hint>
      <span aria-label="Tempo de trabalho" className="shrink-0 font-mono text-[10px] tabular-nums">{elapsed}</span>
      <ChevronRight aria-hidden="true" className="size-3 shrink-0 opacity-65" />
    </Button>
    {subagents}
  </div>;
}

const taskLabels: Record<string, string> = {
  read: "Lendo arquivos…", search: "Procurando informações…", write: "Escrevendo…", edit: "Ajustando o conteúdo…",
  apply_patch: "Aplicando mudanças…", bash: "Executando um comando…", web_search: "Pesquisando na web…",
  update_tasks: "Atualizando o plano…", bot_delegate: "Chamando o grupo…", bot_wait: "Aguardando os bots…", bot_message: "Enviando uma mensagem…",
  bot_group_history: "Consultando o histórico do grupo…",
  bot_catalog: "Consultando os bots…", bot_edit: "Atualizando o bot…", bot_delete: "Excluindo o bot…",
  bot_create_section: "Criando a seção…", bot_move_in_sidebar: "Organizando a barra lateral…",
  bot_add_group_member: "Adicionando um bot ao grupo…", bot_remove_group_member: "Removendo um bot do grupo…",
  bot_react: "Reagindo à mensagem…",
  artifact_publish: "Salvando um artefato…", artifact_open: "Abrindo um artefato…", artifact_list_images: "Buscando imagens da conversa…", generate_image: "Criando uma imagem…",
};

function rootActivity(turn: AgentTurn, waiting: boolean, pending: string[], dock: boolean) {
  if (waiting) return "Aguardando sua resposta";
  const step = turn.steps[turn.steps.length - 1];
  if (step?.retry) return `Reconectando (${step.retry.attempt}/${step.retry.maxAttempts})`;
  const activeTool = step?.tools.find(tool => tool.status === "running" || tool.status === "pending");
  if (activeTool?.name === "bot_wait" && pending.length) {
    return pending.length === 1 ? `Aguardando ${pending[0]}` : `Aguardando ${pending.length} bots`;
  }
  const action = (activeTool && taskLabels[activeTool.name]) || (!dock && reasoningPreview(step?.summary ?? "")) || (step?.text ? "Escrevendo…" : "Pensando…");
  if (!pending.length) return action;
  return `${action} · ${pending.length} ${pending.length === 1 ? "resposta pendente" : "respostas pendentes"}`;
}

function workerExecution(message: BotGroupMessage, messages: readonly BotGroupMessage[]) {
  if (message.kind === "reply") return message.assignmentId ?? message.replyTo;
  const caller = /^post:([^:]+):/.exec(message.id)?.[1];
  const id = message.kind === "message" ? message.assignmentId ?? caller : caller;
  return id && id !== "main" && (caller === id || messages.some(entry => entry.kind === "assignment" && (entry.assignmentId ?? entry.id) === id && entry.recipient.id === message.sender.id)) ? id : undefined;
}

function DockDeliveries({ tools }: { tools: ToolCallItem[] }) {
  const deliveries = tools.flatMap(tool => {
    const artifact = artifactReceipt(tool);
    if (artifact) return [{ id: tool.id, icon: FileText, label: artifact.title }];
    if (tool.status !== "completed" || (tool.name !== "generate_image" && tool.name !== "image_process")) return [];
    return (readGeneratedImages(tool.output)?.images ?? []).map(image => ({ id: `${tool.id}:${image.id}`, icon: ImageIcon, label: image.name }));
  });
  if (!deliveries.length) return null;
  return <div role="group" aria-label="Entregas da mensagem" className="ml-10 flex min-w-0 flex-wrap gap-1 pb-1">
    {deliveries.map(({ id, icon: Icon, label }) => <Badge key={id} variant="outline" title={label} className="max-w-full gap-1.5 text-muted-foreground">
      <Icon aria-hidden="true" className="shrink-0" /><span className="truncate">{label}</span>
    </Badge>)}
  </div>;
}

export function BotConversationTurn({ turn, mode, bots, motions, onOpenDetails, onOpenArtifact, reactions, receiptFor, questioning, onRetry, retrying }: { turn: AgentTurn; mode: BotTranscriptMode; bots?: BotIdentity[]; motions?: BotMotions; onOpenDetails?: (selection: ExecutionSelection) => void; onOpenArtifact?: (artifact: Artifact) => void; reactions?: ChatReactionController; receiptFor?: MessageReceiptLookup; questioning?: Questions; onRetry?: () => void; retrying?: boolean }) {
  const dock = mode.presentation === "dock";
  const group = mode.group ?? Boolean(mode.adminId);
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
    ...messages.map(message => ({ id: message.id, time: message.createdAt, message })),
    ...(turn.auxiliaryMessages ?? []).map(queued => ({ id: queued.id, time: queued.sentAt ?? turn.createdAt, queued })),
  ].sort((a, b) => a.time - b.time || Number("message" in a) - Number("message" in b));
  const byMessageId = new Map(events.map(event => [event.id, event]));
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
  const status = running ? rootActivity(turn, Boolean(mode.awaitingUser), pending, dock) : undefined;
  const motion = motions?.get(speaker.id)?.motion ?? botMotionForTurn(turn);
  const waiting = Boolean(mode.awaitingUser || status?.startsWith("Aguardando"));
  const openRoot = onOpenDetails && (() => onOpenDetails({ turnId: turn.id, name: speaker.name, botId: speaker.id }));
  const subagents = (parentId: string, botId: string) => !dock && onOpenDetails && <SubagentActivity
    workers={(mode.workers ?? []).filter(agent => agent.parentId === parentId && agent.managedTask !== undefined)}
    onSelect={agent => onOpenDetails({ turnId: turn.id, name: agent.title, botId, agentId: agent.id, subagent: agent })} />;
  const text = turn.status === "completed" ? finalTurnResponse(turn).text.trim() : "";
  const userTarget = { turnId: turn.id, kind: "user", messageId: turn.id } as const;
  const responseTarget = { turnId: turn.id, kind: "response", messageId: turn.id } as const;
  const receipt = (target: ReactionTarget, observe = false) => {
    const data = receiptFor?.(target);
    return data && <MessageReceipt receipt={data} bots={bots} observe={observe} />;
  };
  const response = text === turn.error?.message.trim() || isRepeatedReaction(text, reactions?.messages.get(reactionKey(userTarget)) ?? notReacted, speaker.id) ? "" : text;
  const userDetails = !running && !latestFromSpeaker && !response && turn.steps.some(step => step.tools.length || step.summary || step.coreActivities?.length);
  return <>
    <UserMessageBubble conversational dock={dock} {...reactionControls(reactions, userTarget, bots, dock)} receipt={receipt(userTarget)} onOpenExecution={userDetails ? openRoot : undefined} message={{ id: turn.id, role: "user", content: turn.user, parts: turn.parts, timestamp: time(turn.createdAt) }} />
    {events.map((event, index) => {
      if ("queued" in event) {
        const target = { turnId: turn.id, kind: "correction", messageId: event.queued.id } as const;
        return <UserMessageBubble key={event.queued.id} conversational dock={dock} {...reactionControls(reactions, target, bots, dock)} receipt={receipt(target)} message={{ id: event.queued.id, role: "user", content: event.queued.content, parts: event.queued.parts, timestamp: time(event.time) }} />;
      }
      const message = event.message;
      const target = { turnId: turn.id, kind: "group", messageId: message.id } as const;
      if (message.kind === "question") {
        const question = questionMessageSchema.safeParse(message.question);
        if (!question.success || !questioning) return null;
        const pending = message.assignmentId ? mode.workers?.find(agent => agent.id === message.assignmentId)?.pendingQuestion : questioning.pending;
        const rootResponse = !message.assignmentId && tools.find(tool => tool.id === question.data.toolId && tool.name === "ask_user");
        const data = rootResponse && !question.data.response ? { ...question.data, response: readQuestionResponse(rootResponse.output) } : question.data;
        const bot = bots?.find(bot => bot.id === message.sender.id);
        return <BotQuestionMessage key={message.id} name={message.sender.name} bot={bot} nameColor={group && bot ? botColors(bot.appearance.color).text : undefined} data={data} pending={pending} dock={dock}
          {...reactionControls(publicMessages.includes(message) ? reactions : undefined, target, bots, dock)}
          receipt={publicMessages.includes(message) ? receipt(target, true) : undefined}
          conversationId={questioning.conversationId} agentId={message.assignmentId} chat={questioning.chat} drafts={questioning.drafts} running={running} />;
      }
      const agentId = onOpenDetails && workerExecution(message, messages);
      const inlineActivity = running && !rootQuestionPending && message.id === latestFromSpeaker;
      const source = message.kind === "reply" && message.replyTo && events[index - 1]?.id !== message.replyTo ? byMessageId.get(message.replyTo) : undefined;
      const quote = source && ("queued" in source ? { name: "Você", text: source.queued.content } : { name: source.message.sender.name, text: source.message.content });
      return <BotBubble key={message.id} dock={dock} group={group} speaker={message.sender} recipient={message.recipient.id === "human" && message.recipient.name === "Você" ? undefined : message.recipient} content={message.content}
        quote={quote && { ...quote, text: quote.text.trim().slice(0, 200) }} when={event.time} bots={bots} adminId={mode.adminId}
        onOpen={onOpenDetails && agentId ? () => onOpenDetails({ turnId: turn.id, agentId, name: message.sender.name, botId: message.sender.id }) : openRoot}
        {...reactionControls(reactions, target, bots, dock)} receipt={receipt(target, true)}
        activity={inlineActivity && status ? { label: status, turn, waiting, subagents: subagents("main", speaker.id) } : undefined} motion={inlineActivity ? waiting ? "waiting" : motion : undefined} />;
    })}
    {activeWorkers.filter(agent => !agent.pendingQuestion || !publicMessages.some(message => message.kind === "question" && message.assignmentId === agent.id && message.question?.toolId === agent.pendingQuestion?.toolId)).map(agent => {
      const botId = agent.botId;
      if (!botId) return null;
      const worker = bots?.find(bot => bot.id === botId);
      const assignment = [...(turn.botMessages ?? [])].reverse().find(message => message.kind === "assignment" && message.recipient.id === botId);
      const name = worker?.name ?? assignment?.recipient.name ?? agent.identity?.name ?? agent.title;
      const label = agent.pendingQuestion ? "Aguardando sua resposta" : agent.status === "queued" ? "Na fila" : (agent.botTool && taskLabels[agent.botTool]) || (!dock && reasoningPreview(agent.currentThought ?? "")) || (agent.botReplying ? "Escrevendo…" : "Pensando…");
      return <ActivityLine key={agent.id} group={group} name={name} bot={worker} label={label} active={agent.status !== "queued"} waiting={Boolean(agent.pendingQuestion)} motion={motions?.get(botId)?.motion} started={agent.startedAt || agent.createdAt} activeSince={agent.activeSince} durationMs={agent.durationMs} onOpen={onOpenDetails && (() => onOpenDetails({ turnId: turn.id, agentId: agent.id, name, botId }))} subagents={subagents(agent.id, botId)} />;
    })}
    {status && !rootQuestionPending && !latestFromSpeaker && <ActivityLine group={group} name={speaker.name} label={status} bot={profile} motion={motion} active waiting={waiting} started={turn.createdAt} activeSince={turn.activeSince} durationMs={turn.durationMs} onOpen={openRoot} subagents={subagents("main", speaker.id)} />}
    {response && <BotBubble dock={dock} group={group} speaker={speaker} content={response} when={Math.max(turn.createdAt + turn.durationMs, events[events.length - 1]?.time ?? 0)} bots={bots} adminId={mode.adminId} onOpen={openRoot} {...reactionControls(reactions, responseTarget, bots, dock)} receipt={receipt(responseTarget, true)} />}
    {dock && <DockDeliveries tools={tools} />}
    <div className="ml-10 flex min-w-0 flex-col gap-2">
      {!dock && onOpenArtifact && tools.map(tool => { const artifact = artifactReceipt(tool); return artifact ? <ArtifactReceiptCard key={tool.id} artifact={artifact} onOpen={onOpenArtifact} /> : null; })}
      {!dock && tools.filter(tool => tool.status === "completed" && (tool.name === "generate_image" || tool.name === "image_process")).map(tool => <GeneratedImageCard key={tool.id} tool={tool} />)}
      {turn.error && <div role="alert" className="max-w-lg rounded-xl border border-destructive/25 p-3 text-xs text-destructive">{turn.error.message}{onRetry && <Button type="button" variant="outline" size="sm" className="mt-2 flex cursor-pointer" disabled={retrying} onClick={onRetry}><RotateCcw aria-hidden="true" />{retrying ? "Retomando…" : "Tentar novamente"}</Button>}</div>}
    </div>
  </>;
}

export function GroupWelcomeMessage({ welcome, bots, dock }: { welcome: GroupWelcome; bots?: BotIdentity[]; dock: boolean }) {
  const recipient = welcome.recipientName && welcome.recipientName !== "Você" ? { id: "human", name: welcome.recipientName } : undefined;
  return <BotBubble group speaker={{ id: welcome.botId, name: welcome.botName }} adminId={welcome.botId} recipient={recipient}
    content="Boas-vindas ao grupo! A pasta raiz já está definida. Quer que eu ajude a configurar os repositórios Git, registrar o conhecimento do projeto ou preparar o aprendizado deste grupo? Você também pode ajustar cada item em **Opções do grupo**."
    when={welcome.createdAt} bots={bots} dock={dock} />;
}
