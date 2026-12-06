import { useEffect, useMemo, useState } from "react";
import type { BotMotion } from "@/components/bots/BotAvatar";
import type { AgentTurn, ChatSnapshot } from "@/core/chat";
import type { WorkflowSnapshot } from "@/core/workflow";

type LiveMotion = "thinking" | "replying" | "waiting";
type Observation = { botId: string; turnId?: string; phase: LiveMotion | "completed" | "ended" };
type BotMotionMark = { motion: BotMotion; turnId?: string };
export type BotMotions = ReadonlyMap<string, BotMotionMark>;

const emptyCelebrations: BotMotions = new Map();

export function botMotionForTurn(turn: AgentTurn): LiveMotion {
  const step = turn.steps[turn.steps.length - 1];
  if (step?.tools.some(tool => tool.name === "bot_wait" && (tool.status === "pending" || tool.status === "running"))) return "waiting";
  return step?.text.trim() && !step.tools.length && !step.retry ? "replying" : "thinking";
}

function live(phase: Observation["phase"]): phase is LiveMotion {
  return phase === "thinking" || phase === "replying" || phase === "waiting";
}

export function useBotMotions(conversationId: string | null, chat: ChatSnapshot | null, pendingTurn?: AgentTurn | null, workflow?: WorkflowSnapshot | null): BotMotions {
  const observations = useMemo(() => {
    const result = new Map<string, Observation>();
    if (!conversationId) return result;
    if (workflow?.conversationId === conversationId) {
      for (const worker of workflow.agents) {
        if (!worker.botId || worker.id === "main") continue;
        const phase = worker.status === "completed" ? "completed"
          : worker.status === "queued" || worker.status === "running" || worker.status === "waiting"
            ? worker.pendingQuestion || worker.status === "waiting" ? "waiting" : worker.botReplying ? "replying" : "thinking"
            : "ended";
        result.set(`worker:${worker.id}`, { botId: worker.botId, phase });
      }
    }
    if (chat?.conversationId === conversationId) {
      for (const turn of chat.turns) {
        if (!turn.botSpeaker) continue;
        const phase = turn.status === "completed" && !turn.error ? "completed"
          : turn.status === "running" && chat.activeTurnId === turn.id ? chat.pendingQuestion ? "waiting" : botMotionForTurn(turn)
          : "ended";
        result.set(`turn:${turn.id}`, { botId: turn.botSpeaker.id, turnId: turn.id, phase });
      }
      if (pendingTurn?.botSpeaker && pendingTurn.status === "running") {
        result.set(`turn:${pendingTurn.id}`, {
          botId: pendingTurn.botSpeaker.id, turnId: pendingTurn.id, phase: botMotionForTurn(pendingTurn),
        });
      }
    }
    return result;
  }, [conversationId, chat, pendingTurn, workflow]);

  const [tracked, setTracked] = useState({ conversationId, observations, celebrations: emptyCelebrations });
  if (tracked.observations !== observations) {
    let celebrations = emptyCelebrations;
    if (tracked.conversationId === conversationId) {
      const newlyCompleted = new Map<string, BotMotionMark>();
      for (const [id, next] of observations) {
        const before = tracked.observations.get(id);
        if (before?.botId === next.botId && live(before.phase) && next.phase === "completed") {
          newlyCompleted.set(next.botId, { motion: "celebrating", turnId: next.turnId });
        }
      }
      celebrations = newlyCompleted.size ? new Map([...tracked.celebrations, ...newlyCompleted]) : tracked.celebrations;
    }
    setTracked({ conversationId, observations, celebrations });
  }

  useEffect(() => {
    const celebrating = tracked.celebrations;
    if (!celebrating.size) return;
    const timer = setTimeout(() => setTracked(current => current.celebrations === celebrating
      ? { ...current, celebrations: emptyCelebrations } : current), 1_600);
    return () => clearTimeout(timer);
  }, [tracked.celebrations]);

  const activity = new Map(tracked.celebrations);
  for (const { botId, turnId, phase } of observations.values()) {
    if (live(phase)) activity.set(botId, { motion: phase, turnId });
  }
  return activity;
}
