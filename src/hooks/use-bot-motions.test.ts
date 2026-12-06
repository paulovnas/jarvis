import { act, renderHook } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import type { AgentTurn, ChatSnapshot } from "@/core/chat";
import type { WorkflowAgent, WorkflowSnapshot } from "@/core/workflow";
import { emptyChat, savedTurn } from "@/test/chat-fixtures";
import { useBotMotions } from "./use-bot-motions";

const turn: AgentTurn = { ...savedTurn(), botSpeaker: { id: "speaker", name: "Aurora" } };
const worker: WorkflowAgent = {
  id: "assignment", botId: "helper", parentId: "main", title: "Revisão", role: "builder",
  status: "running", createdAt: 1, updatedAt: 1, startedAt: 1, durationMs: 0,
  currentThought: null, attempts: 1, options: turn.options, beadId: null, handoff: null,
  error: null, activeTurnId: "work-turn", pendingApproval: null, pendingQuestion: null,
};

it("animates thinking, streaming and one victory for the actual speaker", () => {
  vi.useFakeTimers();
  try {
    const thinking: AgentTurn = { ...turn, status: "running", steps: [] };
    const speaking: AgentTurn = { ...thinking, steps: [{ ...turn.steps[0], tools: [] }] };
    const pending: ChatSnapshot = { ...emptyChat(), activeTurnId: turn.id, turns: [thinking] };
    const { result, rerender } = renderHook(({ snapshot }) => useBotMotions("c1", snapshot), { initialProps: { snapshot: pending } });
    expect(result.current.get("speaker")?.motion).toBe("thinking");
    rerender({ snapshot: { ...pending, turns: [speaking] } });
    expect(result.current.get("speaker")).toEqual({ motion: "replying", turnId: turn.id });
    const completed = { ...pending, activeTurnId: null, turns: [turn] };
    rerender({ snapshot: completed });
    expect(result.current.get("speaker")).toEqual({ motion: "celebrating", turnId: turn.id });
    act(() => vi.advanceTimersByTime(1_700));
    rerender({ snapshot: { ...completed, revision: completed.revision + 1 } });
    expect(result.current.has("speaker")).toBe(false);
    expect(renderHook(() => useBotMotions("c1", completed)).result.current.has("speaker")).toBe(false);
  } finally {
    vi.useRealTimers();
  }
});

it("keeps the public bot and delegated coworkers separate and skips cancelled work", () => {
  const thinking = { ...turn, status: "running" as const };
  const snapshot = { ...emptyChat(), activeTurnId: thinking.id, turns: [thinking] };
  const workflow: WorkflowSnapshot = { conversationId: "c1", revision: 1, flow: "standard", agents: [worker] };
  const { result, rerender } = renderHook(({ id, jobs }) => useBotMotions(id, snapshot, null, jobs), { initialProps: { id: "c1", jobs: workflow } });
  expect(result.current.get("speaker")?.motion).toBe("thinking");
  expect(result.current.get("helper")?.motion).toBe("thinking");
  rerender({ id: "c1", jobs: { ...workflow, agents: [{ ...worker, botReplying: true }] } });
  expect(result.current.get("helper")?.motion).toBe("replying");
  rerender({ id: "c1", jobs: { ...workflow, agents: [{ ...worker, status: "waiting" }] } });
  expect(result.current.get("helper")?.motion).toBe("waiting");
  expect(result.current.get("speaker")?.motion).toBe("thinking");
  rerender({ id: "c1", jobs: { ...workflow, agents: [{ ...worker, status: "cancelled" }] } });
  expect(result.current.has("helper")).toBe(false);
  rerender({ id: "c2", jobs: workflow });
  expect(result.current.size).toBe(0);
});
