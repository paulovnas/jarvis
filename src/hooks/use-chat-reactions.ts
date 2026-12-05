import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { listChatReactions, reactionKey, setChatReaction, type ChatReaction, type ReactionEmoji, type ReactionTarget } from "@/core/chat-reactions";

const empty = new Map<string, ChatReaction[]>();

export function useChatReactions(conversationId: string | null, turnIds: string[]) {
  const ids = JSON.stringify(turnIds);
  const key = JSON.stringify([conversationId, ids]);
  const [result, setResult] = useState<{ key: string; reactions: Map<string, ChatReaction[]> }>();
  const [refresh, reload] = useState(0);
  useEffect(() => {
    if (!conversationId || ids === "[]") return;
    const page: string[] = JSON.parse(ids);
    let latest = 0;
    let mounted = true;
    const read = () => {
      if (!mounted) return;
      const request = ++latest;
      void listChatReactions(conversationId, page).then(reactions => {
        if (!mounted || request !== latest) return;
        const grouped = new Map<string, ChatReaction[]>();
        for (const reaction of reactions) {
          const id = reactionKey(reaction);
          const group = grouped.get(id);
          if (group) group.push(reaction);
          else grouped.set(id, [reaction]);
        }
        setResult({ key, reactions: grouped });
      }).catch(() => {});
    };
    const subscription = listen<string>("chat:reactions-changed", ({ payload }) => {
      if (payload === conversationId) read();
    });
    void subscription.then(read, read);
    return () => { mounted = false; void subscription.then(stop => stop()).catch(() => {}); };
  }, [conversationId, ids, key, refresh]);

  const change = useCallback(async (target: ReactionTarget, emoji: ReactionEmoji, enabled: boolean) => {
    if (!conversationId) return;
    await setChatReaction(conversationId, target, emoji, enabled);
    reload(current => current + 1);
  }, [conversationId]);

  return { messages: result?.key === key ? result.reactions : empty, change };
}

export type ChatReactionController = ReturnType<typeof useChatReactions>;
