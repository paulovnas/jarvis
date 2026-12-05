import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { open } from "@tauri-apps/plugin-dialog";
import { describe, expect, it, vi } from "vitest";
import { BotDialog, BotProfileForm, GroupDialog, SectionDialog } from "./BotDialogs";
import { BotsSidebar } from "./BotsSidebar";
import { defaultAppearance, type BotItem } from "./types";

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

const jarvito: BotItem = { id: "main", name: "Jarvito", description: "", instructions: "", soul: "", memory: "", model: null, appearance: defaultAppearance, sectionId: null, conversationId: null, isDefault: true };
const bot: BotItem = { ...jarvito, id: "bot", name: "Aurora", sectionId: "team", isDefault: false };

describe("bots interface", () => {
  it("keeps Jarvito visible and collapses custom sections", async () => {
    const user = userEvent.setup(); const onSelect = vi.fn();
    render(<BotsSidebar bots={[jarvito, bot]} groups={[]} sections={[{ id: "team", name: "Equipe" }]} selected={null} onSelect={onSelect} onCreate={vi.fn()} onEdit={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Aurora" })); expect(onSelect).toHaveBeenCalledWith("bot", "bot");
    await user.click(screen.getByRole("button", { name: "Equipe" })); expect(screen.queryByRole("button", { name: "Aurora" })).not.toBeInTheDocument(); expect(screen.getByRole("button", { name: /^Jarvito/ })).toBeInTheDocument();
  });
  it("saves bot identity and editable memory", async () => {
    const user = userEvent.setup(); const save = vi.fn();
    render(<BotDialog modelGroups={[]} onSave={save} onClose={vi.fn()} />);
    await user.type(screen.getByLabelText("Nome"), "Aurora"); await user.type(screen.getByLabelText("Memória"), "Lembra do projeto"); await user.click(screen.getByRole("button", { name: "Salvar" }));
    expect(save).toHaveBeenCalledWith(expect.objectContaining({ name: "Aurora", memory: "Lembra do projeto", appearance: defaultAppearance }));
  });
  it("edits a bot inline while preserving its section", async () => {
    const user = userEvent.setup(); const save = vi.fn();
    render(<BotProfileForm bot={bot} modelGroups={[]} onSave={save} onClose={vi.fn()} />);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(screen.queryByRole("combobox", { name: "Seção" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Pensando" }));
    expect(screen.getByRole("button", { name: "Pensando" })).toHaveAttribute("aria-pressed", "true");
    expect(document.querySelector('[data-motion="thinking"]')).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    expect(save).toHaveBeenCalledWith(expect.objectContaining({ sectionId: "team" }));
  });
  it("does not overwrite unchanged bot-owned documents", async () => {
    const user = userEvent.setup(); const save = vi.fn();
    render(<BotDialog bot={{ ...bot, soul: "Identidade", memory: "Memória anterior" }} modelGroups={[]} onSave={save} onClose={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    expect(save.mock.calls[0][0]).not.toHaveProperty("soul"); expect(save.mock.calls[0][0]).not.toHaveProperty("memory");
  });
  it("saves the chosen avatar shape and color", async () => {
    const user = userEvent.setup(); const save = vi.fn();
    render(<BotDialog modelGroups={[]} onSave={save} onClose={vi.fn()} />);
    await user.type(screen.getByLabelText("Nome"), "Aurora");
    await user.click(screen.getByRole("button", { name: "Triângulo" }));
    expect(screen.getByRole("button", { name: "Triângulo" })).toHaveAttribute("aria-pressed", "true");
    fireEvent.input(screen.getByLabelText("Seletor de cor personalizada"), { target: { value: "#a85fe0" } });
    expect(screen.getByLabelText("Cor personalizada")).toHaveValue("#a85fe0");
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    expect(save).toHaveBeenCalledWith(expect.objectContaining({ appearance: { shape: "triangle", eyes: "round", color: "#a85fe0" } }));
  });
  it("saves the chosen eye style", async () => {
    const user = userEvent.setup();
    const save = vi.fn();
    render(<BotDialog bot={bot} modelGroups={[]} onSave={save} onClose={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Suaves" }));
    expect(screen.getByRole("button", { name: "Suaves" })).toHaveAttribute("aria-pressed", "true");
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    expect(save).toHaveBeenCalledWith(expect.objectContaining({ appearance: { ...bot.appearance, eyes: "sleepy" } }));
  });
  it("updates every shape preview when color and eyes change", async () => {
    const user = userEvent.setup(); render(<BotDialog modelGroups={[]} onSave={vi.fn()} onClose={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Roxo" })); await user.click(screen.getByRole("button", { name: "Sorridentes" }));
    const shapes = within(screen.getByRole("group", { name: "Forma" })).getAllByRole("button");
    expect(shapes).toHaveLength(14);
    for (const shape of shapes) expect(shape.querySelector(".bot-avatar")).toHaveAttribute("data-color", "purple");
    for (const shape of shapes) expect(shape.querySelector(".bot-avatar")).toHaveAttribute("data-eyes", "smiling");
  });
  it.each([{ label: "Estrela", shape: "star" }, { label: "Lua crescente", shape: "moon" }, { label: "Nuvem", shape: "cloud" }, { label: "Gota", shape: "drop" }, { label: "Chama", shape: "flame" }, { label: "Cometa", shape: "comet" }] as const)("saves and restores $label", async ({ label, shape }) => {
    const user = userEvent.setup(); const save = vi.fn();
    const { unmount } = render(<BotDialog bot={bot} modelGroups={[]} onSave={save} onClose={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: label }));
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    expect(save).toHaveBeenCalledWith(expect.objectContaining({ appearance: expect.objectContaining({ shape }) }));
    unmount();
    render(<BotDialog bot={{ ...bot, appearance: { ...bot.appearance, shape } }} modelGroups={[]} onSave={save} onClose={vi.fn()} />);
    expect(screen.getByRole("button", { name: label })).toHaveAttribute("aria-pressed", "true");
  });
  it("offers motion previews while shape choices stay still", async () => {
    const user = userEvent.setup(); const { container } = render(<BotDialog modelGroups={[]} onSave={vi.fn()} onClose={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Celebrando" }));
    expect(screen.getByRole("button", { name: "Celebrando" })).toHaveAttribute("aria-pressed", "true");
    expect(container.ownerDocument.querySelector('[data-motion="celebrating"]')).toBeInTheDocument();
    expect(within(screen.getByRole("group", { name: "Forma" })).getByRole("button", { name: "Redonda" }).querySelector(".bot-avatar")).not.toHaveAttribute("data-motion");
  });
  it("uses the grouped picker for the provider, model and reasoning and preserves the saved choice", async () => {
    const user = userEvent.setup(); const save = vi.fn();
    const groups = [
      { provider: "Conta A", models: [{ value: "a/a", label: "Modelo A", reasoningLevels: ["low", "medium", "high"], defaultReasoningLevel: "medium" }] },
      { provider: "Conta B", models: [{ value: "b/b", label: "Modelo B", reasoningLevels: ["low", "high"], defaultReasoningLevel: "low" }] },
    ];
    render(<BotDialog bot={{ ...bot, model: { account: "a", model: "a", reasoning: "high" } }} modelGroups={groups} onSave={save} onClose={vi.fn()} />);
    const picker = () => screen.getByRole("button", { name: "Selecionar modelo do bot" });
    expect(picker()).toHaveTextContent("Conta A · Modelo A · Alto");
    await user.click(screen.getByRole("button", { name: "Salvar" })); expect(save).toHaveBeenLastCalledWith(expect.objectContaining({ model: expect.objectContaining({ model: "a", reasoning: "high" }) }));
    const modelMenu = async () => {
      await user.click(picker());
      (await screen.findByRole("menuitem", { name: "Conta B" })).focus();
      await user.keyboard("{ArrowRight}");
      (await screen.findByRole("menuitem", { name: /^Modelo B/ })).focus();
      await user.keyboard("{ArrowRight}");
    };
    await modelMenu();
    await user.click(await screen.findByRole("menuitem", { name: "Alto" }));
    expect(picker()).toHaveTextContent("Conta B · Modelo B · Alto");
    await user.click(screen.getByRole("button", { name: "Salvar" })); expect(save).toHaveBeenLastCalledWith(expect.objectContaining({ model: expect.objectContaining({ model: "b", reasoning: "high" }) }));
    await modelMenu();
    await user.click(await screen.findByRole("menuitem", { name: "Padrão do modelo" }));
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    expect(save).toHaveBeenLastCalledWith(expect.objectContaining({ model: expect.objectContaining({ account: "b", reasoning: null }) }));
  });
  it("configures and clears a reserve without changing the primary model", async () => {
    const user = userEvent.setup();
    const save = vi.fn();
    const primary = { account: "a", model: "a", reasoning: "high" };
    const groups = [
      { provider: "Conta A", models: [{ value: "a/a", label: "Modelo A", reasoningLevels: ["high"], defaultReasoningLevel: "high" }] },
      { provider: "Conta B", models: [{ value: "b/b", label: "Modelo B", reasoningLevels: [], defaultReasoningLevel: null }] },
    ];
    const view = render(<BotProfileForm bot={{ ...bot, model: primary }} modelGroups={groups} onSave={save} onClose={vi.fn()} />);
    const reserve = screen.getByRole("button", { name: "Selecionar modelo reserva do bot" });
    expect(reserve).toHaveTextContent("Nenhum");
    await user.click(reserve);
    (await screen.findByRole("menuitem", { name: "Conta B" })).focus();
    await user.keyboard("{ArrowRight}");
    await user.click(await screen.findByRole("menuitem", { name: /^Modelo B/ }));
    expect(reserve).toHaveTextContent("Conta B · Modelo B");
    view.rerender(<BotProfileForm bot={{ ...bot, model: primary, memory: "Registrada durante a edição" }} modelGroups={groups} onSave={save} onClose={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    expect(save).toHaveBeenLastCalledWith(expect.objectContaining({
      model: { ...primary, fallback: expect.objectContaining({ account: "b", model: "b" }) },
    }));
    expect(save.mock.calls[0]?.[0]).not.toHaveProperty("memory");
    await user.click(reserve);
    await user.click(await screen.findByRole("menuitem", { name: "Nenhum" }));
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    expect(save).toHaveBeenLastCalledWith(expect.objectContaining({ model: { ...primary, fallback: null } }));
  });

  it("validates and saves a custom avatar color", async () => {
    const user = userEvent.setup(); const save = vi.fn();
    render(<BotDialog modelGroups={[]} onSave={save} onClose={vi.fn()} />);
    await user.type(screen.getByLabelText("Nome"), "Aurora");
    await user.type(screen.getByLabelText("Cor personalizada"), "#123");
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    expect(screen.getByRole("alert")).toHaveTextContent("cor hexadecimal válida"); expect(save).not.toHaveBeenCalled();
    await user.type(screen.getByLabelText("Cor personalizada"), "456");
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    expect(save).toHaveBeenCalledWith(expect.objectContaining({ appearance: expect.objectContaining({ color: "#123456" }) }));
  });
  it("shows group membership and conversation status", () => {
    render(<BotsSidebar bots={[jarvito, bot]} groups={[{ id: "group", workspaceId: "workspace", name: "Equipe", path: "", icon: "", color: "", sectionId: null, adminBotId: "bot", memberBotIds: ["main", "bot"], conversationId: "chat" }]} sections={[]} selected={null} unreadConversationIds={new Set(["chat"])} onSelect={vi.fn()} onCreate={vi.fn()} onEdit={vi.fn()} />);
    expect(screen.getByRole("button", { name: /^Equipe/ })).toHaveTextContent("2 participantes · Admin Aurora");
    expect(screen.getByRole("status", { name: "Não lida" })).toBeInTheDocument();
  });
  it("requires a participant and assigns an admin from the selected bots", async () => {
    const user = userEvent.setup(); const save = vi.fn();
    render(<GroupDialog bots={[bot]} onSave={save} onClose={vi.fn()} />);
    expect(screen.queryByRole("combobox", { name: "Seção" })).not.toBeInTheDocument();
    await user.type(screen.getByLabelText("Nome"), "Equipe"); await user.click(screen.getByRole("button", { name: "Salvar" })); expect(screen.getByRole("alert")).toHaveTextContent("selecione participantes");
    await user.click(screen.getByRole("checkbox", { name: "Aurora" })); await user.click(screen.getByRole("button", { name: "Salvar" }));
    expect(save).toHaveBeenCalledWith(expect.objectContaining({ name: "Equipe", memberBotIds: ["bot"], adminBotId: "bot" }));
  });
  it("connects a chosen folder and starts the group with Jarvito", async () => {
    const user = userEvent.setup();
    const save = vi.fn();
    vi.mocked(open).mockResolvedValueOnce("/projetos/equipe");
    render(<GroupDialog bots={[jarvito, bot]} onSave={save} onClose={vi.fn()} />);
    await user.type(screen.getByLabelText("Nome"), "Equipe");
    await user.click(screen.getByRole("button", { name: "Selecionar pasta do grupo" }));
    expect(screen.getByLabelText("Pasta do grupo (opcional)")).toHaveValue("/projetos/equipe");
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    expect(save).toHaveBeenCalledWith(expect.objectContaining({ path: "/projetos/equipe", memberBotIds: ["main"], adminBotId: "main" }));
  });
  it("requires a section name", async () => {
    const user = userEvent.setup(); const save = vi.fn(); render(<SectionDialog onSave={save} onClose={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Salvar" })); expect(screen.getByRole("alert")).toHaveTextContent("Informe o nome");
    await user.type(screen.getByLabelText("Nome"), "Projetos"); await user.click(screen.getByRole("button", { name: "Salvar" })); expect(save).toHaveBeenCalledWith("Projetos");
  });
});
