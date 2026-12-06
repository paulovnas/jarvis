import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { toast } from "sonner";
import { moveBotSidebarEntry, moveBotSidebarSection, mutateBots, readBots, type BotMove, type BotsSnapshot, type BotTarget } from "@/core/bots";
import { libraryError } from "@/core/library";
import { updateChatSnapshot } from "@/core/chat-store";
import type { LibraryController } from "./use-library";

type Editor = { kind: BotTarget["kind"] | "section"; id?: string; sectionId?: string; projectId?: string };

export function useBotWorkspace(initial: BotsSnapshot | undefined, library: Pick<LibraryController, "snapshot" | "pending" | "select" | "deleteItem">) {
  const [snapshot, setSnapshot] = useState(initial);
  const [editor, setEditor] = useState<Editor | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | undefined>();
  const [opening, setOpening] = useState<BotTarget | null>(null);
  const [openingError, setOpeningError] = useState<{ target: BotTarget; message: string } | null>(null);
  const mutation = useRef(false);
  const navigation = useRef(false);
  const nextTarget = useRef<{ target: BotTarget; projectBotId?: string } | null>(null);
  const version = useRef(0);
  const active = initial !== undefined;
  const refresh = useCallback(async () => {
    const request = ++version.current;
    try {
      const updated = await readBots();
      if (version.current === request) setSnapshot(updated);
    } catch (cause) {
      if (version.current === request) toast.error(libraryError(cause, "Não foi possível atualizar bots e grupos."));
    }
  }, []);
  useEffect(() => {
    if (!active) return;
    const subscriptions = ["bots:changed", "library:changed"].map(event => listen(event, () => { void refresh(); }));
    return () => {
      version.current += 1;
      for (const subscription of subscriptions) void subscription.then(stop => stop()).catch(() => {});
    };
  }, [active, refresh]);

  const conversationId = library.snapshot?.selection.conversationId;
  const selectedGroup = conversationId ? snapshot?.groups.find(group => group.conversationId === conversationId
    || group.botChats?.some(chat => chat.conversationId === conversationId)) : undefined;
  const selectedProjectChat = selectedGroup?.botChats?.find(chat => chat.conversationId === conversationId);
  const selectedBot = conversationId ? snapshot?.bots.find(bot => selectedProjectChat
    ? bot.id === selectedProjectChat.botId : !bot.scopeProjectId && bot.conversationId === conversationId) : undefined;
  const selected: BotTarget | null = selectedGroup ? { kind: "group", id: selectedGroup.id } : selectedBot ? { kind: "bot", id: selectedBot.id } : null;
  const jarvito = snapshot?.bots.find(bot => bot.isDefault);

  const open = async (target: BotTarget, projectBotId?: string) => {
    if (library.pending && !navigation.current) return;
    nextTarget.current = { target, projectBotId };
    setOpening(target);
    setOpeningError(null);
    if (navigation.current) return;
    navigation.current = true;
    try {
      while (nextTarget.current) {
        const { target: requested, projectBotId: botId } = nextTarget.current;
        nextTarget.current = null;
        try {
          let id: string | undefined;
          if (botId) {
            const projectId = requested.id;
            const updated = await mutateBots("open_project_bot_chat", { projectId, botId });
            version.current += 1;
            setSnapshot(updated);
            id = updated.groups.find(group => group.id === projectId)?.botChats?.find(chat => chat.botId === botId)?.conversationId;
          } else {
            id = await invoke<string>("open_bot_conversation", { target: requested });
          }
          if (nextTarget.current) continue;
          if (!id || !await library.select({ kind: "conversation", id })) throw new Error("A conversa não pôde ser selecionada.");
          if (!botId && !nextTarget.current) await refresh();
        } catch (cause) {
          if (nextTarget.current) continue;
          const message = libraryError(cause, "Não foi possível abrir a conversa.");
          setOpeningError({ target: requested, message });
          toast.error(message);
        }
      }
    } finally {
      navigation.current = false;
      setOpening(null);
    }
  };

  const closeProjectChat = async (id: string) => {
    if (!selectedGroup?.botChats?.some(chat => chat.conversationId === id)
      || mutation.current || navigation.current || library.pending) return false;
    mutation.current = true;
    setPending(true);
    try {
      if (!await library.deleteItem({ kind: "conversation", id }, true)) return false;
      updateChatSnapshot(id, () => null);
      await refresh();
      return true;
    } finally {
      mutation.current = false;
      setPending(false);
    }
  };

  const showEditor = (target: Editor) => { setError(undefined); setEditor(target); };
  const closeEditor = () => { setError(undefined); setEditor(null); };
  const save = async (command: Parameters<typeof mutateBots>[0], params: Record<string, unknown>, kind?: BotTarget["kind"]) => {
    if (mutation.current) return false;
    mutation.current = true;
    setPending(true);
    setError(undefined);
    try {
      const updated = await mutateBots(command, params);
      version.current += 1;
      setSnapshot(updated);
      closeEditor();
      const destination = command === "save_bot" && selected?.kind === "bot"
        ? updated.bots.find(item => item.id === selected.id)?.scopeProjectId : undefined;
      if (destination && !navigation.current) {
        await open({ kind: "group", id: destination });
      } else if (kind && !editor?.id) {
        if (kind === "bot") {
          const created = updated.bots.find(item => !snapshot?.bots.some(previous => previous.id === item.id));
          if (created && !created.scopeProjectId) await open({ kind, id: created.id });
        } else {
          const created = updated.groups.find(item => !snapshot?.groups.some(previous => previous.id === item.id));
          if (created) await open({ kind, id: created.id });
        }
      }
      return true;
    } catch (cause) {
      const message = libraryError(cause, "Não foi possível salvar as alterações.");
      setError(message);
      if (command === "save_bot_model") toast.error(message);
      return false;
    } finally {
      mutation.current = false;
      setPending(false);
    }
  };
  const deleteGroup = async (id: string) => {
    if (mutation.current) return;
    mutation.current = true;
    setPending(true);
    setError(undefined);
    try {
      if (!await library.deleteItem({ kind: "project", id })) throw new Error("Não foi possível excluir o grupo.");
      closeEditor();
      await refresh();
    } catch (cause) {
      setError(libraryError(cause, "Não foi possível excluir o grupo."));
    } finally {
      mutation.current = false;
      setPending(false);
    }
  };

  const performMove = async (request: () => Promise<BotsSnapshot>) => {
    if (mutation.current) return false;
    mutation.current = true;
    try {
      const updated = await request();
      version.current += 1;
      setSnapshot(updated);
      void refresh();
      return true;
    } catch (cause) {
      toast.error(libraryError(cause, "Não foi possível mover o item na barra lateral."));
      void refresh();
      return false;
    } finally {
      mutation.current = false;
    }
  };

  const move = (placement: BotMove) => performMove(() => moveBotSidebarEntry(placement));
  const moveSection = (sectionId: string, beforeSectionId: string | null) => performMove(() => moveBotSidebarSection(sectionId, beforeSectionId));
  const collapseSection = (sectionId: string, collapsed: boolean) => performMove(() => mutateBots("collapse_bot_section", { sectionId, collapsed }));

  return { snapshot, selected, selectedBot, selectedGroup, selectedProjectChat, jarvito, opening, openingError, open, closeProjectChat, editor, pending, error, showEditor, closeEditor, save, deleteGroup, move, moveSection, collapseSection };
}
