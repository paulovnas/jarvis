import { describe, expect, it } from "vitest";
import { emptyChat, savedTurn } from "@/test/chat-fixtures";
import { readChat, type ChatSnapshot } from "./chat";
import { mergeChat } from "./chat-history";
import { agentEventBatchSchema, applyAgentEventBatch } from "./agent-events";
import { IPC_PROTOCOL_VERSION } from "@/generated/ipc";

function history(start: number, total: number): ChatSnapshot {
  return { ...emptyChat(), revision: 4, history: { start, total }, turns: Array.from({ length: total - start }, (_, index) => ({ ...savedTurn(), id: `turn-${start + index}`, user: `Mensagem ${start + index}` })) };
}

function stateChanged(snapshot: ChatSnapshot) {
  return { type: "stateChanged", state: { ...readChat(snapshot, "c1"), pendingAuthoring: null } };
}

describe("agent event protocol", () => {
  it("replaces cleared history and starts the next bot turn at the beginning", () => {
    const previous = history(0, 2);
    const cleared = { ...emptyChat(), revision: 5, navigation: [], history: { start: 0, total: 0 } };
    const reset = agentEventBatchSchema.parse({
      conversationId: "c1", baseRevision: 4, revision: 5, events: [stateChanged(cleared)],
    });
    const empty = applyAgentEventBatch(previous, reset);
    expect(empty.needsResync).toBe(false);
    expect(empty.snapshot?.turns).toEqual([]);
    expect(empty.snapshot?.history).toEqual({ start: 0, total: 0 });
    expect(empty.snapshot?.navigation).toEqual([]);
    expect(empty.snapshot?.latestOptions).toBeUndefined();

    const next = { ...savedTurn(), id: "new-bot-turn", status: "running" as const, steps: [],
      botSpeaker: { id: "muti", name: "Muti" } };
    const tail = { ...cleared, revision: 6, turns: [next], activeTurnId: next.id, history: { start: 0, total: 1 } };
    const started = agentEventBatchSchema.parse({
      conversationId: "c1", baseRevision: 5, revision: 6,
      events: [{ type: "turnStarted", turn: next }, stateChanged(tail)],
    });
    const running = applyAgentEventBatch(empty.snapshot, started);
    expect(running.needsResync).toBe(false);
    expect(running.snapshot?.activeTurnId).toBe(next.id);
    expect(running.snapshot?.turns.map(turn => turn.id)).toEqual([next.id]);
    expect(running.snapshot?.history).toEqual({ start: 0, total: 1 });
  });

  it("keeps plugin and hook identity in the live turn through later deltas and snapshot recovery", () => {
    const plugin = { component: "plugins" as const, action: "skill_read", status: "applied" as const, summary: "Skill de revisão utilizada", sources: [], durationMs: 1, resourceId: "skill:workspace-tools:review", resourceName: "Review", pluginId: "workspace-tools" };
    const hook = { component: "hooks" as const, action: "PreToolUse", status: "issues" as const, summary: "Hook de comando falhou", sources: [], durationMs: 3, resourceId: "hook:workspace-tools:PreToolUse", resourceName: "Check commands", pluginId: "workspace-tools" };
    const current = { ...history(0, 1), activeTurnId: "turn-0" };
    current.turns[0].status = "running";
    const delta = { type: "itemDelta", stepIndex: 0, textAppend: "Novo trecho", summaryAppend: "", durationMs: 3, retry: null, usage: null };
    const activity = agentEventBatchSchema.parse({ conversationId: "c1", baseRevision: 4, revision: 5, events: [{ ...delta, coreActivities: [plugin, hook] }] });
    const applied = applyAgentEventBatch(current, activity);
    expect(applied.needsResync).toBe(false);
    expect(applied.snapshot?.turns[0].steps[0].coreActivities).toEqual([plugin, hook]);

    const legacyDelta = agentEventBatchSchema.parse({ conversationId: "c1", baseRevision: 5, revision: 6, events: [delta] });
    const continued = applyAgentEventBatch(applied.snapshot, legacyDelta);
    expect(continued.needsResync).toBe(false);
    expect(continued.snapshot?.turns[0].steps[0].coreActivities).toEqual([plugin, hook]);
    const gap = agentEventBatchSchema.parse({ conversationId: "c1", baseRevision: 7, revision: 8, events: [delta] });
    const missing = applyAgentEventBatch(continued.snapshot, gap);
    expect(missing.needsResync).toBe(true);

    const recoveredHook = { ...hook, status: "applied" as const, summary: "Hook de comando concluído" };
    const recovery = { ...history(0, 1), revision: 8 };
    recovery.turns[0].steps[0].coreActivities = [plugin, recoveredHook];
    const recovered = readChat(JSON.parse(JSON.stringify(recovery)), "c1");
    const restored = mergeChat(missing.snapshot, recovered);
    expect(restored.turns[0].id).toBe("turn-0");
    expect(restored.turns[0].steps[0].coreActivities).toEqual([plugin, recoveredHook]);
    expect(restored.turns[0].steps[0].tools).toEqual(current.turns[0].steps[0].tools);
    expect(restored.revision).toBe(8);
  });
  it("updates live generation without dropping prior measurements on older deltas and clears a retried sample", () => {
    const turn = { ...savedTurn(), status: "running" as const };
    let current: ChatSnapshot = { ...emptyChat(), revision: 4, turns: [turn], activeTurnId: turn.id, history: { start: 0, total: 1 } };
    const generation = { outputTokens: 100, durationMs: 2_000, estimated: true };
    const delta = { type: "itemDelta", stepIndex: 0, textAppend: "", summaryAppend: "", durationMs: 2_000, retry: null, usage: null };
    const apply = (changes: object) => {
      const batch = agentEventBatchSchema.parse({ conversationId: "c1", baseRevision: current.revision, revision: current.revision + 1, events: [{ ...delta, ...changes }] });
      const result = applyAgentEventBatch(current, batch);
      expect(result.needsResync).toBe(false);
      current = result.snapshot!;
      return current.turns[0].steps[0].generation;
    };
    expect(apply({ generation })).toEqual(generation);
    expect(apply({ textAppend: "Novo trecho" })).toEqual(generation);
    expect(apply({ generation: { ...generation, outputTokens: 120, estimated: false } })).toEqual({ ...generation, outputTokens: 120, estimated: false });
    expect(apply({ generation: null, retry: { attempt: 1, maxAttempts: 5, retryAt: 3_000, message: "Reconectando" } })).toBeUndefined();
    expect(readChat(current, "c1").turns[0].steps[0].generation).toBeUndefined();
  });
  it("shows auxiliary messages immediately and does not duplicate replayed delivery", () => {
    const current = { ...history(0, 1), activeTurnId: "turn-0" };
    const message = { id: "guidance", content: "Considere o modo escuro", parts: [], options: savedTurn().options, auxiliaryFor: "turn-0", sentAt: 123, afterStep: 1 };
    const batch = agentEventBatchSchema.parse({ conversationId: "c1", baseRevision: 4, revision: 5, events: [{ type: "auxiliaryMessagesUpdated", messages: [message] }] });
    const next = applyAgentEventBatch(current, batch);
    expect(next.needsResync).toBe(false);
    expect(next.snapshot?.activeTurnId).toBe("turn-0");
    expect(next.snapshot?.turns[0].auxiliaryMessages).toEqual([message]);
    expect(applyAgentEventBatch(next.snapshot, batch).snapshot?.turns[0].auxiliaryMessages).toEqual([message]);
    expect(readChat(next.snapshot, "c1").turns[0].auxiliaryMessages).toEqual([message]);
  });
  it("preserves addressed group messages and worker replies in live updates and saved turns", () => {
    const current = { ...history(0, 1), activeTurnId: "turn-0" };
    const admin = { id: "jarvito", name: "Jarvito" };
    const worker = { id: "builder", name: "Construtor" };
    const assignment = { id: "job-1", kind: "assignment", sender: admin, recipient: worker, content: "Responda apenas OK.", afterStep: 0, createdAt: 10, assignmentId: "job-1" };
    const reply = { id: "reply:job-1", kind: "reply", sender: worker, recipient: admin, content: "OK", afterStep: 0, createdAt: 11, assignmentId: "job-1", replyTo: "job-1" };
    const batch = (baseRevision: number, messages: object[]) => agentEventBatchSchema.parse({
      conversationId: "c1", baseRevision, revision: baseRevision + 1, events: [{ type: "botMessagesUpdated", messages }],
    });
    const sent = applyAgentEventBatch(current, batch(4, [assignment]));
    expect(sent.snapshot?.turns[0].botMessages).toEqual([assignment]);
    const response = batch(5, [assignment, reply]);
    const finished = applyAgentEventBatch(sent.snapshot, response);
    expect(finished.needsResync).toBe(false);
    expect(applyAgentEventBatch(finished.snapshot, response).snapshot?.turns[0].botMessages).toEqual([assignment, reply]);
    expect(readChat(JSON.parse(JSON.stringify(finished.snapshot)), "c1").turns[0].botMessages).toEqual([assignment, reply]);
  });
  it("preserves the loaded page coordinates when the native tail publishes state", () => {
    const current = history(3, 8);
    const tail = { ...current, revision: 5, turns: current.turns.slice(-1), history: { start: 7, total: 8 } };
    const batch = agentEventBatchSchema.parse({ conversationId: "c1", baseRevision: 4, revision: 5, events: [stateChanged(tail)] });

    const applied = applyAgentEventBatch(current, batch);

    expect(applied.needsResync).toBe(false);
    expect(applied.snapshot?.history).toEqual({ start: 3, total: 8 });
    expect(applied.snapshot?.turns).toEqual(current.turns);
  });

  it.each(["event-first", "snapshot-first"])("keeps successive messages paired with their responses (%s)", order => {
    let current = history(3, 8);
    const original = current.turns;
    for (const [index, user] of ["Só testando de novo", "aaaaa"].entries()) {
      const turn = { ...savedTurn(), id: `new-${index}`, user, status: "running" as const, steps: [] };
      const revision = current.revision;
      const tail = { ...emptyChat(), revision: revision + 1, activeTurnId: turn.id, turns: [turn], history: { start: 8 + index, total: 9 + index } };
      const started = agentEventBatchSchema.parse({ conversationId: "c1", baseRevision: revision, revision: tail.revision, events: [{ type: "turnStarted", turn }, stateChanged(tail)] });
      if (order === "snapshot-first") current = mergeChat(current, tail);
      current = applyAgentEventBatch(current, started).snapshot!;
      if (order === "event-first") current = mergeChat(current, tail);
      const step = { ...savedTurn().steps[0], text: `Resposta a ${user}`, summary: "", tools: [] };
      current = applyAgentEventBatch(current, agentEventBatchSchema.parse({ conversationId: "c1", baseRevision: tail.revision, revision: tail.revision + 1, events: [{ type: "itemStarted", item: { type: "step", stepIndex: 0, step } }] })).snapshot!;
      const completed = { ...tail, revision: tail.revision + 2, activeTurnId: null, turns: [{ ...turn, status: "completed" as const, steps: [step] }] };
      current = applyAgentEventBatch(current, agentEventBatchSchema.parse({ conversationId: "c1", baseRevision: tail.revision + 1, revision: completed.revision, events: [{ type: "turnCompleted", turn: completed.turns[0] }, stateChanged(completed)] })).snapshot!;

      expect(current.history).toEqual({ start: 3, total: 9 + index });
      expect(current.turns.slice(0, original.length)).toEqual(original);
      expect(current.turns.slice(original.length).map(item => [item.user, item.steps[0].text])).toEqual(["Só testando de novo", "aaaaa"].slice(0, index + 1).map(message => [message, `Resposta a ${message}`]));
    }
  });

  it("does not apply the live response to the last visible turn while browsing older history", () => {
    const current = { ...history(0, 3), history: { start: 0, total: 10 }, activeTurnId: "turn-9" };
    const batch = agentEventBatchSchema.parse({ conversationId: "c1", baseRevision: 4, revision: 5, events: [{ type: "itemDelta", stepIndex: 0, textAppend: "Resposta ao turno atual", summaryAppend: "", durationMs: 25, retry: null, usage: null }] });
    const applied = applyAgentEventBatch(current, batch);
    expect(applied.needsResync).toBe(false);
    expect(applied.snapshot?.turns).toEqual(current.turns);
    expect(applied.snapshot?.history).toEqual(current.history);
    expect(applied.snapshot?.revision).toBe(5);
  });

  it("keeps the page bounded when a new turn arrives at the 60-turn limit", () => {
    const current = history(20, 80);
    const turn = { ...savedTurn(), id: "new", user: "Nova mensagem" };
    const tail = { ...emptyChat(), history: { start: 80, total: 81 }, turns: [turn] };
    const batch = agentEventBatchSchema.parse({ conversationId: "c1", baseRevision: 4, revision: 5, events: [{ type: "turnStarted", turn }, stateChanged(tail)] });
    const applied = applyAgentEventBatch(current, batch);
    expect(applied.snapshot?.turns).toHaveLength(60);
    expect(applied.snapshot?.turns[0].id).toBe("turn-21");
    expect(applied.snapshot?.history).toEqual({ start: 21, total: 81 });
  });

  it("shows automatic Core activity immediately and preserves it through later text deltas", () => {
    const turn = { ...savedTurn(), status: "running" as const };
    const current = { ...emptyChat(), revision: 4, turns: [turn], activeTurnId: turn.id, history: { start: 0, total: 1 } };
    const receipt = { component: "lsp", action: "post_mutation_diagnostics", status: "unavailable", summary: "Servidor indisponível", sources: ["src/app.tsx"], durationMs: 10 };
    const batch = agentEventBatchSchema.parse({ conversationId: "c1", baseRevision: 4, revision: 5, events: [{ type: "itemDelta", stepIndex: 0, textAppend: "", summaryAppend: "", durationMs: 25, retry: null, usage: null, coreActivities: [receipt] }] });
    const updated = applyAgentEventBatch(current, batch).snapshot!;
    expect(updated.turns[0].steps[0].coreActivities).toEqual([receipt]);
    const next = agentEventBatchSchema.parse({ conversationId: "c1", baseRevision: 5, revision: 6, events: [{ type: "itemDelta", stepIndex: 0, textAppend: "Resposta", summaryAppend: "", durationMs: 35, retry: null, usage: null }] });
    expect(applyAgentEventBatch(updated, next).snapshot?.turns[0].steps[0].coreActivities).toEqual([receipt]);
  });

  it("applies ordered deltas without replacing the complete chat snapshot", () => {
    const turn = { ...savedTurn(), status: "running" as const, steps: [{ ...savedTurn().steps[0], text: "", summary: "", tools: [] }] };
    const current = { ...emptyChat(), revision: 4, turns: [turn], activeTurnId: turn.id, history: { start: 0, total: 1 } };
    const batch = agentEventBatchSchema.parse({
      conversationId: "c1", baseRevision: 4, revision: 5,
      events: [{ type: "itemDelta", stepIndex: 0, textAppend: "Resposta", summaryAppend: "", durationMs: 25, retry: null, usage: null }],
    });
    const result = applyAgentEventBatch(current, batch);
    expect(result.needsResync).toBe(false);
    expect(result.snapshot?.turns[0].steps[0].text).toBe("Resposta");
    expect(result.snapshot?.revision).toBe(5);
  });

  it("updates direct tasks before the active turn completes", () => {
    const turn = { ...savedTurn(), status: "running" as const, tasks: [] };
    const current = { ...emptyChat(), revision: 4, turns: [turn], activeTurnId: turn.id, history: { start: 0, total: 1 } };
    const tasks = [
      { id: "inspect", title: "Inspecionar o projeto", status: "completed" as const },
      { id: "implement", title: "Aplicar a correção", status: "in_progress" as const },
    ];
    const batch = agentEventBatchSchema.parse({
      protocolVersion: 3,
      conversationId: "c1",
      baseRevision: 4,
      revision: 5,
      events: [{ type: "tasksUpdated", tasks }],
    });

    const result = applyAgentEventBatch(current, batch);

    expect(result.needsResync).toBe(false);
    expect(result.snapshot?.activeTurnId).toBe(turn.id);
    expect(result.snapshot?.turns[0].status).toBe("running");
    expect(result.snapshot?.turns[0].tasks).toEqual(tasks);
  });

  it("requests a snapshot when an event does not extend the loaded revision", () => {
    const current = { ...emptyChat(), revision: 4 };
    const batch = agentEventBatchSchema.parse({ conversationId: "c1", baseRevision: 2, revision: 5, events: [] });
    expect(applyAgentEventBatch(current, batch).needsResync).toBe(true);
  });

  it("applies live clock start, pause and resume without changing earlier turns", () => {
    const original = history(3, 8);
    let current: ChatSnapshot = { ...original, activeTurnId: "turn-7" };
    const before = current.turns.slice(0, -1);
    for (const timing of [
      { durationMs: 0, activeSince: 1_000 },
      { durationMs: 2_000, activeSince: null },
      { durationMs: 2_000, activeSince: 32_401_000 },
    ]) {
      const batch = agentEventBatchSchema.parse({
        conversationId: "c1", baseRevision: current.revision, revision: current.revision + 1,
        events: [{ type: "turnTimingUpdated", turnId: "turn-7", ...timing }],
      });
      const applied = applyAgentEventBatch(current, batch);
      const updated = applied.snapshot!;
      expect(applied.needsResync).toBe(false);
      expect(updated.turns[updated.turns.length - 1]).toMatchObject(timing);
      expect(updated.turns.slice(0, -1)).toEqual(before);
      current = updated;
    }
  });

  it("requests a full snapshot if a cached page has inconsistent positions", () => {
    const current = { ...history(3, 8), history: { start: 7, total: 8 } };
    const batch = agentEventBatchSchema.parse({ conversationId: "c1", baseRevision: 4, revision: 5, events: [] });
    expect(applyAgentEventBatch(current, batch).needsResync).toBe(true);
    expect(mergeChat(current, history(3, 8)).history).toEqual({ start: 3, total: 8 });
  });

  it("requests a compatible snapshot for a newer event protocol", () => {
    const current = { ...emptyChat(), revision: 4 };
    const batch = agentEventBatchSchema.parse({ protocolVersion: IPC_PROTOCOL_VERSION + 1, conversationId: "c1", baseRevision: 4, revision: 5, events: [] });
    expect(applyAgentEventBatch(current, batch).needsResync).toBe(true);
  });

  it("ignores duplicate and stale batches without replaying their deltas", () => {
    const turn = {
      ...savedTurn(),
      status: "running" as const,
      steps: [{ ...savedTurn().steps[0], text: "Resposta", summary: "", tools: [] }],
    };
    const current = {
      ...emptyChat(),
      revision: 5,
      turns: [turn],
      activeTurnId: turn.id,
      history: { start: 0, total: 1 },
    };
    const batch = agentEventBatchSchema.parse({
      conversationId: "c1",
      baseRevision: 4,
      revision: 5,
      events: [
        {
          type: "itemDelta",
          stepIndex: 0,
          textAppend: " duplicada",
          summaryAppend: "",
          durationMs: 50,
          retry: null,
          usage: null,
        },
      ],
    });

    const result = applyAgentEventBatch(current, batch);

    expect(result.needsResync).toBe(false);
    expect(result.snapshot).toBe(current);
    expect(result.snapshot?.turns[0].steps[0].text).toBe("Resposta");
  });
});
