import { invoke } from "@tauri-apps/api/core";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { toast } from "sonner";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import App from "./App";
import {
  emptyLibrary,
  populatedLibrary,
} from "@/test/library-fixtures";
import { emptyChat, savedTurn } from "@/test/chat-fixtures";
import { coreFixture } from "@/test/core-fixtures";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));
vi.mock("@/components/ui/sonner", () => ({
  Toaster: ({ position }: { position?: string }) => (
    <div data-testid="toaster" data-position={position} />
  ),
}));

type AppConfig = {
  onboardingCompleted: boolean;
};

const invokeMock = vi.mocked(invoke);

function deferred<T>() {
  let resolve!: (value: T | PromiseLike<T>) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((resolvePromise, rejectPromise) => {
    resolve = resolvePromise;
    reject = rejectPromise;
  });

  return { promise, resolve, reject };
}
const connectedAccount = { alias: "openai-codex-test", providerKind: "openai-codex", enabled: true, createdAt: 1, email: null, accountType: "personal", modelsAvailable: true, models: [{ id: "test", name: "Test", reasoningLevels: [], defaultReasoningLevel: null }] };
const botsFixture = {
  migration: "completed",
  bots: [{ id: "jarvito", name: "Jarvito", description: "", instructions: "", soul: "", memory: "", model: null, appearance: { shape: "round", color: "cyan", eyes: "round" }, sectionId: null, conversationId: null, isDefault: true }],
  groups: [], sections: [],
};
const optionalTools = {
  platform: "macos",
  platformLabel: "macOS",
  tools: [
    { id: "git", name: "Git", description: "Versionamento", installed: true, version: "git version 2.51.0", automaticInstall: true, installWith: "Homebrew", helpUrl: "https://git-scm.com/download/mac", checks: [] },
    { id: "gh", name: "GitHub CLI", description: "Pull requests", installed: true, version: "gh version 2.80.0", automaticInstall: true, installWith: "Homebrew", helpUrl: "https://cli.github.com/", checks: [] },
  ],
};
async function reachFinish(user: ReturnType<typeof userEvent.setup>) {
  await user.click(await screen.findByRole("button", { name: "Avançar" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "Avançar" })).toBeEnabled());
  await user.click(screen.getByRole("button", { name: "Avançar" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "Avançar" })).toBeEnabled());
  await user.click(screen.getByRole("button", { name: "Avançar" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "Avançar" })).toBeEnabled());
  await user.click(screen.getByRole("button", { name: "Avançar" }));
  return screen.getByRole("button", { name: "Começar" });
}
function titleBar() {
  return screen.getAllByRole("banner")[0];
}

describe("App bootstrap and onboarding", () => {
  beforeAll(async () => {
    // Exercise the real Home while keeping module transformation outside UI wait deadlines.
    await Promise.all([
      import("@/components/layout/Home"),
      import("@/components/dashboard/ProjectDashboard"),
      import("@/components/dashboard/ProjectOptions"),
    ]);
  }, 60_000);
  beforeEach(() => {
    vi.restoreAllMocks();
    invokeMock.mockReset();
    invokeMock.mockImplementation((command, args) => {
      if (command === "get_core_status" || command === "check_core_updates") return Promise.resolve(coreFixture());
      if (command === "get_optional_tools_status") return Promise.resolve(optionalTools);
      if (command === "list_provider_accounts") return Promise.resolve([connectedAccount]);
      if (command === "set_agent_model") return Promise.resolve({});
      if (command === "get_claude_runtime") return Promise.resolve({ installed: false, authenticated: false, version: null, models: [], error: null });
      if (command === "get_provider_usage") return Promise.resolve({ alias: (args as { alias: string }).alias, fetchedAt: Date.now(), email: null, plan: "plus", windows: [], error: null, resetCredits: null });
      if (command === "list_skills") return Promise.resolve({ includeAgents: false, directory: "/home/.jarvis/skills", skills: [], warnings: [] });
      if (command === "get_web_search_config" || command === "get_vision_config") return Promise.resolve({ accountAlias: null, model: null, inheritChat: true });
      if (command === "get_agent_activity") return Promise.resolve([]);
      if (command === "get_bots_snapshot") return Promise.resolve(botsFixture);
      if (command === "open_bot_conversation") return Promise.resolve("jarvito-chat");
      if (command === "select_library_item") return Promise.resolve(emptyLibrary());
      if (command === "get_library_snapshot")
        return Promise.resolve(emptyLibrary());
      return Promise.reject(new Error(`Unexpected Tauri command: ${command}`));
    });
  });

  it("suppresses the native menu including bot editor portals and permits scoped text menus", async () => {
    invokeMock.mockImplementation((command) => {
      if (command === "get_core_status" || command === "check_core_updates") return Promise.resolve(coreFixture());
      if (command === "get_app_config")
        return Promise.resolve({ onboardingCompleted: true });
      if (command === "get_library_snapshot")
        return Promise.resolve(populatedLibrary());
      if (command === "get_bots_snapshot") return Promise.resolve(botsFixture);
      if (command === "open_bot_conversation") return Promise.resolve("jarvito-chat");
      if (command === "select_library_item") return Promise.resolve(populatedLibrary());
      if (command === "get_chat")
        return Promise.resolve(emptyChat());
      return Promise.resolve([]);
    });
    const user = userEvent.setup();
    const { unmount } = render(<App />);
    const sidebar = await screen.findByRole("navigation", { name: "Bots e grupos" }, { timeout: 8000 });
    const backgroundEvent = new MouseEvent("contextmenu", {
      bubbles: true,
      cancelable: true,
    });
    fireEvent(document.body, backgroundEvent);
    expect(backgroundEvent.defaultPrevented).toBe(true);
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    await user.click(within(sidebar).getByRole("button", { name: "Criar bot" }));
    const name = await within(screen.getByRole("dialog", { name: "Novo bot" })).findByLabelText("Nome");
    const portalEvent = new MouseEvent("contextmenu", {
      bubbles: true,
      cancelable: true,
    });
    fireEvent(name, portalEvent);
    expect(portalEvent.defaultPrevented).toBe(true);
    expect(await screen.findByRole("menuitem", { name: "Colar" })).toBeVisible();
    await user.keyboard("{Escape}");
    unmount();
    const afterUnmount = new MouseEvent("contextmenu", {
      bubbles: true,
      cancelable: true,
    });
    fireEvent(document.body, afterUnmount);
    expect(afterUnmount.defaultPrevented).toBe(false);
  });

  it("migra automaticamente antes de abrir a biblioteca e depois mostra Jarvito", async () => {
    const migration = deferred<typeof botsFixture>();
    const fallback = invokeMock.getMockImplementation()!;
    let completed = false;
    invokeMock.mockImplementation((command, args, options) => {
      if (command === "get_app_config") return Promise.resolve({ onboardingCompleted: true });
      if (command === "get_bots_snapshot" && !completed) return Promise.resolve({ migration: "pending", bots: [], groups: [], sections: [] });
      if (command === "migrate_bots") return migration.promise.then(snapshot => { completed = true; return snapshot; });
      return fallback(command, args, options);
    });
    render(<App />);
    expect(await screen.findByRole("heading", { name: "Preparando bots e grupos" })).toBeVisible();
    expect(invokeMock).toHaveBeenCalledWith("migrate_bots");
    expect(invokeMock).not.toHaveBeenCalledWith("get_library_snapshot");
    migration.resolve(botsFixture);
    const sidebar = await screen.findByRole("navigation", { name: "Bots e grupos" });
    expect(within(sidebar).getByRole("button", { name: /^Jarvito/ })).toBeVisible();
    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith("open_bot_conversation", { target: { kind: "bot", id: "jarvito" } }));
  });

  it("abre o chat do grupo e usa a ilha para alternar os detalhes na lateral direita", async () => {
    const user = userEvent.setup();
    const library = populatedLibrary();
    const primary = { ...botsFixture.bots[0], conversationId: "jarvito-chat" };
    const group = { ...library.projects[0], sectionId: null, adminBotId: primary.id, memberBotIds: [primary.id], conversationId: "c1" };
    const initialLibrary = { ...library, conversations: [...library.conversations, { id: "jarvito-chat", projectId: null, title: "Jarvito", createdAt: 1 }], selection: { workspaceId: "w1", projectId: null, conversationId: "jarvito-chat" } };
    const fallback = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation((command, args, options) => {
      if (command === "get_app_config") return Promise.resolve({ onboardingCompleted: true });
      if (command === "get_bots_snapshot") return Promise.resolve({ ...botsFixture, bots: [primary], groups: [group] });
      if (command === "get_library_snapshot") return Promise.resolve(initialLibrary);
      if (command === "open_bot_conversation") return Promise.resolve("c1");
      if (command === "select_library_item") return Promise.resolve(library);
      if (command === "subscribe_chat") {
        const id = (args as { conversationId: string }).conversationId;
        const turn = savedTurn();
        return Promise.resolve(id === "c1" ? { ...emptyChat(id), turns: [{ ...turn, tasks: [{ id: "plan", title: "Revisar plano", status: "completed" }] }] } : emptyChat(id));
      }
      if (command === "list_chat_reactions") return Promise.resolve([]);
      if (command === "list_project_artifacts") return Promise.resolve({ items: [], hasMore: false });
      return fallback(command, args, options);
    });
    render(<App />);
    const sidebar = await screen.findByRole("navigation", { name: "Bots e grupos" });
    await user.click(within(sidebar).getByRole("button", { name: /^Jarvis/ }));
    expect(await screen.findByRole("tab", { name: "Chat" })).toHaveAttribute("aria-selected", "true");
    expect(invokeMock).toHaveBeenCalledWith("open_bot_conversation", { target: { kind: "group", id: "p1" } });
    const goal = await screen.findByRole("button", { name: /Meta da conversa, 1 de 1/ });
    await user.click(goal);
    expect(await screen.findByText("Revisar plano")).toBeVisible();
    await user.click(goal);
    const identity = screen.getByRole("button", { name: "Detalhes do grupo Jarvis" });
    expect(identity).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("tab", { name: "Detalhes" })).not.toBeInTheDocument();
    await user.click(identity);
    expect(identity).toHaveAttribute("aria-expanded", "true");
    const details = await screen.findByRole("complementary", { name: "Detalhes de Jarvis" });
    const options = await within(details).findByRole("navigation", { name: "Opções do grupo" });
    expect(within(options).queryByRole("button", { name: "Autorizações" })).not.toBeInTheDocument();
    await user.click(within(options).getByRole("button", { name: "Identidade" }));
    expect(await within(details).findByRole("textbox", { name: "Nome do grupo" })).toHaveValue("Jarvis");
    expect(screen.getByRole("tab", { name: "Chat" })).toHaveAttribute("aria-selected", "true");
    await user.click(screen.getByRole("button", { name: "Artefatos" }));
    const artifacts = await screen.findByRole("region", { name: "Biblioteca de artefatos" });
    expect(artifacts.closest("#inspector-panel-content")).not.toBeNull();
    expect(await within(artifacts).findByText("Nenhum artefato ainda")).toBeVisible();
    expect(screen.queryByRole("tab", { name: "Artefatos" })).not.toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Chat" })).toHaveAttribute("aria-selected", "true");
    expect(identity).toHaveAttribute("aria-expanded", "false");
  }, 20_000);

  it("mantém loading visível e não mostra onboarding antes da leitura persistida", async () => {
    const config = deferred<AppConfig>();
    const fallback = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation((command, args, options) =>
      command === "get_app_config"
        ? config.promise
        : fallback(command, args, options),
    );

    render(<App />);

    expect(screen.getByRole("status", { name: "Iniciando o Jarvis" })).toBeVisible();
    expect(screen.queryByText("Carregando configuração…")).not.toBeInTheDocument();
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
    expect(
      screen.queryByRole("heading", { name: /bem-vindo ao jarvis/i }),
    ).not.toBeInTheDocument();
    expect(within(titleBar()).getByRole("img", { name: "Jarvis" })).toHaveAttribute("src", "/v2/png/jarvis-horizontal@2x.png");

    config.resolve({ onboardingCompleted: false });
    await waitFor(() =>
      expect(
        screen.getByRole("heading", { name: /bem-vindo ao jarvis/i }),
      ).toBeInTheDocument(),
    );
  });

  it("posiciona os toasts no topo central da janela", () => {
    const fallback = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation((command, args, options) =>
      command === "get_app_config"
        ? Promise.resolve({ onboardingCompleted: false })
        : fallback(command, args, options),
    );

    render(<App />);

    expect(screen.getByTestId("toaster")).toHaveAttribute("data-position", "top-center");
  });

  it("leva configuração incompleta ao onboarding com o CTA Avançar", async () => {
    const fallback = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation((command, args, options) =>
      command === "get_app_config"
        ? Promise.resolve({ onboardingCompleted: false })
        : fallback(command, args, options),
    );

    render(<App />);

    expect(
      await screen.findByRole("heading", { name: /bem-vindo ao jarvis/i }),
    ).toBeInTheDocument();
    expect(within(titleBar()).getByRole("img", { name: "Jarvis" })).toHaveAttribute("src", "/v2/png/jarvis-horizontal@2x.png");
    expect(screen.getByRole("button", { name: "Avançar" })).toBeEnabled();
    expect(screen.queryByTestId("home-shell")).not.toBeInTheDocument();
  });

  it("leva configuração concluída diretamente ao Home", async () => {
    const fallback = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation((command, args, options) =>
      command === "get_app_config"
        ? Promise.resolve({ onboardingCompleted: true })
        : fallback(command, args, options),
    );

    render(<App />);

    expect(
      await screen.findByTestId("home-shell", {}, { timeout: 5_000 }),
    ).toBeInTheDocument();
    expect(within(titleBar()).getByRole("img", { name: "Jarvis" })).toHaveAttribute("src", "/v2/png/jarvis-horizontal@2x.png");
    expect(
      screen.queryByRole("heading", { name: /bem-vindo ao jarvis/i }),
    ).not.toBeInTheDocument();
    expect(invokeMock.mock.calls.filter(([command]) => command === "check_core_updates")).toHaveLength(1);
    expect(invokeMock.mock.calls.filter(([command]) => command === "get_core_status")).toHaveLength(1);
    expect(invokeMock.mock.calls.filter(([command]) => command === "list_provider_accounts")).toHaveLength(2);
    await waitFor(() => expect(invokeMock.mock.calls.filter(([command]) => command === "get_provider_usage")).toHaveLength(1));
    expect(invokeMock.mock.calls.filter(([command]) => command === "get_library_snapshot")).toHaveLength(1);
  });

  it("abre o Home enquanto as consultas online continuam sem resposta", async () => {
    const remote = deferred<unknown>();
    const fallback = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation((command, args, options) => {
      if (command === "get_app_config") return Promise.resolve({ onboardingCompleted: true });
      if (command === "check_core_updates" || command === "get_provider_usage" || (command === "list_provider_accounts" && !(args as { cached?: boolean })?.cached)) return remote.promise;
      return fallback(command, args, options);
    });
    const view = render(<App />);
    expect(await screen.findByTestId("home-shell")).toBeVisible();
    expect(invokeMock).toHaveBeenCalledWith("list_provider_accounts", { cached: true });
    view.unmount();
    remote.resolve([]);
  });

  it("bloqueia em erro de carga e permite tentar novamente", async () => {
    const retryConfig = deferred<AppConfig>();
    const fallback = invokeMock.getMockImplementation()!;
    let configReads = 0;
    invokeMock.mockImplementation((command, args, options) => {
      if (command === "get_app_config") {
        configReads += 1;
        return configReads === 1 ? Promise.reject(new Error("database unavailable")) : retryConfig.promise;
      }
      return fallback(command, args, options);
    });

    const user = userEvent.setup();
    render(<App />);

    expect(await screen.findByRole("alert")).toBeInTheDocument();
    expect(within(titleBar()).getByRole("img", { name: "Jarvis" })).toHaveAttribute("src", "/v2/png/jarvis-horizontal@2x.png");
    expect(
      screen.queryByRole("heading", { name: /bem-vindo ao jarvis/i }),
    ).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Tentar novamente" }));
    retryConfig.resolve({ onboardingCompleted: false });
    expect(screen.getByRole("status")).toBeInTheDocument();
    expect(
      await screen.findByRole("heading", { name: /bem-vindo ao jarvis/i }),
    ).toBeInTheDocument();
    expect(invokeMock.mock.calls.filter(([command]) => command === "get_app_config")).toHaveLength(2);
  });

  it("mantém Finalizar pendente e só mostra Home após conclusão confirmada", async () => {
    const completion = deferred<AppConfig>();
    const base = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation((command, args) => command === "complete_onboarding" ? completion.promise : command === "get_app_config" ? Promise.resolve({ onboardingCompleted: false }) : base(command, args));

    const user = userEvent.setup();
    render(<App />);

    const finishButton = await reachFinish(user);
    await user.click(finishButton);

    expect(screen.getByRole("button", { name: /preparando/i })).toBeDisabled();
    expect(screen.queryByTestId("home-shell")).not.toBeInTheDocument();
    expect(invokeMock).toHaveBeenCalledWith("complete_onboarding", { workspaceName: "" });

    completion.resolve({ onboardingCompleted: true });
    expect(
      await screen.findByTestId("home-shell", {}, { timeout: 5_000 }),
    ).toBeInTheDocument();
    expect(within(titleBar()).getByRole("img", { name: "Jarvis" })).toHaveAttribute("src", "/v2/png/jarvis-horizontal@2x.png");
  });

  it("permanece no onboarding, reabilita Finalizar e mostra erro quando conclusão falha", async () => {
    const base = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation((command, args) => command === "complete_onboarding" ? Promise.reject(new Error("write failed")) : command === "get_app_config" ? Promise.resolve({ onboardingCompleted: false }) : base(command, args));

    const toastErrorSpy = vi.spyOn(toast, "error");
    const user = userEvent.setup();
    render(<App />);

    await user.click(await reachFinish(user));

    await waitFor(() =>
      expect(toastErrorSpy).toHaveBeenCalledWith(
        "Não foi possível concluir o onboarding",
        expect.objectContaining({ description: "Tente novamente." }),
      ),
    );
    expect(screen.getByRole("button", { name: "Começar" })).toBeEnabled();
    expect(within(titleBar()).getByRole("img", { name: "Jarvis" })).toHaveAttribute("src", "/v2/png/jarvis-horizontal@2x.png");
    expect(screen.queryByTestId("home-shell")).not.toBeInTheDocument();
  });

  it("não considera conclusão confirmada quando o comando retorna false", async () => {
    const base = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation((command, args) => command === "complete_onboarding" || command === "get_app_config" ? Promise.resolve({ onboardingCompleted: false }) : base(command, args));

    const user = userEvent.setup();
    render(<App />);
    await user.click(await reachFinish(user));

    expect(
      await screen.findByRole("button", { name: "Começar" }),
    ).toBeEnabled();
    expect(screen.queryByTestId("home-shell")).not.toBeInTheDocument();
  });

  it("apresenta os recursos disponíveis sem detalhes internos de implementação", async () => {
    const fallback = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation((command, args, options) =>
      command === "get_app_config"
        ? Promise.resolve({ onboardingCompleted: false })
        : fallback(command, args, options),
    );

    render(<App />);

    expect(
      await screen.findByText("Seus modelos"),
    ).toBeInTheDocument();
    expect(screen.getByText("Tudo organizado")).toBeInTheDocument();
    expect(
      screen.getByText("Do plano ao código"),
    ).toBeInTheDocument();
    expect(screen.getByText("Conecte provedores e escolha um modelo para cada bot.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Avançar" })).toBeEnabled();
    expect(screen.queryByText(/docs\/metis/)).not.toBeInTheDocument();
  });
});
