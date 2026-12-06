import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { toast } from "sonner";
import { historyPageSchema, queuedMessageSchema, readChat, type AgentTurn, type ApprovalDecision, type ChatDraft, type MessagePart, type ChatSnapshot, type TurnOptions } from "@/core/chat";
import { hasValidHistoryWindow, historyWindow, mergeChat, mergeHistory, replacesChatHistory, type HistoryDirection } from "@/core/chat-history";
import { libraryError } from "@/core/library";
import type { PendingQuestion, QuestionResponse } from "@/core/questions";
import { onDesktopResume } from "@/core/desktop-resume";
import type { McpAuthoringValues, PendingAuthoring } from "@/core/authoring";
import { agentEventBatchSchema, applyAgentEventBatch, chatSubscriptionSchema, type AgentEventBatch } from "@/core/agent-events";
import { createAgentEventQueue } from "@/core/agent-event-queue";
import { getChatSnapshot, subscribeChatSnapshot, updateChatSnapshot } from "@/core/chat-store";
import { IPC_PROTOCOL_VERSION } from "@/generated/ipc";
import { executorOf, type ExecutionChoice } from "@/core/executors";

function eventConversationId(payload: unknown): string | null {
  if (typeof payload === "string") return payload;
  if (!payload || typeof payload !== "object") return null;
  const id = Reflect.get(payload, "conversationId");
  return typeof id === "string" ? id : null;
}

function matchesPendingTurn(observed: AgentTurn | undefined, pending: AgentTurn): boolean {
  return Boolean(observed
    && observed.user === pending.user
    && executorOf(observed.options) === executorOf(pending.options)
    && observed.options.account === pending.options.account
    && observed.options.model === pending.options.model
    && observed.createdAt >= pending.createdAt - 5_000);
}

function observesPendingTurn(snapshot: ChatSnapshot, pending: AgentTurn): boolean {
  return matchesPendingTurn(snapshot.turns[snapshot.turns.length - 1], pending);
}

export function useChat(conversationId: string | null) {
  const [error, setError] = useState<{ id: string; message: string } | null>(null);
  const [pendingId, setPendingId] = useState<string | null>(null);
  const [pendingTurn, setPendingTurn] = useState<{ conversationId: string; turn: AgentTurn } | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [historyPending, setHistoryPending] = useState<string | null>(null);
  const [historyError, setHistoryError] = useState<{ id: string; message: string } | null>(null);
  const historyRequest = useRef(0);
  const historyLock = useRef<string | null>(null);
  const generation = useRef(0);
  const sending = useRef(false);
  const modelNotices = useRef(new Set<string>());
  const compactLocks = useRef(new Set<string>());
  const retryLocks = useRef(new Set<string>());
  const [compactingIds, setCompactingIds] = useState<ReadonlySet<string>>(() => new Set());
  const [retryingTurns, setRetryingTurns] = useState<ReadonlySet<string>>(() => new Set());
  const subscribeStore = useCallback((listener: () => void) => subscribeChatSnapshot(conversationId, listener), [conversationId]);
  const readStore = useCallback(() => getChatSnapshot(conversationId), [conversationId]);
  const snapshot = useSyncExternalStore(subscribeStore, readStore, () => null);

  const invalidateHistoryRequests = useCallback((id: string) => {
    if (historyLock.current === id) {
      historyRequest.current += 1;
      historyLock.current = null;
    }
    setHistoryPending(current => current === id ? null : current);
    setHistoryError(current => current?.id === id ? null : current);
    setPendingTurn(current => current?.conversationId === id ? null : current);
  }, []);

  const reportModelError = useCallback((next: ChatSnapshot) => {
    const last = next.turns[next.turns.length - 1];
    if (last?.error && /^(account_|provider_|credential_|invalid_model|invalid_reasoning)/.test(last.error.code) && !modelNotices.current.has(last.id)) {
      modelNotices.current.add(last.id);
      const title = last.error.code === "provider_request"
        ? "O provedor recusou a solicitação"
        : last.error.code === "invalid_reasoning"
          ? "O nível de raciocínio não é aceito pelo modelo"
          : "O modelo da conversa está indisponível";
      toast.error(title, { id: `chat-model:${last.id}`, description: last.error.message });
    }
  }, []);
  const accept = useCallback((value: unknown, id: string) => {
    const next = readChat(value, id);
    const before = getChatSnapshot(id);
    const merged = updateChatSnapshot(id, current => mergeChat(current, next));
    if (replacesChatHistory(before, merged)) invalidateHistoryRequests(id);
    reportModelError(next);
    setError(current => current?.id === id ? null : current);
    setPendingTurn(current => current?.conversationId === id && observesPendingTurn(next, current.turn) ? null : current);
  }, [invalidateHistoryRequests, reportModelError]);

  useEffect(() => {
    const request = ++generation.current;
    if (!conversationId) return;
    const dispose: Array<() => void> = [];
    let stopResume: (() => void) | undefined;
    let active = true;
    let hasSnapshot = getChatSnapshot(conversationId) !== null;
    let refreshing = false;
    let refreshAgain = false;
    let needsSnapshot = false;
    let recoveryGeneration = 0;
    let resyncTimer: ReturnType<typeof setTimeout> | undefined;
    const applyBatch = (batch: AgentEventBatch) => {
      let needsResync = false;
      const before = getChatSnapshot(conversationId);
      const streaming = batch.events.every(event => event.type === "turnTimingUpdated" || (event.type === "itemDelta"
        && event.textReplace === undefined && event.summaryReplace === undefined && event.retry === null));
      const merged = updateChatSnapshot(conversationId, current => {
        const applied = applyAgentEventBatch(current, batch);
        needsResync = applied.needsResync;
        if (applied.snapshot) {
          hasSnapshot = true;
          reportModelError(applied.snapshot);
        }
        return applied.snapshot;
      }, streaming ? "frame" : "immediate");
      if (replacesChatHistory(before, merged)) invalidateHistoryRequests(conversationId);
      if (!needsResync) {
        const started = batch.events.find(item => item.type === "turnStarted");
        if (started?.type === "turnStarted") setPendingTurn(current => current?.conversationId === conversationId && matchesPendingTurn(started.turn, current.turn) ? null : current);
      }
      return !needsResync;
    };
    const queue = createAgentEventQueue(applyBatch, fresh => {
      if (fresh) { needsSnapshot = true; recoveryGeneration += 1; }
      scheduleResync();
    }, !hasSnapshot);
    const acceptSubscription = (value: unknown) => {
      const subscription = chatSubscriptionSchema.safeParse(value);
      if (!subscription.success) {
        if (eventConversationId(value) === null) throw new Error("Não foi possível interpretar as atualizações da conversa.");
        accept(value, conversationId);
        hasSnapshot = true;
        queue.resume();
        return;
      }
      if (subscription.data.protocolVersion > IPC_PROTOCOL_VERSION) {
        throw new Error("A conversa usa uma versão de protocolo mais recente.");
      }
      if (subscription.data.snapshot !== null) accept(subscription.data.snapshot, conversationId);
      // Validate the cheap revision chain before scheduling replay so a broken
      // subscription still gets exactly one full-snapshot recovery attempt.
      let revision = getChatSnapshot(conversationId)?.revision;
      for (const batch of subscription.data.batches) {
        if (batch.conversationId !== conversationId || batch.protocolVersion > IPC_PROTOCOL_VERSION
          || revision === undefined || (batch.revision > revision && batch.baseRevision !== revision)) {
          throw new Error("Não foi possível recuperar a sequência de atualizações desta conversa.");
        }
        revision = Math.max(revision, batch.revision);
      }
      hasSnapshot = getChatSnapshot(conversationId) !== null;
      queue.resume(subscription.data.batches);
    };
    const refresh = async () => {
      if (!active) return;
      if (refreshing) { refreshAgain = true; return; }
      refreshing = true;
      try {
        let recovering = recoveryGeneration;
        const cached = getChatSnapshot(conversationId);
        // Replaying an already-current cursor cannot repair an invalid page.
        const cursor = !needsSnapshot && cached && hasValidHistoryWindow(cached) ? cached.revision : undefined;
        const value = await invoke<unknown>("subscribe_chat", { conversationId, ...(cursor === undefined ? {} : { cursor }) });
        if (!active) return;
        try {
          acceptSubscription(value);
        } catch (cause) {
          // Replaying an unreadable batch again cannot recover the stream.
          needsSnapshot = true;
          if (cursor === undefined) throw cause;
          recovering = recoveryGeneration;
          const fresh = await invoke<unknown>("subscribe_chat", { conversationId });
          if (!active) return;
          acceptSubscription(fresh);
        }
        needsSnapshot = recovering !== recoveryGeneration;
        if (needsSnapshot) refreshAgain = true;
        setError(current => current?.id === conversationId ? null : current);
      } catch (cause) {
        if (active && (!hasSnapshot || needsSnapshot)) setError({ id: conversationId, message: libraryError(cause, "Não foi possível sincronizar esta conversa.") });
      } finally {
        refreshing = false;
        if (refreshAgain && active) { refreshAgain = false; void refresh(); }
      }
    };
    const scheduleResync = () => {
      if (resyncTimer || !active) return;
      resyncTimer = setTimeout(() => {
        resyncTimer = undefined;
        if (active) void refresh();
      }, 100);
    };
    // Subscribe before loading so an update cannot fall between snapshot and listener.
    const events = listen<unknown>("agent:event", event => {
      if (!active) return;
      const eventConversation = eventConversationId(event.payload);
      if (eventConversation !== conversationId) return;
      const parsed = agentEventBatchSchema.safeParse(event.payload);
      if (!parsed.success) { needsSnapshot = true; recoveryGeneration += 1; scheduleResync(); return; }
      queue.enqueue(parsed.data);
      if (!getChatSnapshot(conversationId)) scheduleResync();
    });
    const workflowEvents = listen<unknown>("workflow:changed", event => {
      if (active && eventConversationId(event.payload) === conversationId) scheduleResync();
    });
    // Durable library invalidations are a coarse fallback for a dropped or
    // throttled streaming event. They are emitted at turn start and finish,
    // independently of the selected provider protocol.
    const libraryEvents = listen<unknown>("library:changed", event => {
      if (!active) return;
      const changedConversation = eventConversationId(event.payload);
      if (changedConversation === null || changedConversation === conversationId) scheduleResync();
    });
    void Promise.all([events, workflowEvents, libraryEvents]).then(unlisteners => {
      if (!active) { unlisteners.forEach(unlisten => unlisten()); return; }
      dispose.push(...unlisteners);
      stopResume = onDesktopResume(() => { void refresh(); });
      return refresh();
    }).catch((cause: unknown) => {
      if (active) setError({ id: conversationId, message: libraryError(cause, "Não foi possível abrir o histórico desta conversa.") });
    });
    return () => { active = false; queue.dispose(); if (resyncTimer) clearTimeout(resyncTimer); dispose.forEach(unlisten => unlisten()); stopResume?.(); if (generation.current === request) generation.current += 1; };
  }, [conversationId, attempt, accept, invalidateHistoryRequests, reportModelError]);

  const acceptClearedHistory = (value: unknown) => {
    if (conversationId) accept(value, conversationId);
  };

  const loadHistory = async (direction: HistoryDirection): Promise<boolean> => {
    if (!conversationId || !snapshot || historyLock.current === conversationId) return false;
    const id = conversationId; const request = generation.current; const sequence = ++historyRequest.current;
    const window = historyWindow(snapshot);
    const cursor = typeof direction === "number" ? { around: direction } : direction === "older" ? { before: window.start } : direction === "newer" ? { after: window.start + snapshot.turns.length } : {};
    historyLock.current = id; setHistoryPending(id); setHistoryError(null);
    try {
      const page = historyPageSchema.parse(await invoke<unknown>("get_chat_history", { conversationId: id, ...cursor }));
      if (page.conversationId !== id) throw new Error("Mismatched history");
      if (generation.current !== request || sequence !== historyRequest.current) return false;
      updateChatSnapshot(id, current => current?.conversationId === id ? mergeHistory(current, page, direction) : current);
      return true;
    } catch (cause) {
      if (generation.current === request && sequence === historyRequest.current) setHistoryError({ id, message: libraryError(cause, "Não foi possível carregar este trecho.") });
      return false;
    } finally { if (sequence === historyRequest.current) { historyLock.current = null; setHistoryPending(null); } }
  };

  const send = async (content: string, options: TurnOptions, parts?: MessagePart[]): Promise<boolean> => {
    if (!conversationId || !snapshot || sending.current || compactLocks.current.has(conversationId) || snapshot.context?.compacting) return false;
    const id = conversationId; const request = generation.current;
    const optimisticId = `optimistic:${id}:${Date.now()}`;
    if (!snapshot.activeTurnId) {
      setPendingTurn({
        conversationId: id,
        turn: { id: optimisticId, createdAt: Date.now(), durationMs: 0, user: content, options, ...(parts?.length ? { parts } : {}), status: "running", tasks: [], steps: [], error: null },
      });
    }
    sending.current = true; setPendingId(id);
    try {
      const result = await invoke<unknown>("start_agent_turn", { conversationId: id, content, options, ...(parts?.length ? { parts } : {}) });
      if (generation.current === request) accept(result, id);
      return true;
    } catch (cause) {
      toast.error(libraryError(cause, "Não foi possível enviar a mensagem. Seu texto foi mantido."));
      return false;
    } finally {
      sending.current = false; setPendingId(null);
      setPendingTurn(current => current?.turn.id === optimisticId ? null : current);
    }
  };
  const stop = async () => {
    if (!snapshot?.activeTurnId) return;
    try { await invoke("cancel_agent_turn", { conversationId, turnId: snapshot.activeTurnId }); }
    catch (cause) { toast.error(libraryError(cause, "Não foi possível interromper a execução.")); }
  };
  const approve = async (decision: ApprovalDecision): Promise<boolean> => {
    if (!snapshot?.activeTurnId || !snapshot.pendingApproval) return false;
    try {
      await invoke("approve_agent_tool", { conversationId, turnId: snapshot.activeTurnId, toolId: snapshot.pendingApproval.tool.id, decision });
      return true;
    } catch (cause) { toast.error(libraryError(cause, "Não foi possível responder à autorização.")); return false; }
  };
  const removeQueued = async (messageId: string): Promise<ChatDraft | null> => {
    if (!conversationId) return null;
    const id = conversationId; const request = generation.current;
    try {
      const result = await invoke<{ message: unknown; snapshot: unknown }>("remove_queued_message", { conversationId: id, messageId });
      const message = queuedMessageSchema.parse(result.message);
      const next = readChat(result.snapshot, id);
      if (generation.current === request) accept(next, id);
      return { content: message.content, ...(message.parts?.length ? { parts: message.parts } : {}) };
    } catch (cause) { toast.error(libraryError(cause, "Não foi possível retirar a mensagem da fila.")); return null; }
  };
  const deleteQueued = async (messageId: string): Promise<boolean> => {
    if (!conversationId) return false;
    const id = conversationId; const request = generation.current;
    try {
      const result = await invoke<unknown>("delete_queued_message", { conversationId: id, messageId });
      if (generation.current === request) accept(result, id);
      toast.success("Mensagem removida da fila");
      return true;
    } catch (cause) { toast.error(libraryError(cause, "Não foi possível excluir a mensagem agendada.")); return false; }
  };
  const reorderQueued = async (messageIds: string[]): Promise<boolean> => {
    if (!conversationId) return false;
    const id = conversationId; const request = generation.current;
    try {
      const result = await invoke<unknown>("reorder_queued_messages", { conversationId: id, messageIds });
      if (generation.current === request) accept(result, id);
      return true;
    } catch (cause) { toast.error(libraryError(cause, "Não foi possível reordenar as mensagens.")); return false; }
  };
  const sendQueuedNow = async (messageId: string): Promise<boolean> => {
    if (!conversationId) return false;
    const id = conversationId; const request = generation.current;
    try {
      const result = await invoke<{ delivered: boolean; snapshot: unknown }>("send_queued_message_now", { conversationId: id, messageId });
      if (generation.current === request) accept(result.snapshot, id);
      if (result.delivered) toast.success("Mensagem adicionada à execução atual");
      else toast.info("A execução já estava finalizando. A mensagem seguirá normalmente na fila.");
      return result.delivered;
    } catch (cause) { toast.error(libraryError(cause, "Não foi possível enviar a orientação agora.")); return false; }
  };
  const answerQuestion = async (question: PendingQuestion, response: QuestionResponse): Promise<boolean> => {
    if (!conversationId || snapshot?.activeTurnId !== question.turnId || snapshot.pendingQuestion?.toolId !== question.toolId) return false;
    const id = conversationId; const request = generation.current;
    try {
      const result = await invoke<unknown>("answer_agent_question", { conversationId: id, turnId: question.turnId, toolId: question.toolId, response });
      if (generation.current === request) accept(result, id);
      return true;
    } catch (cause) { toast.error(libraryError(cause, "Não foi possível enviar as respostas. Tente novamente.")); return false; }
  };
  const pauseQuestion = async (question: PendingQuestion): Promise<boolean> => {
    if (!conversationId || snapshot?.activeTurnId !== question.turnId || snapshot.pendingQuestion?.toolId !== question.toolId) return false;
    const id = conversationId; const request = generation.current;
    try {
      const result = await invoke<unknown>("pause_agent_question", { conversationId: id, turnId: question.turnId, toolId: question.toolId });
      if (generation.current === request) accept(result, id);
      return true;
    } catch (cause) { toast.error(libraryError(cause, "Não foi possível pausar a resposta automática. Interaja novamente para tentar pausar.")); return false; }
  };
  const answerAuthoring = async (proposal: PendingAuthoring, approved: boolean, note: string | null, mcpValues?: McpAuthoringValues): Promise<boolean> => {
    if (!conversationId || snapshot?.activeTurnId !== proposal.turnId || snapshot.pendingAuthoring?.toolId !== proposal.toolId) return false;
    const id = conversationId; const request = generation.current;
    try {
      const result = await invoke<unknown>("answer_agent_authoring", { conversationId: id, decision: { turnId: proposal.turnId, toolId: proposal.toolId, approved, note, ...(mcpValues ? { mcpValues } : {}) } });
      if (generation.current === request) accept(result, id);
      if (approved && proposal.target.kind === "publication" && note?.trim()) {
        toast.info("Orientação enviada para revisão", { description: "O agente GitHub apresentará uma nova proposta antes de publicar." });
      } else {
        toast.success(approved ? proposal.target.kind === "publication" ? "Publicação processada" : proposal.target.kind === "mcp" ? "Aprovação do MCP enviada" : "Configuração aprovada e salva" : "Proposta recusada");
      }
      return true;
    } catch (cause) { toast.error(libraryError(cause, "Não foi possível responder à proposta.")); return false; }
  };
  const resumeQueue = async () => {
    if (!conversationId) return;
    const id = conversationId; const request = generation.current;
    try {
      const result = await invoke<unknown>("resume_agent_queue", { conversationId: id });
      if (generation.current === request) accept(result, id);
    } catch (cause) { toast.error(libraryError(cause, "Não foi possível continuar a fila.")); }
  };
  const resumeWorkflow = async (): Promise<boolean> => {
    if (!conversationId) return false;
    const id = conversationId; const request = generation.current;
    try {
      const result = await invoke<unknown>("resume_interrupted_workflow", { conversationId: id });
      if (generation.current === request) accept(result, id);
      toast.success("Fluxo retomado", { description: "O estado salvo será verificado antes de novas alterações." });
      return true;
    } catch (cause) {
      toast.error(libraryError(cause, "Não foi possível retomar o fluxo interrompido."));
      return false;
    }
  };
  const retryTurn = async (turnId: string, choice: ExecutionChoice): Promise<boolean> => {
    if (!conversationId || snapshot?.activeTurnId) return false;
    const id = conversationId; const request = generation.current; const key = `${id}:${turnId}`;
    if (retryLocks.current.has(key)) return false;
    retryLocks.current.add(key); setRetryingTurns(new Set(retryLocks.current));
    try {
      const result = await invoke<unknown>("retry_agent_turn", { conversationId: id, turnId, choice });
      if (generation.current === request) accept(result, id);
      toast.success("Execução retomada", { description: "O Jarvis continuará do último estado salvo sem repetir ações automaticamente." });
      return true;
    } catch (cause) {
      toast.error(libraryError(cause, "Não foi possível retomar esta execução."));
      return false;
    } finally {
      retryLocks.current.delete(key); setRetryingTurns(new Set(retryLocks.current));
    }
  };
  const compact = async (): Promise<boolean> => {
    if (!conversationId || !snapshot || snapshot.activeTurnId || snapshot.context?.compacting || compactLocks.current.has(conversationId) || sending.current) return false;
    const id = conversationId; const request = generation.current;
    compactLocks.current.add(id); setCompactingIds(new Set(compactLocks.current));
    try {
      const result = await invoke<unknown>("compact_agent_context", { conversationId: id });
      if (generation.current === request) accept(result, id);
      toast.success("Contexto compactado");
      return true;
    } catch (cause) { toast.error(libraryError(cause, "Não foi possível compactar o contexto.")); return false; }
    finally { compactLocks.current.delete(id); setCompactingIds(new Set(compactLocks.current)); }
  };
  return { snapshot, pendingTurn: pendingTurn?.conversationId === conversationId ? pendingTurn.turn : null, loadHistory, historyLoading: historyPending === conversationId && conversationId !== null, historyError: historyError?.id === conversationId ? historyError.message : null, error: error?.id === conversationId ? error.message : null, pending: pendingId === conversationId && conversationId !== null, compacting: (conversationId !== null && compactingIds.has(conversationId)) || snapshot?.context?.compacting === true, retryingTurnIds: new Set([...retryingTurns].filter(key => key.startsWith(`${conversationId}:`)).map(key => key.slice(`${conversationId}:`.length))), send, stop, approve, answerQuestion, pauseQuestion, answerAuthoring, removeQueued, deleteQueued, reorderQueued, sendQueuedNow, resumeQueue, resumeWorkflow, retryTurn, compact, acceptClearedHistory, retry: () => setAttempt(value => value + 1) };
}
export type ChatController = ReturnType<typeof useChat>;
