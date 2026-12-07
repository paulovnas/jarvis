import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { chatMessageReceiptBatchSize, chatMessageReceiptsSchema, indexChatMessageReceipts, type ChatMessageReceipt, type MarkChatMessagesSeen } from "@/core/chat-message-receipts";

const empty = indexChatMessageReceipts([]);

export function useChatMessageReceipts(conversationId: string | null, turnIds: string[]) {
  const page = JSON.stringify(turnIds);
  const scope = JSON.stringify([conversationId, page]);
  const [result, setResult] = useState<{ scope: string; receipts: ReturnType<typeof indexChatMessageReceipts> }>();
  const [focused, setFocused] = useState<boolean>();
  const refresh = useRef<() => void>(undefined);

  useEffect(() => {
    if (!conversationId || page === "[]") return;
    const ids: string[] = JSON.parse(page);
    let current = true;
    let request = 0;
    const read = async () => {
      const sequence = ++request;
      const receipts: ChatMessageReceipt[] = [];
      try {
        for (let start = 0; start < ids.length; start += chatMessageReceiptBatchSize) {
          const data = await invoke("list_chat_message_receipts", { conversationId, turnIds: ids.slice(start, start + chatMessageReceiptBatchSize) });
          if (!current || sequence !== request) return;
          receipts.push(...chatMessageReceiptsSchema.parse(data));
        }
        setResult({ scope, receipts: indexChatMessageReceipts(receipts) });
      } catch { /* Keep the last confirmed facts until the next refresh. */ }
    };
    const reload = () => { if (current) void read(); };
    refresh.current = reload;
    const subscription = listen<string>("chat:message-receipts-changed", ({ payload }) => {
      if (payload === conversationId) reload();
    });
    void subscription.then(reload, reload);
    const onVisibility = () => { if (document.visibilityState === "visible") reload(); };
    window.addEventListener("focus", reload);
    document.addEventListener("visibilitychange", onVisibility);
    const nativeFocus = async () => {
      const appWindow = getCurrentWindow();
      let changed = false;
      const stop = await appWindow.onFocusChanged(({ payload }) => {
        changed = true;
        if (!current) return;
        setFocused(payload);
        if (payload) reload();
      });
      if (!current) { stop(); return; }
      const initial = await appWindow.isFocused().catch(() => undefined);
      if (current && !changed) setFocused(initial);
      return stop;
    };
    const focusSubscription = nativeFocus().catch(() => undefined);
    return () => {
      current = false;
      refresh.current = undefined;
      window.removeEventListener("focus", reload);
      document.removeEventListener("visibilitychange", onVisibility);
      void focusSubscription.then(stop => stop?.());
      void subscription.then(stop => stop()).catch(() => {});
    };
  }, [conversationId, page, scope]);

  const markSeen = useCallback<MarkChatMessagesSeen>(async (id, targets) => {
    if (id !== conversationId) return;
    const reload = refresh.current;
    await invoke("mark_chat_messages_seen", { conversationId: id, targets });
    reload?.();
  }, [conversationId]);

  return { scope, focused, messages: result?.scope === scope ? result.receipts : empty, markSeen };
}
