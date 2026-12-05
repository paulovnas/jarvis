import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { toast } from "sonner";
import { moveBotSidebarEntry, moveBotSidebarSection, mutateBots, readBots, type BotMove, type BotsSnapshot, type BotTarget } from "@/core/bots";
import { libraryError } from "@/core/library";
import type { LibraryController } from "./use-library";

type Editor = { kind: BotTarget["kind"] | "section"; id?: string; sectionId?: string };

export function useBotWorkspace(initial: BotsSnapshot | undefined, library: Pick<LibraryController, "snapshot" | "pending" | "select" | "deleteItem">) {
  const [snapshot, setSnapshot] = useState(initial);
  const [editor, setEditor] = useState<Editor | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | undefined>();
  const [opening, setOpening] = useState<BotTarget | null>(null);
  const [openingError, setOpeningError] = useState<{ target: BotTarget; message: string } | null>(null);
  const mutation = useRef(false);
  const navigation = useRef(false);
  const nextTarget = useRef<BotTarget | null>(null);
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
  const selectedGroup = conversationId ? snapshot?.groups.find(group => group.conversationId === conversationId) : undefined;
  const selectedBot = conversationId ? snapshot?.bots.find(bot => bot.conversationId === conversationId) : undefined;
  const selected: BotTarget | null = selectedGroup ? { kind: "group", id: selectedGroup.id } : selectedBot ? { kind: "bot", id: selectedBot.id } : null;
  const jarvito = snapshot?.bots.find(bot => bot.isDefault);

  const open = async (target: BotTarget) => {
    if (library.pending && !navigation.current) return;
    nextTarget.current = target;
    setOpening(target);
    setOpeningError(null);
    if (navigation.current) return;
    navigation.current = true;
    try {
      while (nextTarget.current) {
        const requested = nextTarget.current;
        nextTarget.current = null;
        try {
          const id = await invoke<string>("open_bot_conversation", { target: requested });
          if (nextTarget.current) continue;
          if (!await library.select({ kind: "conversation", id })) throw new Error("A conversa não pôde ser selecionada.");
          if (!nextTarget.current) await refresh();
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
      if (kind && !editor?.id) {
        const list = kind === "bot" ? "bots" : "groups";
        const created = updated[list].find(item => !snapshot?.[list].some(previous => previous.id === item.id));
        if (created) await open({ kind, id: created.id });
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

  return { snapshot, selected, selectedBot, selectedGroup, jarvito, opening, openingError, open, editor, pending, error, showEditor, closeEditor, save, deleteGroup, move, moveSection };
}
