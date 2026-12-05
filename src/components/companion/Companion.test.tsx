import { invoke } from "@tauri-apps/api/core";
import { listen, type EventCallback } from "@tauri-apps/api/event";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { BotTarget } from "@/core/bots";
import { clearChatStore } from "@/core/chat-store";
import { emptyChat, savedTurn } from "@/test/chat-fixtures";
import { Companion } from "./Companion";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@/hooks/use-agent-activity", () => ({ useAgentActivity: () => new Set(["group-chat"]) }));

const bot = { id: "builder", name: "Construtor", appearance: { shape: "round", color: "green", eyes: "round" }, conversationId: "builder-chat" };
const group = { id: "group", name: "Equipe", adminBotId: bot.id, memberBotIds: [bot.id], conversationId: "group-chat" };
const callbacks = new Map<string, EventCallback<unknown>>();
let preferences: { side: "left" | "right"; targets: BotTarget[]; verticalPosition?: number };
let delayedOpen: Promise<string> | undefined;

function geometry(expanded: boolean) {
  return {
    expanded, bubble: false, width: 432, height: 570, compactWidth: 52, compactHeight: 144,
    compactX: preferences.side === "left" ? 0 : 380, compactY: 213, robotSide: preferences.side,
    robotVertical: "top", dragAxis: "vertical",
  };
}

beforeEach(() => {
  clearChatStore();
  preferences = { side: "right", targets: [{ kind: "bot", id: bot.id }] };
  delayedOpen = undefined;
  callbacks.clear();
  vi.mocked(listen).mockImplementation(async (event, callback) => {
    callbacks.set(event, callback as EventCallback<unknown>);
    return () => callbacks.delete(event);
  });
  vi.mocked(invoke).mockReset().mockImplementation(async (command, args) => {
    const input = args as Record<string, unknown> | undefined;
    switch (command) {
      case "get_companion_dock": return preferences;
      case "save_companion_dock": preferences = input?.preferences as typeof preferences; return preferences;
      case "get_companion_roster": return { bots: [bot], groups: [group] };
      case "get_companion_snapshot": return { items: [], truncated: false };
      case "set_companion_expanded": return geometry(input?.expanded === true);
      case "open_companion_dock_chat": {
        const pending = delayedOpen;
        delayedOpen = undefined;
        return pending ?? ((input?.target as BotTarget).kind === "group" ? group.conversationId : bot.conversationId);
      }
      case "get_workflow": return null;
      case "subscribe_chat": return { ...emptyChat(String(input?.conversationId)), turns: [{ ...savedTurn(), user: "Vamos revisar.", botSpeaker: { id: bot.id, name: bot.name } }] };
      case "list_chat_reactions": return [{ turnId: "turn1", messageId: "turn1", kind: "user", actorId: bot.id, actorName: bot.name, emoji: "👀" }];
      case "start_agent_turn": return { ...emptyChat(group.conversationId), revision: 2 };
      default: return undefined;
    }
  });
});

it("moves the dock on its edge without closing the open chat", async () => {
  const user = userEvent.setup();
  render(<Companion />);
  await user.click(await screen.findByRole("button", { name: bot.name }));
  const editor = await screen.findByRole("textbox", { name: "Mensagem para Construtor" });
  await user.type(editor, "Rascunho");
  const handle = screen.getByRole("slider", { name: "Posição vertical do dock" });
  expect(handle).toHaveAttribute("aria-valuenow", "50");
  await user.pointer([{ target: handle, keys: "[MouseLeft>]" }, { target: handle, keys: "[/MouseLeft]" }]);
  expect(invoke).toHaveBeenCalledWith("companion_start_drag");
  expect(invoke).toHaveBeenCalledWith("companion_finish_drag");
  act(() => {
    callbacks.get("companion:geometry")?.({ event: "companion:geometry", id: 1, payload: { ...geometry(true), compactY: 321 } });
    callbacks.get("companion:dock-changed")?.({ event: "companion:dock-changed", id: 1, payload: { ...preferences, verticalPosition: 7500 } });
  });
  expect(screen.getByRole("complementary", { name: "Atalhos para bots e grupos" })).toHaveStyle({ left: "380px", top: "321px" });
  expect(handle).toHaveAttribute("aria-valuenow", "75");
  expect(editor).toHaveValue("Rascunho");
  handle.focus();
  await user.keyboard("{ArrowUp}");
  await waitFor(() => expect(handle).toHaveAttribute("aria-valuenow", "70"));
  expect(preferences).toEqual({ side: "right", targets: [{ kind: "bot", id: bot.id }], verticalPosition: 7000 });
});

it("pins a group, switches edges and sends and reads in the same group chat", async () => {
  const user = userEvent.setup();
  render(<Companion />);
  const add = await screen.findByRole("button", { name: "Organizar atalhos do dock" });
  await user.click(add);
  const settings = await screen.findByRole("region", { name: "Configuração do dock" });
  const team = within(settings).getByRole("button", { name: "Equipe, grupo" });
  await user.click(team);
  await waitFor(() => expect(team).toHaveAttribute("aria-pressed", "true"));
  await user.click(within(settings).getByRole("button", { name: "Esquerda" }));
  await waitFor(() => expect(preferences.side).toBe("left"));
  expect(preferences.targets).toEqual([{ kind: "bot", id: bot.id }, { kind: "group", id: group.id }]);
  await user.click(within(settings).getByRole("button", { name: "Recolher painel do dock" }));
  const shortcut = screen.getByRole("button", { name: "Equipe, em execução" });
  expect(shortcut.querySelector('[data-bot-presence="sidebar"]')).not.toBeNull();
  await user.click(shortcut);
  expect(invoke).toHaveBeenCalledWith("open_companion_dock_chat", { target: { kind: "group", id: group.id } });
  expect(await screen.findByText("Vamos revisar.")).toBeVisible();
  expect(await screen.findByRole("button", { name: "De olho, 1 reação" })).toBeVisible();
  await user.type(screen.getByRole("textbox", { name: "Mensagem para Equipe" }), "Pode seguir.");
  await user.click(screen.getByRole("button", { name: "Enviar mensagem" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("start_agent_turn", expect.objectContaining({ conversationId: group.conversationId, content: "Pode seguir." })));
});

it("shows a bot's activity on the collapsed dock when a reaction arrives", async () => {
  render(<Companion />);
  expect(await screen.findByRole("button", { name: bot.name })).toBeVisible();
  act(() => callbacks.get("companion:bot-reaction")?.({ event: "companion:bot-reaction", id: 1, payload: { conversationId: bot.conversationId, emoji: "👍" } }));
  const shortcut = await screen.findByRole("button", { name: "Construtor, reagiu com 👍" });
  expect(within(shortcut).getByText("👍")).toBeVisible();
  expect(screen.queryByRole("region", { name: "Conversa no dock" })).not.toBeInTheDocument();
});

it("keeps each written reply on its shortcut until that latest chat is visible", async ({ onTestFinished }) => {
  const viewport = vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(300);
  onTestFinished(() => viewport.mockRestore());
  const user = userEvent.setup();
  preferences.targets.push({ kind: "group", id: group.id });
  render(<Companion />);
  const team = await screen.findByRole("button", { name: "Equipe, em execução" });
  const sendNotice = (conversationId: string) => callbacks.get("companion:bot-reply")?.({
    event: "companion:bot-reply", id: 1, payload: { conversationId, revision: emptyChat().revision },
  });
  act(() => { sendNotice(group.conversationId); sendNotice(bot.conversationId); });
  expect(team).toHaveAccessibleName("Equipe, em execução, nova resposta");
  expect(screen.getByRole("button", { name: "Construtor, nova resposta" })).toBeVisible();
  await user.click(team);
  expect(await screen.findByText("Vamos revisar.")).toBeVisible();
  await waitFor(() => expect(team).toHaveAccessibleName("Equipe, em execução"));
  expect(screen.getByRole("button", { name: "Construtor, nova resposta" })).toBeVisible();
  act(() => sendNotice(group.conversationId));
  expect(team).toHaveAccessibleName("Equipe, em execução");
});

it("keeps settings open when an earlier chat request resolves", async () => {
  const user = userEvent.setup();
  preferences.targets.push({ kind: "group", id: group.id });
  let finishOpen: ((conversationId: string) => void) | undefined;
  delayedOpen = new Promise(resolve => { finishOpen = resolve; });
  render(<Companion />);
  const botShortcut = await screen.findByRole("button", { name: bot.name });
  const groupShortcut = screen.getByRole("button", { name: "Equipe, em execução" });
  await user.click(botShortcut);
  await user.click(screen.getByRole("button", { name: "Organizar atalhos do dock" }));
  const settings = await screen.findByRole("region", { name: "Configuração do dock" });
  expect(groupShortcut).toBeDisabled();
  await act(async () => finishOpen?.(bot.conversationId));
  expect(settings).toBeVisible();
  expect(screen.queryByRole("region", { name: "Conversa no dock" })).not.toBeInTheDocument();
  await user.click(groupShortcut);
  expect(await screen.findByRole("textbox", { name: "Mensagem para Equipe" })).toBeVisible();
});
