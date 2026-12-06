import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ProviderAccount } from "@/core/provider-accounts";
import { customAccountFixture } from "@/test/custom-provider-fixtures";

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));
beforeEach(() => { invokeMock.mockReset().mockResolvedValue({ references: [], bindings: [] }); });

it("mostra configuração Custom sem simular conexão ou cotas e permite editar", async () => {
  const account = customAccountFixture(); const edit = vi.fn(); const user = userEvent.setup();
  render(<ProviderAccountCard account={account} onEdit={edit} onDisconnect={vi.fn()} onEnabledChange={vi.fn()} />);
  expect(screen.getByText("Configurada")).toBeVisible();
  await user.click(screen.getByRole("button", { name: `Detalhes de ${account.alias}` }));
  expect(screen.getByText(account.custom!.baseUrl)).toBeVisible();
  expect(screen.queryByRole("switch", { name: /Limites/ })).not.toBeInTheDocument();
  expect(screen.queryByText("E-mail")).not.toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Editar" }));
  expect(edit).toHaveBeenCalledWith(account);
});
import { ProviderAccountCard } from "./ProviderAccountCard";

const account: ProviderAccount = {
  alias: "openai-codex-pessoal", providerKind: "openai-codex", enabled: true, createdAt: 1_735_689_600,
  email: "dev@example.test", accountType: "personal", modelsAvailable: true,
  models: [{ id: "test-model", name: "Modelo de teste", reasoningLevels: [], defaultReasoningLevel: null }],
};

describe("ProviderAccountCard", () => {
  it("offers Grok's reference models while explaining how availability is confirmed", async () => {
    const user = userEvent.setup();
    const grok = { ...account, alias: "xai-oauth-pessoal", providerKind: "xai-oauth", modelsReference: true,
      models: [{ id: "grok-4.7", name: "Grok 4.7", reasoningLevels: [], defaultReasoningLevel: null }] };
    render(<ProviderAccountCard account={grok} onDisconnect={vi.fn()} onEnabledChange={vi.fn()} onRefreshModels={vi.fn()} onModelEnabledChange={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: `Detalhes de ${grok.alias}` }));
    expect(screen.getByText(/Lista de referência do Grok/)).toBeVisible();
    expect(screen.getByRole("switch", { name: "Disponibilizar Grok 4.7" })).toBeChecked();
    expect(screen.getByRole("button", { name: "Atualizar modelos" })).toBeEnabled();
  });

  it("lets the user show or hide the Grok limit in the status bar", async () => {
    const user = userEvent.setup();
    const onUsageChange = vi.fn();
    const grok = { ...account, alias: "xai-oauth-pessoal", displayName: "Grok", providerKind: "xai-oauth" };
    render(<ProviderAccountCard account={grok} onDisconnect={vi.fn()} onEnabledChange={vi.fn()} onUsageChange={onUsageChange} />);
    await user.click(screen.getByRole("button", { name: "Detalhes de Grok" }));
    const visibility = screen.getByRole("switch", { name: "Limites de Grok na statusbar" });
    expect(visibility).toBeChecked();
    await user.click(visibility);
    expect(onUsageChange).toHaveBeenCalledWith(grok.alias, false, false);
  });

  it("shows and edits the public name while preserving aliases for operations", async () => {
    const user = userEvent.setup(), onEnabledChange = vi.fn(), onDisplayNameChange = vi.fn();
    render(<ProviderAccountCard account={{ ...account, displayName: "Minha conta" }} onDisconnect={vi.fn()} onEnabledChange={onEnabledChange} onDisplayNameChange={onDisplayNameChange} />);
    await user.click(screen.getByRole("button", { name: "Detalhes de Minha conta" }));
    expect(screen.getByRole("dialog", { name: "Minha conta" })).toBeVisible();
    const name = screen.getByRole("textbox", { name: "Nome de exibição" });
    await user.clear(name); await user.type(name, "Equipe 💻");
    await user.click(screen.getByRole("button", { name: "Salvar nome" }));
    expect(onDisplayNameChange).toHaveBeenCalledWith(account.alias, "Equipe 💻");
    await user.click(screen.getByRole("switch", { name: "Ativar Minha conta" }));
    expect(onEnabledChange).toHaveBeenCalledWith(account.alias, false);
  });
  it.each(["openai-codex", "opencode-go"] as const)("offers independent quota windows for %s and preserves them when hiding limits", async providerKind => {
    const user = userEvent.setup();
    const onUsageChange = vi.fn();
    const props = { onDisconnect: vi.fn(), onEnabledChange: vi.fn(), onUsageChange };
    const provider = { ...account, providerKind, showFiveHourUsage: false, showWeeklyUsage: true };
    const view = render(<ProviderAccountCard account={provider} {...props} />);
    await user.click(screen.getByRole("button", { name: `Detalhes de ${account.alias}` }));
    const fiveHour = screen.getByRole("checkbox", { name: "5 horas" });
    const weekly = screen.getByRole("checkbox", { name: "Semanal" });
    expect(fiveHour).not.toBeChecked();
    expect(weekly).toBeChecked();
    await user.click(weekly);
    expect(onUsageChange).toHaveBeenLastCalledWith(account.alias, true, false, false, false);
    await user.click(screen.getByRole("switch", { name: `Limites de ${account.alias} na statusbar` }));
    expect(onUsageChange).toHaveBeenLastCalledWith(account.alias, false, false);
    view.rerender(<ProviderAccountCard account={{ ...provider, showUsage: false }} {...props} />);
    expect(fiveHour).toHaveAttribute("aria-disabled", "true");
    expect(weekly).toHaveAttribute("aria-disabled", "true");
    expect(fiveHour).not.toBeChecked();
    expect(weekly).toBeChecked();
    view.rerender(<ProviderAccountCard account={provider} {...props} saving />);
    expect(fiveHour).toHaveAttribute("aria-disabled", "true");
    expect(weekly).toHaveAttribute("aria-disabled", "true");
  });

  it("usa conexão incremental automaticamente sem apresentar opção experimental", async () => {
    invokeMock.mockResolvedValue({ supported: true, enabled: false, references: [], bindings: [] });
    const user = userEvent.setup();
    render(<ProviderAccountCard account={account} onDisconnect={vi.fn()} onEnabledChange={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: `Detalhes de ${account.alias}` }));
    expect(screen.getByRole("dialog", { name: account.alias })).toBeVisible();
    expect(screen.queryByText(/Conexão incremental/i)).not.toBeInTheDocument();
    expect(screen.queryByRole("switch", { name: /incremental/i })).not.toBeInTheDocument();
  });

  it("desativa e reativa sem desconectar a conta", async () => {
    const user = userEvent.setup();
    const onEnabledChange = vi.fn();
    const onDisconnect = vi.fn();
    const view = render(<ProviderAccountCard account={account} onDisconnect={onDisconnect} onEnabledChange={onEnabledChange} />);
    await user.click(screen.getByRole("button", { name: `Detalhes de ${account.alias}` }));
    await user.click(screen.getByRole("switch", { name: `Ativar ${account.alias}` }));
    expect(onEnabledChange).toHaveBeenCalledWith(account.alias, false);
    view.rerender(<ProviderAccountCard account={{ ...account, enabled: false }} onDisconnect={onDisconnect} onEnabledChange={onEnabledChange} />);
    expect(screen.getByText("Ative a conta para disponibilizar seus modelos.")).toBeVisible();
    await user.click(screen.getByRole("switch", { name: `Ativar ${account.alias}` }));
    expect(onEnabledChange).toHaveBeenLastCalledWith(account.alias, true);
    expect(onDisconnect).not.toHaveBeenCalled();
  });
  it("abre os detalhes em uma modal pelo teclado e restaura o foco ao fechar", async () => {
    const user = userEvent.setup();
    const onDisconnect = vi.fn();
    render(<ProviderAccountCard account={account} onDisconnect={onDisconnect} onEnabledChange={vi.fn()} />);
    const trigger = screen.getByRole("button", { name: `Detalhes de ${account.alias}` });
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(screen.getByText("OpenAI Codex · 1 modelo ativo")).toBeVisible();
    expect(screen.queryByText(account.email!)).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Desconectar" })).not.toBeInTheDocument();

    await user.tab();
    expect(trigger).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(trigger).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText(account.email!)).toBeVisible();
    expect(screen.getByText("Modelo de teste")).toBeVisible();
    expect(screen.getByRole("dialog", { name: account.alias })).toBeVisible();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("button", { name: "Desconectar" })).not.toBeInTheDocument());
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(trigger).toHaveFocus();
    expect(onDisconnect).not.toHaveBeenCalled();
  });

  it("mantém indisponibilidade de modelos visível no resumo", async () => {
    const user = userEvent.setup();
    render(<ProviderAccountCard account={{ ...account, modelsAvailable: false, models: [] }} onDisconnect={vi.fn()} onEnabledChange={vi.fn()} />);
    expect(screen.getByText("OpenAI Codex · Modelos indisponíveis")).toBeVisible();
    await user.click(screen.getByRole("button"));
    expect(screen.getByText("Não foi possível consultar os modelos agora.")).toBeVisible();
  });

  it("distingue uma lista vazia de modelos e preserva os dados ausentes", async () => {
    const user = userEvent.setup();
    const onDisconnect = vi.fn();
    render(<ProviderAccountCard account={{ ...account, email: null, accountType: "unknown", createdAt: 0, models: [] }} onDisconnect={onDisconnect} onEnabledChange={vi.fn()} />);
    expect(screen.getByText("OpenAI Codex · Nenhum modelo")).toBeVisible();
    await user.click(screen.getByRole("button"));
    expect(screen.getByText("Não informado")).toBeVisible();
    expect(screen.getByText("Não identificado")).toBeVisible();
    expect(screen.getByText("Data indisponível")).toBeVisible();
    expect(screen.getByText("A assinatura não retornou modelos.")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Desconectar" }));
    expect(onDisconnect).toHaveBeenCalledExactlyOnceWith(account.alias);
  });

  it("mantém nomes extensos de modelos legíveis sem rolagem horizontal", async () => {
    const user = userEvent.setup();
    const longName = "Modelo de codificação com descrição extensa para seleção";
    const longId = "gpt-6-sol-preview-with-a-long-provider-specific-identifier";
    render(<ProviderAccountCard account={{ ...account, models: [{ id: longId, name: longName, reasoningLevels: [], defaultReasoningLevel: null }] }} onDisconnect={vi.fn()} onEnabledChange={vi.fn()} />);

    await user.click(screen.getByRole("button", { name: `Detalhes de ${account.alias}` }));
    const settings = screen.getByRole("region", { name: `Configurações de ${account.alias}` });
    expect(settings).toHaveClass("overflow-x-hidden");
    expect(screen.getByText(longName)).toBeVisible();
    expect(screen.getByText(longId)).toBeVisible();
    expect(screen.getByRole("switch", { name: `Disponibilizar ${longName}` })).toBeVisible();
  });

  it("configura a seleção, confirma a recarga e aponta bots com modelo retirado", async () => {
    const user = userEvent.setup();
    const onModelEnabledChange = vi.fn();
    const onRefreshModels = vi.fn();
    invokeMock.mockResolvedValue({ references: [{ id: "bot:1", itemKey: "bot:1", kind: "bot", label: "Bot de dados", details: [], choice: { account: account.alias, model: "retired", reasoning: null } }], bindings: [] });
    render(<ProviderAccountCard account={account} onDisconnect={vi.fn()} onEnabledChange={vi.fn()} onModelEnabledChange={onModelEnabledChange} onRefreshModels={onRefreshModels} />);
    await user.click(screen.getByRole("button", { name: `Detalhes de ${account.alias}` }));
    expect(await screen.findByText("Bot de dados")).toBeVisible();
    expect(screen.getByText(/retirado do catálogo/)).toBeVisible();
    await user.click(screen.getByRole("switch", { name: "Disponibilizar Modelo de teste" }));
    expect(onModelEnabledChange).toHaveBeenCalledWith(account.alias, "test-model", false);
    await user.click(screen.getByRole("button", { name: "Atualizar modelos" }));
    expect(onRefreshModels).toHaveBeenCalledWith(account.alias);
    expect(screen.queryByRole("button", { name: "Revisar nos Fluxos" })).not.toBeInTheDocument();
  });

  it("só declara um modelo retirado depois de consultar o catálogo atual", async () => {
    const user = userEvent.setup();
    const props = { onDisconnect: vi.fn(), onEnabledChange: vi.fn() };
    const modelRef = (itemKey: string, label: string, model: string) => ({
      id: itemKey, itemKey, kind: "bot", label, details: [],
      choice: { account: account.alias, model, reasoning: null },
    });
    invokeMock.mockResolvedValue({ references: [
      modelRef("bot:1", "Bot desativado", "test-model"),
      modelRef("bot:2", "Bot de dados", "retired"),
    ], bindings: [] });
    const cached = { ...account, modelsStale: true, disabledModels: ["test-model"] };
    const view = render(<ProviderAccountCard account={cached} {...props} />);
    await user.click(screen.getByRole("button", { name: `Detalhes de ${account.alias}` }));
    expect(await screen.findByText("Bot desativado")).toBeVisible();
    expect(screen.queryByText("Bot de dados")).not.toBeInTheDocument();

    view.rerender(<ProviderAccountCard account={{ ...cached, modelsStale: false }} {...props} />);
    expect(screen.getByText("Bot de dados")).toBeVisible();
    expect(screen.getByText(/retirado do catálogo/)).toBeVisible();
  });
});
