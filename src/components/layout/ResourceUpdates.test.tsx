import { invoke } from "@tauri-apps/api/core";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { listen, type EventCallback } from "@tauri-apps/api/event";
import { BootstrapResourcesProvider } from "@/components/bootstrap/BootstrapResourcesProvider";
import type { BootstrapResources } from "@/core/bootstrap";
import type { SkillSnapshot } from "@/core/skills";
import { coreFixture } from "@/test/core-fixtures";
import { emptyLibrary } from "@/test/library-fixtures";
import { ResourceUpdates } from "./ResourceUpdates";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

const invokeMock = vi.mocked(invoke);
const coreEvents = new Map<string, EventCallback<unknown>>();

function skillSnapshot(updateAvailable: boolean): SkillSnapshot {
  return {
    includeAgents: false,
    directory: "/home/.jarvis/skills",
    warnings: [],
    skills: [{
      id: "jarvis/example",
      name: "example",
      description: "Example skill",
      origin: "jarvis",
      path: "/home/.jarvis/skills/example",
      removalPath: "/home/.jarvis/skills/example",
      linked: false,
      enabled: true,
      automatic: true,
      source: "owner/repository",
      marketplaceId: "owner/repository/example",
      updateAvailable,
      updateError: null,
    }],
  };
}

function resources(): BootstrapResources {
  const core = coreFixture();
  core.items[0] = { ...core.items[0], latestVersion: "1.1.0", updateAvailable: true };
  return {
    core,
    skills: skillSnapshot(true),
    accounts: [],
    usageByAlias: {},
    library: emptyLibrary(),
    checked: { core: true, skills: true },
    loaded: { core: true, skills: true, accounts: true, usage: true, library: true },
    warnings: [],
  };
}

describe("ResourceUpdates", () => {
  beforeEach(() => {
    invokeMock.mockReset();
    coreEvents.clear();
    vi.mocked(listen).mockImplementation(async (name, callback) => {
      coreEvents.set(name, callback);
      return () => { coreEvents.delete(name); };
    });
  });

  it("lists Core and Marketplace updates and installs them in one action", async () => {
    const updatedCore = coreFixture();
    const updatedSkills = skillSnapshot(false);
    invokeMock.mockImplementation((command) => {
      if (command === "install_core_component") return Promise.resolve(updatedCore);
      if (command === "update_skills") return Promise.resolve({ snapshot: updatedSkills, updated: 1, updatedIds: ["jarvis/example"], errors: [] });
      if (command === "review_resource_updates") return Promise.resolve({ resources: [], analysis: null, analysisUnavailable: false });
      return Promise.resolve([]);
    });
    const user = userEvent.setup();

    render(<BootstrapResourcesProvider initial={resources()}><ResourceUpdates /></BootstrapResourcesProvider>);

    await user.click(screen.getByRole("button", { name: "2 atualizações de recursos disponíveis" }));
    expect(screen.getByRole("heading", { name: "Atualizações de recursos" })).toBeVisible();
    expect(screen.getByText("Context-mode")).toBeVisible();
    expect(screen.getByText("example")).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Instalar 2 atualizações" }));

    await waitFor(() => expect(screen.getByText("Todas as atualizações foram instaladas.")).toBeVisible());
    expect(invokeMock).toHaveBeenCalledWith("install_core_component", { id: "context-mode" });
    expect(invokeMock).toHaveBeenCalledWith("update_skills", { ids: ["jarvis/example"] });
    expect(invokeMock).toHaveBeenCalledWith("review_resource_updates", { request: expect.objectContaining({
      model: null, skills: [{ id: "jarvis/example", updated: true }],
    }) });
  });

  it("uses the chosen model only after installation and keeps the native checks visible", async () => {
    const current = resources();
    current.skills = skillSnapshot(false);
    current.accounts = [{
      alias: "work", displayName: "Conta de teste", providerKind: "openai-codex", enabled: true,
      models: [{ id: "test-model", name: "Modelo de teste", reasoningLevels: [], defaultReasoningLevel: null }],
      modelsAvailable: true, accountType: "personal", email: null, createdAt: 1,
    }];
    let finish!: (value: unknown) => void;
    invokeMock.mockImplementation(command => {
      if (command === "list_provider_accounts") return Promise.resolve(current.accounts);
      if (command === "install_core_component") return new Promise(resolve => { finish = resolve; });
      if (command === "review_resource_updates") return Promise.resolve({
        resources: [{
          id: "context-mode", kind: "core", previousVersion: "1.0.0", expectedVersion: "1.1.0", installedVersion: "1.1.0",
          status: "attention", checks: [{ label: "Execução local", passed: false }],
        }],
        analysis: { verdict: "possible_jarvis_change", summary: "Confira o contrato de execução do Context-mode." },
        analysisUnavailable: false,
      });
      return Promise.resolve([]);
    });
    const user = userEvent.setup();
    render(<BootstrapResourcesProvider initial={current}><ResourceUpdates /></BootstrapResourcesProvider>);

    await user.click(screen.getByRole("button", { name: "1 atualização de recurso disponível" }));
    await user.click(screen.getByRole("button", { name: "Modelo para analisar as atualizações" }));
    (await screen.findByRole("menuitem", { name: "Conta de teste" })).focus();
    await user.keyboard("{ArrowRight}");
    await user.click(await screen.findByRole("menuitem", { name: "Modelo de teste" }));
    await user.click(screen.getByRole("button", { name: "Instalar atualização" }));
    expect(invokeMock.mock.calls.some(([command]) => command === "review_resource_updates")).toBe(false);

    await act(async () => finish(coreFixture()));
    expect(await screen.findByText("Pode exigir ajuste no Mutira")).toBeVisible();
    expect(screen.getByText("Execução local")).toBeVisible();
    expect(screen.getByText("Requer atenção")).toBeVisible();
    expect(invokeMock).toHaveBeenCalledWith("review_resource_updates", { request: {
      model: { executor: "jarvis", account: "work", model: "test-model", reasoning: null },
      core: [{ id: "context-mode", previousVersion: current.core?.items[0].installedVersion, expectedVersion: "1.1.0" }],
      skills: [],
    } });
    await user.keyboard("{Escape}");
    await user.click(screen.getByRole("button", { name: "Resultado da última atualização de recursos" }));
    expect(screen.getByText("Pode exigir ajuste no Mutira")).toBeVisible();
  });

  it("stays hidden when every resource is current", () => {
    const current = resources();
    current.core = coreFixture();
    current.skills = skillSnapshot(false);

    render(<BootstrapResourcesProvider initial={current}><ResourceUpdates /></BootstrapResourcesProvider>);

    expect(screen.queryByText("Atualizações de recursos")).not.toBeInTheDocument();
  });

  it("shows indeterminate Core progress and downloaded MB when the total is unknown", async () => {
    const current = resources();
    current.skills = skillSnapshot(false);
    current.core = coreFixture();
    current.core.items[0] = {
      ...current.core.items[0],
      latestVersion: "next",
      updateAvailable: true,
    };
    const finished = coreFixture();
    let finishInstall!: (value: unknown) => void;
    invokeMock.mockImplementation(command => command === "install_core_component"
      ? new Promise(resolve => { finishInstall = resolve; })
      : Promise.resolve([]));
    const user = userEvent.setup();

    render(<BootstrapResourcesProvider initial={current}><ResourceUpdates /></BootstrapResourcesProvider>);
    await waitFor(() => expect(coreEvents.has("core:download")).toBe(true));
    await user.click(screen.getByRole("button", { name: "1 atualização de recurso disponível" }));
    await user.click(screen.getByRole("button", { name: "Instalar atualização" }));

    const downloading = structuredClone(current.core);
    downloading.items[0].stage = "Baixando recursos";
    await act(async () => coreEvents.get("core:changed")?.({
      event: "core:changed",
      id: 1,
      payload: downloading,
    }));
    await act(async () => coreEvents.get("core:download")?.({
      event: "core:download",
      id: 2,
      payload: {
        id: "context-mode",
        download: { receivedBytes: 12 * 1024 * 1024, totalBytes: null },
      },
    }));

    const progress = screen.getByRole("progressbar", { name: "Atualização de Context-mode" });
    expect(progress).toHaveAttribute("data-indeterminate");
    expect(progress).not.toHaveAttribute("aria-valuenow");
    expect(screen.getByText("12 MB")).toBeVisible();

    invokeMock.mockResolvedValueOnce(downloading);
    await user.click(screen.getByRole("button", { name: "Cancelar atualização de Context-mode" }));
    expect(invokeMock).toHaveBeenCalledWith("cancel_core_installation", { id: "context-mode" });
    expect(screen.getByRole("button", { name: "Cancelar atualização de Context-mode" })).toBeDisabled();

    await act(async () => finishInstall(finished));
  });

  it("shows the failed Core component and its specific installation error", async () => {
    const current = resources();
    current.skills = skillSnapshot(false);
    current.core = coreFixture();
    current.core.items[0] = {
      ...current.core.items[0],
      latestVersion: "0.24.0",
      updateAvailable: true,
    };
    invokeMock.mockImplementation((command) => {
      if (command === "install_core_component") {
        return Promise.reject({ message: "Manifesto da distribuição incompatível." });
      }
      if (command === "get_core_status") return Promise.resolve(current.core);
      return Promise.resolve([]);
    });
    const user = userEvent.setup();

    render(<BootstrapResourcesProvider initial={current}><ResourceUpdates /></BootstrapResourcesProvider>);
    await user.click(screen.getByRole("button", { name: "1 atualização de recurso disponível" }));
    await user.click(screen.getByRole("button", { name: "Instalar atualização" }));

    expect(await screen.findByText("Context-mode: Manifesto da distribuição incompatível.")).toBeVisible();
    expect(screen.queryByText("Uma ou mais ferramentas do Core não puderam ser atualizadas.")).not.toBeInTheDocument();
  });
});
