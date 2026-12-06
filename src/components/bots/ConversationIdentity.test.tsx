import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { BotConversationProfile, ConversationDetails, ConversationIdentity } from "./ConversationIdentity";
import { defaultAppearance, type BotItem } from "./types";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

const bot: BotItem = {
  id: "builder", name: "Construtor", description: "Trabalha na implementação", instructions: "",
  soul: "", memory: "", model: null, appearance: defaultAppearance, sectionId: null,
  conversationId: "builder-chat", isDefault: false,
};

function DetailsHarness() {
  const [open, setOpen] = useState(false);
  return <>
    <ConversationIdentity name="Entrega" participants={[bot]} motions={new Map()} expanded={open} group onToggle={() => setOpen(value => !value)} />
    <div id="inspector-panel-content">{open && <ConversationDetails name="Entrega" onClose={() => setOpen(false)}>Participantes</ConversationDetails>}</div>
  </>;
}

describe("conversation identity and actions", () => {
  beforeEach(() => vi.mocked(invoke).mockReset());

  it("toggles the right details from the group identity", async () => {
    const user = userEvent.setup();
    render(<DetailsHarness />);
    const identity = screen.getByRole("button", { name: "Detalhes do grupo Entrega" });
    expect(identity).toHaveAttribute("aria-expanded", "false");
    await user.click(identity);
    expect(identity).toHaveAttribute("aria-expanded", "true");
    const details = screen.getByRole("complementary", { name: "Detalhes de Entrega" });
    expect(within(details).getByText("Participantes")).toBeVisible();
    await user.click(within(details).getByRole("button", { name: "Fechar detalhes" }));
    expect(identity).toHaveAttribute("aria-expanded", "false");
    expect(details).not.toBeInTheDocument();
  });

  it("expands the goal with live progress and preserves its separation from conversation details", async () => {
    const user = userEvent.setup();
    const onToggle = vi.fn();
    const goal = { id: "goal", request: "Prepare a entrega", active: true, tasks: [
      { id: "a", title: "Ler o escopo", status: "completed" as const },
      { id: "b", title: "Montar o pacote", status: "in_progress" as const },
      { id: "c", title: "Assinar a entrega", status: "blocked" as const },
    ] };
    const view = (current: typeof goal) => <ConversationIdentity name="Entrega" participants={[bot]} motions={new Map()} expanded={false} group onToggle={onToggle} goal={current} />;
    const { rerender } = render(view(goal));
    const meta = screen.getByRole("button", { name: /Meta da conversa, 1 de 3/ });
    expect(meta).toHaveAttribute("aria-expanded", "false");
    await user.click(meta);
    expect(meta).toHaveAttribute("aria-expanded", "true");
    const timeline = screen.getByRole("list", { name: "Etapas da meta" });
    expect(within(timeline).getAllByRole("listitem").map(item => item.textContent)).toEqual(["Ler o escopoConcluída", "Montar o pacoteEm andamento", "Assinar a entregaBloqueada"]);
    expect(within(timeline).getAllByRole("listitem")[1]).toHaveAttribute("aria-current", "step");
    expect(screen.getByRole("progressbar", { name: "Progresso da meta" })).toHaveAttribute("aria-valuenow", "33.333333333333336");
    expect(onToggle).not.toHaveBeenCalled();
    rerender(view({ ...goal, id: "nova-meta" }));
    expect(screen.getByRole("button", { name: /Meta da conversa/ })).toHaveAttribute("aria-expanded", "false");
  });

  it("closes the goal when clicking outside and lets the clicked action run", async () => {
    const user = userEvent.setup();
    const outside = vi.fn();
    render(<>
      <ConversationIdentity name="Entrega" participants={[bot]} motions={new Map()} expanded={false} group onToggle={vi.fn()}
        goal={{ id: "goal", request: "Prepare a entrega", active: true, tasks: [{ id: "a", title: "Ler o escopo", status: "pending" }] }} />
      <button type="button" onClick={outside}>Continuar no chat</button>
    </>);
    const goal = screen.getByRole("button", { name: /Meta da conversa/ });
    await user.click(goal);
    await user.click(screen.getByText("Ler o escopo"));
    expect(goal).toHaveAttribute("aria-expanded", "true");
    await user.click(screen.getByRole("button", { name: "Continuar no chat" }));
    expect(goal).toHaveAttribute("aria-expanded", "false");
    expect(outside).toHaveBeenCalledOnce();
    await user.click(goal);
    await user.keyboard("{Escape}");
    expect(goal).toHaveAttribute("aria-expanded", "false");
    expect(goal).toHaveFocus();
  });

  it("clears a direct chat only after explicit confirmation", async () => {
    const user = userEvent.setup();
    const onCleared = vi.fn();
    const reset = { conversationId: "builder-chat", revision: 7, turns: [] };
    vi.mocked(invoke).mockResolvedValue(reset);
    render(<BotConversationProfile bot={bot} motions={new Map()} conversationId="builder-chat" busy={false} modelGroups={[]} onSave={vi.fn()} onCleared={onCleared} />);
    await user.click(screen.getByRole("button", { name: "Limpar conversa" }));
    let dialog = screen.getByRole("alertdialog", { name: "Limpar a conversa com Construtor?" });
    expect(within(dialog).getByText(/o perfil, a memória e os artefatos/i)).toBeVisible();
    await user.click(within(dialog).getByRole("button", { name: "Cancelar" }));
    expect(invoke).not.toHaveBeenCalled();
    await waitFor(() => expect(dialog).not.toBeInTheDocument());
    await user.click(screen.getByRole("button", { name: "Limpar conversa" }));
    dialog = screen.getByRole("alertdialog", { name: "Limpar a conversa com Construtor?" });
    await user.click(within(dialog).getByRole("button", { name: "Limpar conversa" }));
    expect(invoke).toHaveBeenCalledExactlyOnceWith("clear_bot_chat", { botId: "builder", conversationId: "builder-chat", confirmed: true });
    await waitFor(() => expect(onCleared).toHaveBeenCalledExactlyOnceWith(reset));
    expect(screen.getByRole("button", { name: "Editar perfil" })).toBeVisible();
  });

  it("keeps the profile draft after a failed save and exits editing after success", async () => {
    const user = userEvent.setup();
    vi.mocked(invoke).mockResolvedValue(undefined);
    let finishSave: ((saved: boolean) => void) | undefined;
    const onSave = vi.fn().mockResolvedValueOnce(false).mockImplementationOnce(() => new Promise<boolean>(resolve => { finishSave = resolve; }));
    render(<BotConversationProfile bot={bot} motions={new Map()} conversationId="builder-chat" busy={false} modelGroups={[]} onSave={onSave} onCleared={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Editar perfil" }));
    const name = screen.getByRole("textbox", { name: "Nome" });
    await user.clear(name);
    await user.type(name, "Construtor 2");
    const save = screen.getByRole("button", { name: "Salvar" });
    await user.click(save);
    expect(name).toHaveValue("Construtor 2");
    await user.click(save);
    expect(name).toBeVisible();
    expect(onSave).toHaveBeenLastCalledWith(expect.objectContaining({ name: "Construtor 2" }));
    await act(async () => finishSave?.(true));
    expect(await screen.findByRole("button", { name: "Editar perfil" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Salvar" })).not.toBeInTheDocument();
  });

  it("keeps clearing disabled while the chat is busy", () => {
    render(<BotConversationProfile bot={bot} motions={new Map()} conversationId="builder-chat" busy modelGroups={[]} onSave={vi.fn()} onCleared={vi.fn()} />);
    expect(screen.getByRole("button", { name: "Limpar conversa" })).toBeDisabled();
    expect(screen.getByText("Disponível quando o chat estiver ocioso.")).toBeVisible();
  });
});
