import { invoke } from "@tauri-apps/api/core";
import * as tauriEvents from "@tauri-apps/api/event";
import type { EventCallback } from "@tauri-apps/api/event";
import { act, fireEvent, render as renderView, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import Home from "./Home";
import { TitleBar } from "./TitleBar";
import type { ProviderAccount } from "@/core/provider-accounts";
import { populatedLibrary } from "@/test/library-fixtures";
import { emptyChat, savedTurn } from "@/test/chat-fixtures";
import { bead, projectMetrics } from "@/test/dashboard-fixtures";
import { coreFixture } from "@/test/core-fixtures";
import { DEFAULT_DESKTOP_LAYOUT } from "@/core/desktop-layout";
import { DesktopLayoutProvider } from "./DesktopLayoutProvider";
import type { FilePreview } from "@/core/project-files";
import { clearChatStore } from "@/core/chat-store";
import { defaultAppearance, type BotItem } from "@/components/bots/types";
import type { BotsSnapshot } from "@/core/bots";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));
vi.mock("@/components/files/CodeViewer", () => ({ default: ({ file }: { file: FilePreview }) => <pre aria-label={`Arquivo ${file.path}`}>{file.content}</pre> }));
vi.mock("@/components/chat/TerminalSurface", () => ({ TerminalSurface: () => <div role="application" aria-label="Terminal em execução" /> }));

const invokeMock = vi.mocked(invoke);
const accountsMock = vi.fn<() => Promise<ProviderAccount[]>>();

function render(ui: ReactNode) { return renderView(<><TitleBar /><DesktopLayoutProvider>{ui}</DesktopLayoutProvider></>); }

function groupRoster(): BotsSnapshot {
  const jarvito: BotItem = { id: "jarvito", name: "Jarvito", description: "", instructions: "", soul: "", memory: "", model: null, appearance: defaultAppearance, sectionId: null, conversationId: null, isDefault: true };
  const builder = { ...jarvito, id: "builder", name: "Construtor", isDefault: false };
  const groups = populatedLibrary().projects.map((project, index) => ({
    ...project, icon: "folder", color: "cyan", sectionId: null, adminBotId: jarvito.id,
    memberBotIds: [jarvito.id, builder.id], conversationId: `c${index + 1}`,
  }));
  return { migration: "completed", bots: [jarvito, builder], groups, sections: [] };
}

async function openProjectDetails(user: ReturnType<typeof userEvent.setup>) {
  const button = await screen.findByRole("button", { name: "Detalhes" });
  await waitFor(() => expect(button).toBeEnabled());
  // jsdom has no panel geometry; avoid the resize handle's (0, 0) hit area.
  button.focus();
  await user.keyboard("{Enter}");
}

describe("Home shell", () => {
  beforeAll(async () => {
    await import("@/components/dashboard/ProjectDashboard");
  }, 60_000);

  it("keeps navigation available in a narrow empty library without reserving an inspector", async () => {
    vi.stubGlobal("innerWidth", 768);
    const snapshot = populatedLibrary();
    snapshot.projects = [];
    snapshot.conversations = [];
    snapshot.selection.projectId = null;
    snapshot.selection.conversationId = null;
    const original = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation((command, args, options) => command === "get_library_snapshot" ? Promise.resolve(snapshot) : original(command, args, options));
    render(<Home />);
    expect(await screen.findByText("Seu próximo projeto começa aqui")).toBeVisible();
    expect(screen.getByRole("button", { name: "Recolher barra lateral" })).toHaveAttribute("aria-expanded", "true");
    expect(screen.queryByRole("button", { name: "Inspector" })).not.toBeInTheDocument();
  });

  it("opens the group goal above the chat workspace while keeping the tabs and composer mounted", async () => {
    const user = userEvent.setup();
    const original = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation((command, args, options) => command === "subscribe_chat"
      ? Promise.resolve({ ...emptyChat(), turns: [{ ...savedTurn(), tasks: [{ id: "review", title: "Revisar a entrega", status: "pending" }] }] })
      : original(command, args, options));
    render(<Home initialBots={groupRoster()} />);

    const trigger = await screen.findByRole("button", { name: /^Meta da conversa/ });
    const chat = screen.getByRole("main", { name: "Conversa" });
    const tab = within(chat).getByRole("tab", { name: "Chat" });
    const composer = await within(chat).findByRole("textbox", { name: "Mensagem" });
    await user.click(trigger);

    const goal = await screen.findByRole("region", { name: "Andamento da meta" });
    const overlay = trigger.closest('[data-slot="conversation-island-overlay"]');
    expect(overlay).toHaveClass("absolute");
    expect(overlay).toContainElement(goal);
    expect(chat).not.toContainElement(goal);
    expect(within(chat).getByRole("tab", { name: "Chat" })).toBe(tab);
    expect(within(chat).getByRole("textbox", { name: "Mensagem" })).toBe(composer);
  });

  it("brings edited context to the group and deletes only a confirmed individual session", async () => {
    const user = userEvent.setup();
    const original = invokeMock.getMockImplementation()!;
    const roster = groupRoster();
    roster.groups[0].memberBotIds = [roster.bots[0].id];
    roster.bots.push({ ...roster.bots[1], id: "local-reviewer", name: "Revisor local", scopeProjectId: "p1" });
    roster.bots.push({ ...roster.bots[1], id: "other-writer", name: "Redator de outro grupo", scopeProjectId: roster.groups[1].id });
    const group = roster.groups[0];
    const formerChat = { id: "project-builder", projectId: "p1", title: "Nova conversa", createdAt: 2 };
    let privateChat = formerChat;
    const turn = savedTurn();
    let library = populatedLibrary();
    let hasPrivateTab = false;
    const botsSnapshot = () => ({ ...roster, groups: [{ ...group, botChats: hasPrivateTab ? [{ botId: "builder", conversationId: privateChat.id, open: true }] : [] }, roster.groups[1]] });
    invokeMock.mockImplementation(async (command, args, options) => {
      if (command === "get_library_snapshot") return library;
      if (command === "get_bots_snapshot") return botsSnapshot();
      if (command === "open_project_bot_chat") {
        if (!library.conversations.some(item => item.id === privateChat.id)) library = { ...library, conversations: [...library.conversations, privateChat] };
        hasPrivateTab = true;
        return botsSnapshot();
      }
      if (command === "delete_library_item") {
        hasPrivateTab = false;
        library = { ...library, conversations: library.conversations.filter(item => item.id !== privateChat.id), selection: { ...library.selection, conversationId: "c1" } };
        privateChat = { ...formerChat, id: "new-project-builder" };
        return library;
      }
      if (command === "select_library_item") {
        const { id } = (args as { target: { id: string } }).target;
        library = { ...library, selection: { ...library.selection, conversationId: id } };
        return library;
      }
      if (command === "subscribe_chat") {
        const { conversationId } = args as { conversationId: string };
        return conversationId === formerChat.id ? { ...emptyChat(conversationId), turns: [turn] } : emptyChat(conversationId);
      }
      return original(command, args, options);
    });
    render(<Home initialBots={roster} />);

    const groupComposer = await screen.findByRole("textbox", { name: "Mensagem" });
    groupComposer.focus();
    await user.paste("Meu rascunho do grupo");
    const openBuilder = async () => {
      const open = screen.getByRole("button", { name: "Abrir chat individual" });
      expect(open).toBeEnabled();
      open.focus();
      await user.keyboard("{Enter}");
      expect(await screen.findByRole("menuitem", { name: "Revisor local" })).toBeVisible();
      expect(screen.queryByRole("menuitem", { name: "Redator de outro grupo" })).not.toBeInTheDocument();
      await user.click(await screen.findByRole("menuitem", { name: "Construtor" }));
      await waitFor(() => expect(screen.getByRole("tab", { name: "Construtor" })).toHaveAttribute("aria-selected", "true"));
    };
    await openBuilder();
    expect(invokeMock).toHaveBeenCalledWith("open_project_bot_chat", { projectId: "p1", botId: "builder" });
    expect(await screen.findByText("Leia o README")).toBeVisible();
    expect(await screen.findByRole("textbox", { name: "Mensagem" })).not.toHaveTextContent("Meu rascunho do grupo");
    expect(screen.getByRole("tab", { name: "Kanban" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Abrir terminais" })).toBeVisible();

    await user.click(screen.getByRole("button", { name: /^Detalhes do bot Construtor/ }));
    const details = await screen.findByRole("complementary", { name: `Detalhes de ${group.name}` });
    await user.click(await within(details).findByRole("button", { name: "Bots" }));
    expect(within(details).getByRole("button", { name: `Editar ${roster.bots[0].name}` })).toBeVisible();
    await user.click(screen.getByRole("button", { name: /^Detalhes do bot Construtor/ }));

    await user.click(screen.getByRole("button", { name: "Continuar no grupo" }));
    const summary = await screen.findByRole("textbox", { name: "Contexto para o grupo" });
    expect((summary as HTMLTextAreaElement).value).toContain("O projeto usa **Tauri**.");
    await user.clear(summary);
    await user.paste("Vamos continuar a revisão do README.");
    await user.click(screen.getByRole("button", { name: "Abrir chat do grupo" }));
    await waitFor(() => expect(screen.getByRole("tab", { name: "Chat" })).toHaveAttribute("aria-selected", "true"));
    const draft = await screen.findByRole("textbox", { name: "Mensagem" });
    expect(draft).toHaveTextContent("Meu rascunho do grupo");
    expect(draft).toHaveTextContent("Vamos continuar a revisão do README.");
    expect(screen.queryByText("Leia o README")).not.toBeInTheDocument();
    expect(invokeMock.mock.calls.some(([command]) => command === "start_agent_turn")).toBe(false);

    await user.click(screen.getByRole("tab", { name: "Construtor" }));
    await waitFor(() => expect(screen.getByRole("tab", { name: "Construtor" })).toHaveAttribute("aria-selected", "true"));
    await user.click(screen.getByRole("button", { name: "Fechar chat com Construtor" }));
    let confirmation = await screen.findByRole("alertdialog", { name: "Fechar chat com Construtor?" });
    expect(confirmation).toHaveTextContent("a sessão e o histórico desta conversa serão excluídos");
    await user.click(within(confirmation).getByRole("button", { name: "Cancelar" }));
    expect(screen.getByRole("tab", { name: "Construtor" })).toHaveAttribute("aria-selected", "true");
    expect(invokeMock.mock.calls.some(([command]) => command === "delete_library_item")).toBe(false);
    await user.click(screen.getByRole("button", { name: "Fechar chat com Construtor" }));
    confirmation = await screen.findByRole("alertdialog", { name: "Fechar chat com Construtor?" });
    await user.click(within(confirmation).getByRole("button", { name: "Excluir sessão" }));
    expect(invokeMock).toHaveBeenCalledWith("delete_library_item", { target: { kind: "conversation", id: formerChat.id }, confirmed: true });
    await waitFor(() => expect(screen.queryByRole("tab", { name: "Construtor" })).not.toBeInTheDocument());
    expect(screen.getByRole("tab", { name: "Chat" })).toHaveAttribute("aria-selected", "true");
    await openBuilder();
    expect(await screen.findByRole("region", { name: "Nova conversa" })).toBeVisible();
    expect(screen.queryByText("Leia o README")).not.toBeInTheDocument();
  });

  it("edits a group-scoped bot from the group roster without opening an individual chat", async () => {
    const user = userEvent.setup();
    const roster = groupRoster();
    const [group, otherGroup] = roster.groups;
    const bot = { ...roster.bots[1], scopeProjectId: group.id };
    const otherBot = { ...bot, id: "other-builder", name: "Redator de outro grupo", scopeProjectId: otherGroup.id };
    roster.bots = [roster.bots[0], bot, otherBot];
    otherGroup.memberBotIds = [otherGroup.adminBotId, otherBot.id];
    const renamed = "Revisor local";
    let snapshot = roster;

    const original = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation(async (command, args, options) => {
      if (command === "get_bots_snapshot") return snapshot;
      if (command === "save_bot") {
        snapshot = { ...roster, bots: roster.bots.map(item => item.id === bot.id ? { ...bot, name: renamed } : item) };
        return snapshot;
      }
      return original(command, args, options);
    });
    render(<Home initialBots={roster} />);

    const composer = await screen.findByRole("textbox", { name: "Mensagem" });
    await user.click(screen.getByRole("button", { name: `Detalhes do grupo ${group.name}` }));
    const details = await screen.findByRole("complementary", { name: `Detalhes de ${group.name}` });
    await user.click(await within(details).findByRole("button", { name: "Bots" }));
    const members = within(details).getByRole("list", { name: "Bots do grupo" });
    expect(within(members).getByText("Administrador · Global")).toBeVisible();
    expect(within(members).getByText("Só neste grupo")).toBeVisible();
    expect(within(members).queryByText(otherBot.name)).not.toBeInTheDocument();
    await user.click(within(members).getByRole("button", { name: `Editar ${bot.name}` }));

    const editor = await screen.findByRole("dialog", { name: "Editar bot" });
    const name = within(editor).getByRole("textbox", { name: "Nome" });
    expect(name).toHaveValue(bot.name);
    expect(within(editor).getByRole("combobox", { name: "Escopo do bot" })).toHaveTextContent(group.name);
    await user.clear(name);
    await user.type(name, renamed);
    await user.click(within(editor).getByRole("button", { name: "Salvar" }));

    const save = invokeMock.mock.calls.find(([command]) => command === "save_bot")?.[1];
    expect(save).toMatchObject({ bot: { id: bot.id, name: renamed } });
    expect(save).not.toHaveProperty("bot.scope");
    expect(await within(members).findByRole("button", { name: `Editar ${renamed}` })).toBeVisible();
    expect(screen.getByRole("textbox", { name: "Mensagem" })).toBe(composer);
    expect(invokeMock.mock.calls.some(([command]) => command === "open_project_bot_chat" || command === "open_bot_conversation")).toBe(false);

    await user.click(within(details).getByRole("button", { name: "Gerenciar participantes" }));
    const membership = await screen.findByRole("dialog", { name: "Editar grupo" });
    expect(within(membership).getByRole("button", { name: "Criar bot neste grupo" })).toBeVisible();
  });

  it("keeps Kanban beside Chat and opens the options without loading the old group dashboard", async () => {
    const user = userEvent.setup();
    const original = invokeMock.getMockImplementation()!;
    const roster = groupRoster();
    let library = populatedLibrary();
    invokeMock.mockImplementation(async (command, args, options) => {
      if (command === "get_bots_snapshot") return roster;
      if (command === "get_library_snapshot") return library;
      if (command === "get_project_beads") {
        const projectId = (args as { projectId: string }).projectId;
        return [bead({ title: projectId === "p1" ? "Validar Jarvis" : "Outra entrega" })];
      }
      if (command === "open_bot_conversation") return "c2";
      if (command === "select_library_item") {
        library = { ...library, selection: { workspaceId: "w2", projectId: "p2", conversationId: "c2" } };
        return library;
      }
      if (command === "subscribe_chat") return emptyChat((args as { conversationId: string }).conversationId);
      return original(command, args, options);
    });
    render(<Home initialBots={roster} />);
    const composer = await screen.findByRole("textbox", { name: "Mensagem" });
    const tabs = screen.getByRole("tablist", { name: "Abas da conversa e de artefatos" });
    expect(within(tabs).getAllByRole("tab").map(tab => tab.textContent)).toEqual(["Chat", "Kanban"]);
    expect(within(tabs).getByRole("tab", { name: "Kanban" })).not.toHaveAttribute("aria-describedby");
    await user.click(screen.getByRole("button", { name: "Detalhes do grupo Jarvis" }));
    const details = await screen.findByRole("complementary", { name: "Detalhes de Jarvis" });
    expect(await within(details).findByRole("navigation", { name: "Opções do grupo" })).toBeVisible();
    expect(within(details).queryByRole("tab")).not.toBeInTheDocument();
    expect(invokeMock).not.toHaveBeenCalledWith("get_project_metrics", expect.anything());

    composer.focus();
    await user.paste("Rascunho da entrega");
    await user.click(within(tabs).getByRole("tab", { name: "Kanban" }));
    expect(await screen.findByRole("button", { name: "Tarefa: Validar Jarvis" })).toBeVisible();
    expect(invokeMock).toHaveBeenCalledWith("get_project_beads", { projectId: "p1" });
    await user.click(within(tabs).getByRole("tab", { name: "Chat" }));
    expect(screen.getByRole("textbox", { name: "Mensagem" })).toBe(composer);
    expect(composer).toHaveTextContent("Rascunho da entrega");
    await user.click(within(tabs).getByRole("tab", { name: "Kanban" }));

    await user.click(screen.getByRole("button", { name: /Outro projeto/ }));
    const newTabs = await screen.findByRole("tablist", { name: "Abas da conversa e de artefatos" });
    expect(within(newTabs).getByRole("tab", { name: "Chat" })).toHaveAttribute("aria-selected", "true");
    await user.click(within(newTabs).getByRole("tab", { name: "Kanban" }));
    expect(await screen.findByRole("button", { name: "Tarefa: Outra entrega" })).toBeVisible();
    expect(invokeMock).toHaveBeenCalledWith("get_project_beads", { projectId: "p2" });
    expect(screen.queryByRole("button", { name: "Tarefa: Validar Jarvis" })).not.toBeInTheDocument();
  }, 15_000);

  it("opens and hides shared terminals from the composer without ending the session", async () => {
    const user = userEvent.setup();
    const terminal = { id: "shell", projectId: "p1", conversationId: null, title: "Shell compartilhado", cwd: "/project", pid: 1, startedAt: 1, endedAt: null, exitCode: null, status: "running", origin: "user" };
    const original = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation((command, args, options) => command === "list_project_terminals"
      ? Promise.resolve([terminal])
      : original(command, args, options));
    render(<Home initialBots={groupRoster()} />);

    const launcher = await screen.findByRole("button", { name: "Abrir terminais" });
    expect(screen.getByRole("button", { name: "Mencionar bot" }).nextElementSibling).toBe(launcher);
    expect(launcher).toHaveAttribute("aria-expanded", "false");
    expect(invokeMock).not.toHaveBeenCalledWith("list_project_terminals", expect.anything());

    await user.click(launcher);
    const panel = screen.getByRole("complementary", { name: "Painel de terminais" });
    expect(await within(panel).findByRole("tab", { name: "Shell compartilhado" })).toBeVisible();
    expect(launcher).toHaveAttribute("aria-expanded", "true");
    expect(invokeMock).toHaveBeenCalledWith("list_project_terminals", { projectId: "p1" });
    await user.click(screen.getByRole("tab", { name: "Kanban" }));
    await waitFor(() => expect(panel).not.toBeVisible());
    await user.click(screen.getByRole("tab", { name: "Chat" }));
    expect(panel).toBeVisible();

    await user.click(within(panel).getByRole("button", { name: "Fechar painel de terminais" }));
    expect(launcher).toHaveFocus();
    expect(launcher).toHaveAttribute("aria-expanded", "false");
    expect(invokeMock).not.toHaveBeenCalledWith("close_project_terminal", expect.anything());
    await user.click(launcher);
    expect(await within(panel).findByRole("tab", { name: "Shell compartilhado" })).toBeVisible();
    expect(invokeMock).not.toHaveBeenCalledWith("create_project_terminal", expect.anything());
  }, 15_000);

  it("preserves the draft and model controls through portrait and landscape window resizes", async () => {
    const user = userEvent.setup();
    render(<Home />);
    const field = await screen.findByRole("textbox", { name: "Mensagem" });
    field.focus();
    await user.paste("Meu rascunho continua disponível ao redimensionar a janela.");
    for (const width of [768, 600, 1440, 768]) {
      vi.stubGlobal("innerWidth", width);
      act(() => window.dispatchEvent(new Event("resize")));
      expect(field).toHaveTextContent("Meu rascunho continua disponível ao redimensionar a janela.");
      expect(screen.getByRole("button", { name: "Enviar mensagem" })).toBeInTheDocument();
    }
    screen.getByRole("button", { name: "Selecionar modelo de IA" }).focus();
    await user.keyboard("{Enter}");
    expect(await screen.findByRole("menu")).toBeVisible();
    await user.keyboard("{Escape}");
    expect(invokeMock.mock.calls.some(([command]) => command === "start_agent_turn")).toBe(false);
  });

  it("keeps the wordmark beside the sidebar toggle and reserves the sidebar for bots and groups", async () => {
    const user = userEvent.setup();
    render(<Home initialBots={groupRoster()} />);

    const sidebar = await screen.findByRole("navigation", { name: "Bots e grupos" });
    const bar = within(screen.getByRole("banner", { name: "Barra superior" }));
    const toggle = bar.getByRole("button", { name: "Recolher barra lateral" });
    const logo = bar.getByRole("img", { name: "Mutira" });
    expect(toggle.compareDocumentPosition(logo) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(logo).toBeVisible();
    expect(within(sidebar).queryByRole("img", { name: "Mutira" })).not.toBeInTheDocument();
    expect(within(sidebar).getAllByRole("button")[0]).toHaveTextContent("Bot principal");

    await user.click(toggle);
    expect(bar.getByRole("button", { name: "Abrir barra lateral" })).toBe(toggle);
    expect(logo).toBeVisible();

    await user.click(toggle);
    expect(sidebar).toBeVisible();
    expect(bar.getByRole("img", { name: "Mutira" })).toBe(logo);
  });

  it("moves navigation into the titlebar and closes the current panel before opening another", async () => {
    const user = userEvent.setup();
    render(<Home />);
    const composer = await screen.findByRole("textbox", { name: "Mensagem" });
    const bar = screen.getByRole("banner", { name: "Barra superior" });
    const left = within(bar).getByRole("button", { name: "Recolher barra lateral" });
    const logo = within(bar).getByRole("img", { name: "Mutira" });
    expect(left.compareDocumentPosition(logo) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(within(screen.getByRole("main", { name: "Conversa" })).queryByRole("heading", { name: "Primeira conversa" })).not.toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Chat" })).toBeVisible();
    const github = within(bar).getByRole("button", { name: "GitHub" });
    const explorer = within(bar).getByRole("button", { name: "Explorer" });
    expect(document.getElementById("inspector-panel-content")).toHaveAttribute("aria-hidden", "true");
    await user.click(github);
    await waitFor(() => expect(github).toHaveAttribute("aria-pressed", "true"));
    await user.click(explorer);
    expect(document.getElementById("inspector-panel-content")).toHaveAttribute("aria-hidden", "true");
    await waitFor(() => expect(explorer).toHaveAttribute("aria-pressed", "true"));
    expect(github).toHaveAttribute("aria-pressed", "false");
    expect(composer).toBeInTheDocument();
    await user.click(explorer);
    await waitFor(() => expect(document.getElementById("inspector-panel-content")).toHaveAttribute("aria-hidden", "true"));
    expect(explorer).toHaveAttribute("aria-pressed", "false");
  });
  it("preserves the draft in the global chat after changing its folder", async () => {
    const user = userEvent.setup();
    const snapshot = populatedLibrary();
    snapshot.conversations[0].projectId = null;
    snapshot.selection.projectId = null;
    snapshot.globalDirectory = "C:/Global A";
    const libraryChanged = new Set<EventCallback<unknown>>();
    const original = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation(async (command, args, options) => command === "get_library_snapshot" ? structuredClone(snapshot) : original(command, args, options));
    vi.spyOn(tauriEvents, "listen").mockImplementation(async (event, handler) => {
      const callback = handler as EventCallback<unknown>;
      if (event === "library:changed") libraryChanged.add(callback);
      return () => { libraryChanged.delete(callback); };
    });
    render(<Home />);
    const field = await screen.findByRole("textbox", { name: "Mensagem" });
    field.focus(); await user.paste("Rascunho global preservado");
    const reads = invokeMock.mock.calls.filter(([command]) => command === "get_library_snapshot").length;
    snapshot.globalDirectory = "C:/Global B";
    await act(async () => [...libraryChanged].forEach(callback => callback({ event: "library:changed", id: 1, payload: null })));
    await waitFor(() => expect(invokeMock.mock.calls.filter(([command]) => command === "get_library_snapshot").length).toBeGreaterThan(reads));
    expect(screen.queryByRole("button", { name: "Explorer" })).not.toBeInTheDocument();
    expect(await screen.findByRole("textbox", { name: "Mensagem" })).toHaveTextContent("Rascunho global preservado");
  });
  it("opens a global chat even when the selected space has no projects", async () => {
    const snapshot = populatedLibrary();
    snapshot.projects = [];
    snapshot.conversations = [{ id: "c1", projectId: null, title: "Global sem projeto", createdAt: 1 }];
    snapshot.selection.projectId = null;
    const original = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation(async (command, args, options) => command === "get_library_snapshot" ? snapshot : original(command, args, options));
    render(<Home />);
    expect(await screen.findByRole("button", { name: "Global sem projeto" })).toBeVisible();
    expect(screen.queryByRole("heading", { name: "Nenhum projeto" })).not.toBeInTheDocument();
    expect(await screen.findByRole("textbox", { name: "Mensagem" })).toBeVisible();
  });
  it("keeps saved Fast chats valid until refreshed capabilities confirm incompatibility", async () => {
    const user = userEvent.setup();
    const account: ProviderAccount = { alias: "work", providerKind: "openai-codex", enabled: true, createdAt: 1, email: null, accountType: "personal", modelsAvailable: true, modelsStale: true, models: [{ id: "gpt-test", name: "GPT Test", reasoningLevels: ["high"], defaultReasoningLevel: "high" }] };
    accountsMock.mockResolvedValueOnce([account]).mockResolvedValueOnce([{ ...account, modelsStale: false }]);
    const turn = savedTurn();
    turn.options = { ...turn.options, account: account.alias, model: "gpt-test", reasoning: "high", serviceTier: "priority" };
    const original = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation(async (command, args, options) => {
      if (command === "subscribe_chat") return { ...emptyChat(), turns: [turn] };
      if (command === "get_chat_agent_models") return { "standard/builder": turn.options };
      if (command === "get_provider_model_references") return { references: [], bindings: [] };
      return original(command, args, options);
    });
    render(<Home />);
    const picker = await screen.findByRole("button", { name: "Selecionar modelo de IA" });
    await waitFor(() => expect(picker).toHaveTextContent("GPT Test · Alto · Fast"));
    expect(picker).not.toHaveAttribute("aria-invalid", "true");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    screen.getByRole("button", { name: "Selecionar modelo de IA" }).focus();
    await user.keyboard("{Enter}");
    await user.click(await screen.findByRole("menuitem", { name: "Atualizar lista de modelos" }));
    await user.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Atualizar modelos" }));
    await waitFor(() => expect(picker).toHaveTextContent("Fast indisponível"));
    expect(picker).toHaveAttribute("aria-invalid", "true");
    expect(screen.getByRole("alert")).toHaveTextContent("Selecione Normal");
  }, 15_000);
  it("opens native settings while leaving the conversation and its draft available", async () => {
    vi.stubGlobal("__TAURI_INTERNALS__", {});
    const original = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation(async (command, args, options) => command === "open_auxiliary_window" ? undefined : original(command, args, options));
    const user = userEvent.setup();
    render(<Home />);
    const field = await screen.findByRole("textbox", { name: "Mensagem" });
    field.focus();
    await user.paste("Continue daqui");
    await user.click(await screen.findByRole("button", { name: "Configurações" }));
    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith("open_auxiliary_window", { kind: "settings" }));
    expect(screen.queryByRole("dialog", { name: "Configurações" })).not.toBeInTheDocument();
    expect(field).toHaveTextContent("Continue daqui");
  });
  it.each(["openai-codex", "opencode-go"])("reloads %s models from the composer without reconnecting the account", async providerKind => {
    const user = userEvent.setup();
    const account: ProviderAccount = { alias: `${providerKind}-pessoal`, providerKind, enabled: true, createdAt: 1, email: null, accountType: "personal", modelsAvailable: true, models: [{ id: "old", name: "Antigo", reasoningLevels: [], defaultReasoningLevel: null }] };
    accountsMock.mockResolvedValueOnce([account]).mockResolvedValueOnce([{ ...account, models: [{ id: "gpt-6-sol", name: "GPT 6 Sol", reasoningLevels: ["high"], defaultReasoningLevel: "high" }] }]);
    render(<Home />);
    const selector = await screen.findByRole("button", { name: "Selecionar modelo de IA" });
    await waitFor(() => expect(selector).toBeEnabled());
    screen.getByRole("button", { name: "Selecionar modelo de IA" }).focus();
    await user.keyboard("{Enter}");
    const reload = await screen.findByRole("menuitem", { name: "Atualizar lista de modelos" });
    await waitFor(() => expect(reload).toBeEnabled());
    await user.click(reload);
    await user.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Atualizar modelos" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Selecionar modelo de IA" })).toHaveTextContent("GPT 6 Sol"));
    expect(accountsMock).toHaveBeenCalledTimes(2);
    expect(invokeMock).not.toHaveBeenCalledWith("reauthorize_provider_account", expect.anything());
  }, 15_000); // Full-shell startup and menu interaction need the same CI budget as navigation.
  it("keeps the composer and changed files without a publish shortcut when GitHub is configured", async () => {
    const user = userEvent.setup();
    const chat = { ...emptyChat(), turns: [savedTurn()] };
    const original = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation(async (command, args, options) => {
      if (command === "subscribe_chat" || command === "start_agent_turn") return chat;
      if (command === "get_agent_models") return { "publication/github": { account: "openai-codex-economico", model: "gpt-5.6-luna", reasoning: "medium" } };
      if (command === "get_agent_file_changes") return [{ path: "src/main.ts", additions: 1, deletions: 0, base: "conversation" }];
      return original(command, args, options);
    });
    render(<Home />);
    await user.click(await screen.findByRole("button", { name: "Explorer" }));
    await user.click(await screen.findByRole("button", { name: /Arquivos alterados/ }));
    expect(await screen.findByRole("button", { name: "Alterações em src/main.ts" })).toBeVisible();
    expect(screen.getByRole("textbox", { name: "Mensagem" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Publicar" })).not.toBeInTheDocument();
    expect(invokeMock).not.toHaveBeenCalledWith("start_agent_turn", expect.anything());
  });
  it("keeps independent drafts through dashboard and project navigation", async () => {
    const user = userEvent.setup();
    let library = populatedLibrary();
    const original = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation(async (command, args, options) => {
      if (command === "get_library_snapshot") return library;
      if (command === "get_project_metrics") return projectMetrics();
      if (command === "get_core_status") return coreFixture();
      if (command === "subscribe_chat") return emptyChat((args as { conversationId: string }).conversationId);
      if (command === "select_library_item") {
        const { target } = args as { target: { kind: string; id: string } };
        const workspaceId = target.id === "c2" || target.id === "p2" ? "w2" : "w1";
        library = { ...library, selection: { workspaceId, projectId: workspaceId === "w2" ? "p2" : "p1", conversationId: target.kind === "project" ? null : workspaceId === "w2" ? "c2" : "c1" } };
        return library;
      }
      return original(command, args, options);
    });
    render(<Home />);
    const field = await screen.findByRole("textbox", { name: "Mensagem" });
    field.focus(); await user.paste("Rascunho pessoal");
    await openProjectDetails(user);
    expect(
      await screen.findByRole("tab", { name: /Kanban/ }, { timeout: 12_000 }),
    ).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Primeira conversa" }));
    expect(await screen.findByRole("textbox", { name: "Mensagem" })).toHaveTextContent("Rascunho pessoal");
    const openChat = async (project: string, title: string) => {
      if (!screen.queryByRole("button", { name: title })) {
        fireEvent.click(screen.getByRole("button", { name: project }));
      }
      const chat = () => screen.getByRole("button", { name: title });
      await waitFor(() => expect(chat()).toBeEnabled());
      fireEvent.click(chat());
      await waitFor(() => expect(chat()).toHaveAttribute("aria-current", "page"));
    };
    await openChat("Outro projeto", "Conversa do trabalho");
    const work = await screen.findByRole("textbox", { name: "Mensagem" });
    expect(work).not.toHaveTextContent("Rascunho pessoal");
    work.focus(); await user.paste("Rascunho trabalho");
    await openChat("Jarvis", "Primeira conversa");
    expect(await screen.findByRole("textbox", { name: "Mensagem" })).toHaveTextContent("Rascunho pessoal");
    await openChat("Outro projeto", "Conversa do trabalho");
    expect(await screen.findByRole("textbox", { name: "Mensagem" })).toHaveTextContent("Rascunho trabalho");
  }, 15000);
  it("opens Explorer files beside Chat while preserving the composer without a chat terminal dock, then restores Explorer", async () => {
    const user = userEvent.setup();
    accountsMock.mockResolvedValue([{ alias: "preview", providerKind: "openai-codex", enabled: true, createdAt: 1, email: null, accountType: "personal", modelsAvailable: true, showUsage: false, models: [{ id: "model", name: "Modelo", reasoningLevels: [], defaultReasoningLevel: null }] }]);
    const original = invokeMock.getMockImplementation()!;
    let layout = { ...DEFAULT_DESKTOP_LAYOUT };
    invokeMock.mockImplementation(async (command, args, options) => {
      if (command === "get_desktop_layout") return layout;
      if (command === "save_desktop_layout") { layout = (args as { layout: typeof layout }).layout; return; }
      if (command === "list_project_directory") return { path: "", entries: [{ name: "README.md", path: "README.md", kind: "file" }], truncated: false };
      if (command === "read_project_file") return { path: "README.md", content: "# Meu projeto", size: 13, encoding: "UTF-8" };
      return original(command, args, options);
    });
    const first = render(<DesktopLayoutProvider><Home /></DesktopLayoutProvider>);
    const composer = await screen.findByRole("textbox", { name: "Mensagem" });
    expect(composer).toHaveAttribute("contenteditable", "true");
    expect(composer).toBeVisible();
    // jsdom has no panel geometry; focus directly instead of hitting a resize
    // handle at the synthetic pointer's (0, 0) position.
    composer.focus();
    expect(composer).toHaveFocus();
    await user.paste("Rascunho preservado");
    expect(composer).toHaveTextContent("Rascunho preservado");
    expect(screen.queryByRole("application", { name: "Terminal em execução" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Abrir terminal/ })).not.toBeInTheDocument();
    expect(invokeMock).not.toHaveBeenCalledWith("list_project_directory", expect.anything());
    await user.click(screen.getByRole("button", { name: "Explorer" }));
    await user.click(await screen.findByRole("treeitem", { name: "README.md" }));
    expect(await screen.findByLabelText("Arquivo README.md")).toHaveTextContent("# Meu projeto");
    expect(screen.queryByRole("application", { name: "Terminal em execução" })).not.toBeInTheDocument();
    expect(composer).not.toBeVisible();
    await user.click(screen.getByRole("tab", { name: "Chat" }));
    expect(screen.getByRole("textbox", { name: "Mensagem" })).toBe(composer);
    expect(composer).toHaveTextContent("Rascunho preservado");
    await waitFor(() => expect(layout.inspectorTab).toBe("explorer"));
    first.unmount();
    render(<DesktopLayoutProvider><Home /></DesktopLayoutProvider>);
    expect(await screen.findByRole("treeitem", { name: "README.md" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Explorer" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("tab", { name: "README.md" })).toBeVisible();
  }, 15_000);
  it("reopens the same project terminals after switching chats without creating or closing processes", async () => {
    const user = userEvent.setup();
    let library = populatedLibrary();
    library.conversations.push({ id: "c3", projectId: "p1", title: "Outro chat", createdAt: 3 });
    const original = invokeMock.getMockImplementation()!;
    const terminals = [
      { id: "shell", projectId: "p1", conversationId: null, title: "Shell compartilhado", command: null, cwd: "/project", pid: 1, startedAt: 1, endedAt: null, exitCode: null, status: "running", origin: "user" },
      { id: "service", projectId: "p1", conversationId: "c1", title: "Vite", command: "bun run dev", cwd: "/project", pid: 2, startedAt: 2, endedAt: null, exitCode: null, status: "running", origin: "agent" },
    ];
    invokeMock.mockImplementation(async (command, args, options) => {
      if (command === "get_library_snapshot") return library;
      if (command === "get_project_metrics") return projectMetrics();
      if (command === "get_core_status") return coreFixture();
      if (command === "list_project_terminals") return terminals;
      if (command === "read_project_terminal") return { terminal: terminals.find(item => item.id === (args as { id: string }).id), output: "Servidor pronto", revision: 1, truncated: false };
      if (command === "subscribe_chat") return emptyChat((args as { conversationId: string }).conversationId);
      if (command === "select_library_item") {
        const { target } = args as { target: { kind: string; id: string } };
        library = { ...library, selection: { workspaceId: "w1", projectId: "p1", conversationId: target.kind === "project" ? null : target.id } };
        return library;
      }
      return original(command, args, options);
    });
    render(<Home />);
    await screen.findByRole("textbox", { name: "Mensagem" });
    await openProjectDetails(user);
    await user.click(await screen.findByRole("tab", { name: /^Terminais/ }));
    expect(await screen.findByRole("tab", { name: /Shell compartilhado/ })).toBeVisible();
    expect(screen.getByRole("tab", { name: /Vite/ })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Outro chat" }));
    await screen.findByRole("textbox", { name: "Mensagem" });
    expect(screen.queryByRole("application", { name: "Terminal em execução" })).not.toBeInTheDocument();
    await openProjectDetails(user);
    await user.click(await screen.findByRole("tab", { name: /^Terminais/ }));
    expect(await screen.findByRole("tab", { name: /Shell compartilhado/ })).toBeVisible();
    expect(screen.getByRole("tab", { name: /Vite/ })).toBeVisible();
    expect(invokeMock).toHaveBeenCalledWith("list_project_terminals", { projectId: "p1" });
    expect(invokeMock).not.toHaveBeenCalledWith("create_project_terminal", expect.anything());
    expect(invokeMock).not.toHaveBeenCalledWith("close_project_terminal", expect.anything());
  }, 15_000);
  it("updates the project terminal badge as terminal tabs open and close", async () => {
    const library = populatedLibrary();
    library.selection.conversationId = null;
    let activity = [{ projectId: "p1", count: 2 }, { projectId: "p2", count: 4 }];
    let changed: EventCallback<unknown> = () => {};
    vi.spyOn(tauriEvents, "listen").mockImplementation(async (event, callback) => {
      if (event === "terminals:changed") changed = callback;
      return () => {};
    });
    const original = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation(async (command, args, options) => {
      if (command === "get_library_snapshot") return library;
      if (command === "get_project_metrics") return projectMetrics();
      if (command === "get_core_status") return coreFixture();
      if (command === "get_terminal_activity") return activity;
      return original(command, args, options);
    });
    render(<Home />);
    const tab = await screen.findByRole("tab", { name: /^Terminais/ });
    await waitFor(() => expect(within(tab).getByText("2")).toBeVisible());
    activity = [{ projectId: "p1", count: 3 }, { projectId: "p2", count: 4 }];
    act(() => changed({ event: "terminals:changed", id: 1, payload: { projectId: "p1" } }));
    await waitFor(() => expect(within(tab).getByText("3")).toBeVisible());
    activity = [{ projectId: "p2", count: 4 }];
    act(() => changed({ event: "terminals:changed", id: 2, payload: { projectId: "p1" } }));
    await waitFor(() => expect(within(tab).getByText("0")).toBeVisible());
    expect(invokeMock).not.toHaveBeenCalledWith("list_project_terminals", expect.anything());
  });
  it("keeps project creation and settings available in an empty library", async () => {
    const snapshot = populatedLibrary(); snapshot.projects = []; snapshot.conversations = []; snapshot.selection.projectId = null; snapshot.selection.conversationId = null;
    invokeMock.mockImplementation(async (command) => {
      if (command === "get_library_snapshot") return snapshot;
      if (command === "add_project") return populatedLibrary();
      if (command === "subscribe_chat") return emptyChat();
      return [];
    });
    render(<Home />);
    await screen.findByText("Seu próximo projeto começa aqui");
    expect(screen.queryByRole("combobox", { name: "Selecionar espaço" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Configurações" })).toBeEnabled();
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
    const add = screen.getByRole("button", { name: "Adicionar projeto" });
    expect(add).toBeEnabled();
    fireEvent.click(add);
    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith("add_project", {}));
    expect(await screen.findByRole("button", { name: "Configurações" })).toBeEnabled();
    expect(screen.getByRole("complementary", { name: "Biblioteca" })).toBeVisible();
  });
  beforeEach(() => {
    clearChatStore();
    vi.restoreAllMocks();
    const bounds = HTMLElement.prototype.getBoundingClientRect;
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      return this.classList.contains("recharts-responsive-container")
        ? new DOMRect(0, 0, 640, 240)
        : bounds.call(this);
    });
    invokeMock.mockReset();
    accountsMock.mockReset().mockResolvedValue([]);
    invokeMock.mockImplementation((command, args) => {
      if (command === "get_desktop_layout") return Promise.resolve(DEFAULT_DESKTOP_LAYOUT);
      if (command === "save_desktop_layout") return Promise.resolve();
      if (command === "get_agent_models" || command === "get_chat_agent_models") return Promise.resolve({});
      if (command === "get_workflow") return Promise.resolve(null);
      if (command === "set_agent_model") {
        const selection = args as { flow: string; role: string; choice: { account: string; model: string; reasoning: string | null } };
        return Promise.resolve({ [`${selection.flow}/${selection.role}`]: selection.choice });
      }
      if (command === "set_chat_agent_model") {
        const selection = args as { key: string; choice: { account: string; model: string; reasoning: string | null } };
        return Promise.resolve({ [selection.key]: selection.choice });
      }
      if (command === "get_library_snapshot") return Promise.resolve(populatedLibrary());
      if (command === "subscribe_chat") return Promise.resolve(emptyChat());
      if (command === "get_agent_activity") return Promise.resolve([]);
      if (command === "get_terminal_activity") return Promise.resolve([]);
      if (command === "get_project_beads" || command === "get_agent_file_changes") return Promise.resolve([]);
      if (command === "list_provider_accounts" || command === "refresh_provider_models") return accountsMock();
      return Promise.reject(new Error(`Unexpected command: ${command}`));
    });
  });
  afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); });

  it("clears a direct bot chat from the profile and leaves only Artifacts in its title bar", async () => {
    const user = userEvent.setup();
    const snapshot = populatedLibrary();
    snapshot.selection.projectId = null;
    snapshot.conversations = snapshot.conversations.map(item => item.id === "c1" ? { ...item, projectId: null } : item);
    const roster = groupRoster();
    roster.bots[0] = { ...roster.bots[0], conversationId: "c1" };
    roster.groups = [];
    const original = invokeMock.getMockImplementation()!;
    const savedChat = { ...emptyChat(), turns: [savedTurn()], history: { start: 0, total: 1 } };
    const cleared = { ...emptyChat(), revision: 2, history: { start: 0, total: 0 } };
    invokeMock.mockImplementation(async (command, args, options) => {
      if (command === "get_library_snapshot") return snapshot;
      if (command === "subscribe_chat") return savedChat;
      if (command === "clear_bot_chat") return cleared;
      return original(command, args, options);
    });
    render(<Home initialBots={roster} />);

    const details = await screen.findByRole("button", { name: "Detalhes do bot Jarvito" });
    const navigation = screen.getByRole("group", { name: "Lateral direita" });
    expect(within(navigation).getAllByRole("button").map(button => button.getAttribute("aria-label"))).toEqual(["Artefatos"]);
    expect(document.getElementById("inspector-panel-content")).toHaveAttribute("aria-hidden", "true");
    expect(await screen.findByText("Leia o README")).toBeVisible();
    await user.click(details);
    expect(await screen.findByRole("button", { name: "Editar perfil" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Limpar conversa" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Limpar a conversa com Jarvito?" });
    await user.click(within(dialog).getByRole("button", { name: "Limpar conversa" }));
    await waitFor(() => expect(screen.queryByText("Leia o README")).not.toBeInTheDocument());
    expect(invokeMock.mock.calls.filter(([command]) => command === "subscribe_chat")).toHaveLength(1);
    await user.click(screen.getByRole("button", { name: "Artefatos" }));
    expect(screen.queryByRole("button", { name: "Editar perfil" })).not.toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole("button", { name: "Artefatos" })).toHaveAttribute("aria-pressed", "true"));
  });

  it("moves a global bot to the chosen group and leaves its former direct chat", async () => {
    const user = userEvent.setup();
    const roster = groupRoster();
    const bot = { ...roster.bots[1], name: "Planejador", conversationId: "planner-chat" };
    roster.bots[1] = bot;
    roster.groups[1] = { ...roster.groups[1], name: "Movarte", memberBotIds: ["jarvito"] };
    const moved: BotsSnapshot = {
      ...roster,
      bots: [roster.bots[0], { ...bot, scopeProjectId: "p2" }, { ...bot, id: "local-planner", scopeProjectId: "p1", conversationId: null }],
      groups: [{ ...roster.groups[0], memberBotIds: ["jarvito", "local-planner"] }, { ...roster.groups[1], memberBotIds: ["jarvito", bot.id] }],
    };
    let library = populatedLibrary();
    library.selection = { workspaceId: null, projectId: null, conversationId: "planner-chat" };
    library.conversations.push({ id: "planner-chat", projectId: null, title: bot.name, createdAt: 1, lastActivityAt: 1 });
    const original = invokeMock.getMockImplementation()!;
    let saveAttempts = 0;
    invokeMock.mockImplementation(async (command, args, options) => {
      if (command === "get_library_snapshot") return library;
      if (command === "get_bots_snapshot") return saveAttempts > 1 ? moved : roster;
      if (command === "save_bot") {
        if (++saveAttempts === 1) throw new Error("Não foi possível salvar. Tente novamente.");
        return moved;
      }
      if (command === "open_bot_conversation") return "c2";
      if (command === "select_library_item") {
        library = { ...library, selection: { workspaceId: "w2", projectId: "p2", conversationId: "c2" } };
        return library;
      }
      if (command === "subscribe_chat") return emptyChat((args as { conversationId: string }).conversationId);
      return original(command, args, options);
    });
    render(<Home initialBots={roster} />);

    await user.click(await screen.findByRole("button", { name: "Detalhes do bot Planejador" }));
    await user.click(await screen.findByRole("button", { name: "Editar perfil" }));
    screen.getByRole("combobox", { name: "Escopo do bot" }).focus();
    await user.keyboard("{Enter}");
    await user.click(await screen.findByRole("option", { name: "Movarte" }));
    expect(screen.getByText(/ficam com uma cópia local do perfil/)).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Não foi possível salvar. Tente novamente.");
    expect(screen.getByRole("combobox", { name: "Escopo do bot" })).toHaveTextContent("Movarte");

    await user.click(screen.getByRole("button", { name: "Salvar" }));
    expect(invokeMock).toHaveBeenCalledWith("save_bot", { bot: expect.objectContaining({ id: bot.id, scope: { kind: "group", projectId: "p2" } }) });
    expect(await screen.findByRole("button", { name: "Detalhes do grupo Movarte" })).toBeVisible();
    expect(screen.getByRole("tab", { name: "Kanban" })).toBeVisible();
    expect(within(screen.getByRole("navigation", { name: "Bots e grupos" })).queryByRole("button", { name: /^Planejador/ })).not.toBeInTheDocument();
  });

  it("renderiza a hierarquia persistida com a conversa selecionada", async () => {
    render(<Home />);

    expect(await screen.findByRole("complementary", { name: "Biblioteca" })).toBeInTheDocument();
    await screen.findByRole("button", { name: "Primeira conversa" });
    expect(screen.queryByRole("combobox", { name: "Selecionar espaço" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Adicionar projeto" })).toBeInTheDocument();
    expect(screen.queryByRole("tab", { name: "Detalhes" })).not.toBeInTheDocument();
    expect(screen.queryByRole("tab", { name: "Atividades" })).not.toBeInTheDocument();
    expect(screen.getByRole("main", { name: "Conversa" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Primeira conversa" })).toBeInTheDocument();
    expect(screen.queryByLabelText("Contexto da conversa")).not.toBeInTheDocument();
  });

  it("lista no seletor apenas os modelos das contas conectadas", async () => {
    const user = userEvent.setup();
    accountsMock.mockResolvedValueOnce([
      {
        alias: "openai-codex-pessoal",
        providerKind: "openai-codex",
        enabled: true,
        createdAt: 1_735_689_600,
        email: "dev@example.com",
        accountType: "personal",
        modelsAvailable: true,
        models: [
          { id: "gpt-5.6-luna", name: "GPT-5.6 Luna", reasoningLevels: ["medium", "xhigh"], defaultReasoningLevel: "medium" },
          { id: "gpt-5.6-sol", name: "GPT-5.6 Sol", reasoningLevels: [], defaultReasoningLevel: null },
        ],
      },
      { alias: "openai-codex-disabled", providerKind: "openai-codex", enabled: false, createdAt: 1, email: null, accountType: "personal", modelsAvailable: true,
        models: [{ id: "disabled-model", name: "Modelo desativado", reasoningLevels: [], defaultReasoningLevel: null }] },
    ]);
    render(<Home />);

    const modelButton = await screen.findByRole("button", { name: "Selecionar modelo de IA" });
    await waitFor(() => expect(modelButton).toHaveTextContent("GPT-5.6 Luna · Médio"));
    screen.getByRole("button", { name: "Selecionar modelo de IA" }).focus();
    await user.keyboard("{Enter}");

    expect(
      await screen.findByRole("menuitem", { name: "openai-codex-pessoal" }),
    ).toBeInTheDocument();
    expect(screen.queryByRole("menuitem", { name: /GPT-5.6 Luna/ })).not.toBeInTheDocument();
    screen.getByRole("menuitem", { name: "openai-codex-pessoal" }).focus();
    await user.keyboard("{ArrowRight}");
    await screen.findByRole("menuitem", { name: /GPT-5.6 Luna/ });
    expect(screen.getAllByText("GPT-5.6 Luna").length).toBeGreaterThan(0);
    expect(screen.getByText("GPT-5.6 Sol")).toBeInTheDocument();
    expect(screen.queryByText("Antigravity")).not.toBeInTheDocument();
    expect(screen.queryByText("Modelo desativado")).not.toBeInTheDocument();
    screen.getByRole("menuitem", { name: /GPT-5.6 Luna/ }).focus();
    await user.keyboard("{ArrowRight}");
    await user.click(await screen.findByRole("menuitem", { name: "Extra alto" }));
    await waitFor(() => expect(modelButton).toHaveTextContent("GPT-5.6 Luna · Extra alto"));
    expect(invokeMock).toHaveBeenCalledWith("get_chat_agent_models", { conversationId: "c1" });
    expect(invokeMock).toHaveBeenCalledWith("set_chat_agent_model", { conversationId: "c1", key: "standard/builder", choice: { executor: "jarvis", account: "openai-codex-pessoal", model: "gpt-5.6-luna", reasoning: "xhigh" } });
    expect(invokeMock).not.toHaveBeenCalledWith("set_agent_model", expect.anything());
  });

  it("abre Configurações pela statusbar em uma modal central", async () => {
    const user = userEvent.setup();
    render(<Home />);

    await user.click(await screen.findByRole("button", { name: "Configurações" }));

    expect(
      await screen.findByRole("dialog", { name: "Configurações" }),
    ).toBeInTheDocument();
    expect(screen.getByRole("dialog", { name: "Configurações" })).not.toHaveAttribute("data-side");
    expect(screen.getByText("Provedores")).toBeInTheDocument();
    expect(invokeMock).toHaveBeenCalledWith("list_provider_accounts");
  });

  it("recolhe e reabre ambas as barras pelo header sem perder o rascunho", async () => {
    const user = userEvent.setup();
    render(<Home />);
    const field = await screen.findByRole("textbox", { name: "Mensagem" });
    field.focus();
    expect(field).toHaveFocus();
    await user.paste("Rascunho preservado");
    expect(field).toHaveTextContent("Rascunho preservado");
    await user.click(screen.getByRole("button", { name: "Artefatos" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Artefatos" })).toHaveAttribute("aria-pressed", "true"));
    await user.click(screen.getByRole("button", { name: "Recolher barra lateral" }));
    await user.click(screen.getByRole("button", { name: "Artefatos" }));
    expect(screen.queryByRole("complementary", { name: "Biblioteca" })).not.toBeInTheDocument();
    expect(screen.queryByRole("tab", { name: "Atividades" })).not.toBeInTheDocument();
    expect(screen.queryByRole("separator", { name: "Redimensionar barra lateral" })).not.toBeInTheDocument();
    expect(screen.queryByRole("separator", { name: "Redimensionar inspector" })).not.toBeInTheDocument();
    expect(field).toHaveTextContent("Rascunho preservado");
    await user.click(screen.getByRole("button", { name: "Abrir barra lateral" }));
    await user.click(screen.getByRole("button", { name: "Artefatos" }));
    expect(await screen.findByRole("complementary", { name: "Biblioteca" })).toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole("complementary", { name: "Painel da conversa" })).toBeInTheDocument());
    expect(screen.getByRole("separator", { name: "Redimensionar barra lateral" })).toHaveAttribute("tabindex", "0");
    expect(screen.getByRole("separator", { name: "Redimensionar inspector" })).toHaveAttribute("tabindex", "0");
    expect(screen.getByRole("textbox")).toBe(field);
  });

  it("does not restore stale models after Settings has supplied a newer account list", async () => {
    const user = userEvent.setup();
    let resolveInitial!: (accounts: ProviderAccount[]) => void;
    accountsMock.mockReturnValueOnce(new Promise<ProviderAccount[]>((resolve) => { resolveInitial = resolve; }));
    render(<Home />);
    const selector = await screen.findByRole("button", { name: "Selecionar modelo de IA" });
    await user.click(await screen.findByRole("button", { name: "Configurações" }));
    await user.click(await screen.findByRole("tab", { name: /Provedores/ }));
    expect(await screen.findByRole("button", { name: "Detalhes de Claude Code" })).toBeInTheDocument();

    await act(async () => resolveInitial([{
      alias: "openai-codex-removed", providerKind: "openai-codex", enabled: true, createdAt: 1,
      email: null, accountType: "personal", modelsAvailable: true,
      models: [{ id: "old", name: "Old model", reasoningLevels: [], defaultReasoningLevel: null }],
    }]));
    expect(selector).toHaveTextContent("Nenhum modelo conectado");
  });

});
