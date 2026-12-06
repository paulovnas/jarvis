import { invoke } from "@tauri-apps/api/core";
import { listen, type EventCallback } from "@tauri-apps/api/event";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { BotTarget } from "@/core/bots";
import type { ChatSnapshot } from "@/core/chat";
import { clearChatStore } from "@/core/chat-store";
import { emptyChat, savedTurn } from "@/test/chat-fixtures";
import { Companion } from "./Companion";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@/hooks/use-agent-activity", () => ({ useAgentActivity: () => new Set(["group-chat"]) }));

const bot = { id: "builder", name: "Construtor", appearance: { shape: "round", color: "green", eyes: "round" }, conversationId: "builder-chat" };
const reviewer = { id: "reviewer", name: "Revisora", appearance: { shape: "star", color: "yellow", eyes: "wide" }, conversationId: "reviewer-chat" };
const group = { id: "group", name: "Equipe", adminBotId: bot.id, memberBotIds: [bot.id, reviewer.id], conversationId: "group-chat" };
const callbacks = new Map<string, EventCallback<unknown>>();
let preferences: { side: "left" | "right"; targets: BotTarget[]; verticalPosition?: number };
let delayedOpen: Promise<string> | undefined;
let activityItems: unknown[];
let chatFixture: ChatSnapshot | undefined;
let answeredChat: ChatSnapshot | undefined;

function broadcast(event: string, payload: unknown) {
  act(() => callbacks.get(event)?.({ event, id: 1, payload }));
}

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
  activityItems = [];
  chatFixture = undefined;
  answeredChat = undefined;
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
      case "get_companion_roster": return { bots: [bot, reviewer], groups: [group] };
      case "get_companion_snapshot": return { items: activityItems, truncated: false };
      case "set_companion_expanded": return geometry(input?.expanded === true);
      case "open_companion_dock_chat": {
        const pending = delayedOpen;
        delayedOpen = undefined;
        return pending ?? ((input?.target as BotTarget).kind === "group" ? group.conversationId : bot.conversationId);
      }
      case "get_workflow": return null;
      case "subscribe_chat": return chatFixture ?? { ...emptyChat(String(input?.conversationId)), turns: [{ ...savedTurn(), user: "Vamos revisar.", botSpeaker: { id: bot.id, name: bot.name } }] };
      case "answer_agent_question": return answeredChat;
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
  expect(handle).toHaveAttribute("aria-orientation", "vertical");
  await user.pointer([
    { target: handle, keys: "[MouseLeft>]", coords: { clientY: 217, screenY: 500 } },
    { target: handle, keys: "[/MouseLeft]", coords: { clientY: 317, screenY: 608 } },
  ]);
  expect(invoke).toHaveBeenCalledWith("companion_start_drag", { pointerY: 217 });
  expect(invoke).toHaveBeenCalledWith("companion_finish_drag", { deltaY: 108 });
  expect(invoke).not.toHaveBeenCalledWith("save_companion_dock", expect.anything());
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

it("preserves a draft across native collapse and restores typing focus on reopen", async () => {
  const user = userEvent.setup();
  render(<Companion />);
  const dock = within(await screen.findByRole("main", { name: "Dock do Mutira" }));
  const shortcut = await dock.findByRole("button", { name: bot.name });
  await user.click(shortcut);
  const editor = await dock.findByRole("textbox", { name: "Mensagem para Construtor" });
  await waitFor(() => expect(editor).toHaveFocus());
  await user.keyboard("Rascunho");
  expect(editor).toHaveValue("Rascunho");

  broadcast("companion:collapse-request", null);
  await waitFor(() => expect(invoke).toHaveBeenLastCalledWith("set_companion_expanded", { expanded: false }));
  expect(dock.queryByRole("region", { name: "Conversa no dock" })).not.toBeInTheDocument();
  expect(shortcut).toBeVisible();
  expect(shortcut).toHaveAttribute("aria-pressed", "false");

  await user.click(shortcut);
  const reopened = await dock.findByRole("textbox", { name: "Mensagem para Construtor" });
  expect(reopened).toHaveValue("Rascunho");
  await waitFor(() => expect(reopened).toHaveFocus());
  await user.keyboard("{Escape}");
  expect(dock.queryByRole("region", { name: "Conversa no dock" })).not.toBeInTheDocument();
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
  expect(await screen.findByRole("img", { name: "De olho · Construtor" })).toBeVisible();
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

it("clears a delivery read in the app while keeping newer replies and other chats on the dock", async () => {
  preferences.targets.push({ kind: "group", id: group.id });
  render(<Companion />);
  const shortcut = await screen.findByRole("button", { name: bot.name });
  const team = screen.getByRole("button", { name: "Equipe, em execução" });
  const unread = { conversationId: bot.conversationId, revision: 4, delivery: true, sender: bot, preview: "Artefato pronto · Cartão postal" };
  broadcast("companion:bot-reply", unread);
  broadcast("companion:bot-reply", { conversationId: group.conversationId, revision: 4 });
  expect(shortcut).toHaveAccessibleName("Construtor, entrega concluída de Construtor");
  expect(shortcut).toHaveAccessibleDescription("Artefato pronto · Cartão postal");

  broadcast("companion:conversation-read", { conversationId: bot.conversationId, revision: 3 });
  expect(shortcut).toHaveAccessibleDescription("Artefato pronto · Cartão postal");
  broadcast("companion:conversation-read", { conversationId: bot.conversationId, revision: 4 });
  expect(shortcut).toHaveAccessibleName("Construtor");
  expect(team).toHaveAccessibleName("Equipe, em execução, nova resposta");
  expect(screen.queryByRole("region", { name: "Conversa no dock" })).not.toBeInTheDocument();

  broadcast("companion:bot-reply", unread);
  expect(shortcut).toHaveAccessibleName("Construtor");
  broadcast("companion:bot-reply", { ...unread, revision: 5, delivery: false, preview: "Terminou de salvar." });
  broadcast("companion:conversation-read", { conversationId: bot.conversationId, revision: 4 });
  expect(shortcut).toHaveAccessibleName("Construtor, nova resposta de Construtor");
  expect(shortcut).toHaveAccessibleDescription("Terminou de salvar.");
});

it("shows a read-only delivery and opens the full conversation from the quick-chat header", async () => {
  const user = userEvent.setup();
  const turn = savedTurn();
  const file = { id: "image", conversationId: bot.conversationId, name: "praia.png", size: 10, mime: "image/png", kind: "image" as const };
  const artifact = { id: "postcard", title: "Cartão postal", filename: "index.html", mime: "text/html", size: 10, revision: 1, updatedAt: 10 };
  chatFixture = { ...emptyChat(bot.conversationId), history: { start: 9, total: 10 }, turns: [{
    ...turn, botSpeaker: bot, parts: [{ type: "text", text: turn.user }, { type: "attachment", attachment: { ...file, id: "attachment", name: "original.png" } }],
    steps: [{ ...turn.steps[0], text: "Veja o [resultado](https://example.com).\n\n```js\nconsole.log('teste')\n```",
      tools: [
        { ...turn.steps[0].tools[0], name: "generate_image", output: JSON.stringify({ kind: "generated_image", accountAlias: "Teste", model: "model", text: "", images: [file] }) },
        { ...turn.steps[0].tools[0], id: "artifact", name: "artifact_publish", output: JSON.stringify({ artifact }) },
      ] }],
  }] };
  render(<Companion />);
  await user.click(await screen.findByRole("button", { name: bot.name }));
  const pane = within(await screen.findByRole("region", { name: "Conversa no dock" }));
  const bubble = within(await pane.findByRole("article", { name: `Mensagem de ${bot.name}` }));
  expect(await bubble.findByText("resultado")).toBeVisible();
  expect(bubble.getByText("console.log('teste')")).toBeVisible();
  expect(bubble.queryByRole("link")).not.toBeInTheDocument();
  expect(bubble.queryByRole("button")).not.toBeInTheDocument();
  expect(pane.getByText("original.png")).toBeVisible();
  expect(within(pane.getByRole("group", { name: "Entregas da mensagem" })).getByText("praia.png")).toBeVisible();
  expect(pane.getByText("Cartão postal")).toBeVisible();
  expect(pane.queryByRole("button", { name: /Ampliar|Reagir|detalhes|Mensagens anteriores/ })).not.toBeInTheDocument();
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  await user.click(pane.getByRole("button", { name: "Abrir conversa no Mutira" }));
  expect(invoke).toHaveBeenCalledWith("companion_open_conversation", { conversationId: bot.conversationId });
  await waitFor(() => expect(screen.queryByRole("region", { name: "Conversa no dock" })).not.toBeInTheDocument());
});

it("answers a question in the dock without showing its visual detail controls", async () => {
  const user = userEvent.setup();
  const turn = savedTurn();
  const request = { turnId: turn.id, toolId: "ask", questions: [{ id: "color", question: "Qual cor?", options: [{ label: "Azul", preview: { type: "ascii" as const, text: "Um exemplo visual" } }] }] };
  const message = { id: "question", sender: bot, recipient: { id: "human", name: "Você" }, kind: "question" as const, createdAt: turn.createdAt + 1, content: "", afterStep: 0, question: request };
  const response = { cancelled: false, answers: [{ id: "color", value: "Azul", selectedLabel: "Azul" }] };
  const initial: ChatSnapshot = { ...emptyChat(bot.conversationId), activeTurnId: turn.id, pendingQuestion: request, turns: [{ ...turn, status: "running", botSpeaker: bot, botMessages: [message] }] };
  chatFixture = initial;
  answeredChat = { ...initial, revision: 2, pendingQuestion: null, turns: [{ ...initial.turns[0], botMessages: [{ ...message, question: { ...request, closed: true, response } }] }] };
  render(<Companion />);
  await user.click(await screen.findByRole("button", { name: bot.name }));
  const question = within(await screen.findByRole("region", { name: "Perguntas do Mutira" }));
  expect(question.getByText("Qual cor?")).toBeVisible();
  expect(question.queryByRole("button", { name: "Ampliar Azul" })).not.toBeInTheDocument();
  await user.click(question.getByRole("button", { name: "Azul" }));
  await user.click(question.getByRole("button", { name: "Enviar respostas" }));
  expect(invoke).toHaveBeenCalledWith("answer_agent_question", {
    conversationId: bot.conversationId, turnId: turn.id, toolId: request.toolId, response,
  });
  const messageBubble = within(screen.getByRole("article", { name: "Pergunta de Construtor" }));
  expect(await messageBubble.findByText("Azul")).toBeVisible();
  expect(messageBubble.queryByRole("textbox")).not.toBeInTheDocument();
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
  const opening = await screen.findByRole("region", { name: "Conversa no dock" });
  expect(within(opening).getByRole("status", { name: "Carregando conversa" })).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Organizar atalhos do dock" }));
  const settings = await screen.findByRole("region", { name: "Configuração do dock" });
  expect(groupShortcut).toBeEnabled();
  await act(async () => finishOpen?.(bot.conversationId));
  expect(settings).toBeVisible();
  expect(screen.queryByRole("region", { name: "Conversa no dock" })).not.toBeInTheDocument();
  await user.click(groupShortcut);
  expect(await screen.findByRole("textbox", { name: "Mensagem para Equipe" })).toBeVisible();
});

it("routes a group message from the dock using its selected bot mention", async () => {
  const user = userEvent.setup();
  preferences.targets = [{ kind: "group", id: group.id }];
  render(<Companion />);
  await user.click(await screen.findByRole("button", { name: "Equipe, em execução" }));
  const input = await screen.findByRole("textbox", { name: "Mensagem para Equipe" });
  await user.type(input, "Já viu o plano?");
  await user.click(screen.getByRole("button", { name: "Mencionar bot" }));
  await user.click(await screen.findByRole("menuitem", { name: "Revisora" }));
  expect(input).toHaveValue('@"Revisora" Já viu o plano?');
  await user.click(screen.getByRole("button", { name: "Enviar mensagem" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("start_agent_turn", expect.objectContaining({
    conversationId: group.conversationId, content: '@"Revisora" Já viu o plano?',
  })));
});

it("distinguishes participants and keeps the latest named reply and reaction feedback on the group shortcut", async () => {
  preferences.targets = [{ kind: "group", id: group.id }];
  activityItems = [{
    conversationId: group.conversationId, agentId: "assignment", botId: reviewer.id, botReplying: true,
    projectId: "project", projectName: group.name, title: group.name, role: reviewer.name,
    status: "running", activity: "Respondendo", durationMs: 0, activeSince: 1, updatedAt: 2,
    attentionId: "assignment", acknowledged: false, requiresConversation: false,
  }];
  render(<Companion />);
  const shortcut = await screen.findByRole("button", { name: "Equipe, em execução" });
  await waitFor(() => expect(shortcut.querySelector('[data-shape="star"]')).toHaveAttribute("data-motion", "replying"));
  expect(shortcut.querySelector('[data-shape="round"]')).toHaveAttribute("data-motion", "idle");
  act(() => {
    callbacks.get("companion:bot-reply")?.({ event: "companion:bot-reply", id: 1, payload: {
      conversationId: group.conversationId, revision: 4, sender: reviewer, preview: "Já revisei o plano.",
    } });
    for (const [emoji, actor] of [["👀", bot], ["🎉", reviewer]] as const) {
      callbacks.get("companion:bot-reaction")?.({ event: "companion:bot-reaction", id: 1, payload: { conversationId: group.conversationId, emoji, actor } });
    }
  });
  expect(shortcut).toHaveAccessibleName("Equipe, em execução, nova resposta de Revisora, Revisora reagiu com 🎉, Construtor reagiu com 👀");
  expect(shortcut).toHaveAccessibleDescription("Já revisei o plano.");
  expect(within(shortcut).getByText("+1")).toBeVisible();
});
