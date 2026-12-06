import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { ChatComposer, type ProviderModelGroup } from "./ChatComposer";
import type { ChatDraft } from "@/core/chat";
import type { BotConversation } from "@/core/bots";
import { chatOptions, emptyChat, savedTurn } from "@/test/chat-fixtures";
import { toast } from "sonner";
import { invoke } from "@tauri-apps/api/core";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(async command => command === "get_workflow_catalog" ? { revision: 0, agents: [], flows: [], builtinAgents: [], builtinFlows: [] } : undefined) }));

async function renderComposer(element: React.ReactElement) {
  const result = render(element);
  await screen.findByRole("textbox", { name: "Mensagem" });
  return result;
}

const models: ProviderModelGroup[] = [{
  provider: "OpenAI Codex · pessoal",
  models: [
    { value: "pessoal/compact", label: "Compact", reasoningLevels: ["medium", "xhigh"], defaultReasoningLevel: "medium" },
    { value: "pessoal/flexible", label: "Flexible", reasoningLevels: ["none", "minimal", "high"], defaultReasoningLevel: "minimal" },
    { value: "pessoal/plain", label: "Plain", reasoningLevels: [], defaultReasoningLevel: null },
  ],
}];

async function openModel(user: ReturnType<typeof userEvent.setup>, name: RegExp) {
  screen.getByRole("button", { name: "Selecionar modelo de IA" }).focus();
  await user.keyboard("{Enter}");
  (await screen.findAllByRole("menuitem"))[0].focus();
  await user.keyboard("{ArrowRight}");
  const item = await screen.findByRole("menuitem", { name });
  item.focus();
  await user.keyboard("{ArrowRight}");
  return screen.findByRole("group", { name: "Raciocínio" });
}

describe("ChatComposer model reasoning", () => {
  it("inserts a bot mention into a multipart group draft without losing its attachment", async () => {
    const user = userEvent.setup();
    const lead: BotConversation["recipient"] = { id: "lead", name: "Planejador", description: "", instructions: "", soul: "", memory: "", model: null, appearance: { color: "cyan", shape: "round", eyes: "round" }, isDefault: false, sectionId: null, conversationId: null };
    const reviewer = { ...lead, id: "review", name: "Revisora" };
    const attachment = { id: "doc", conversationId: "c1", name: "contrato.md", mime: "text/markdown", size: 10, kind: "document" as const };
    const drafts = new Map<string, ChatDraft>([["c1", { content: "Confira o contrato", parts: [{ type: "text", text: "Confira o contrato" }, { type: "attachment", attachment }] }]]);
    const send = vi.fn().mockResolvedValue(true);
    await renderComposer(<ChatComposer draftKey="c1" drafts={drafts} modelGroups={models} onSendMessage={send} botConversation={{ recipient: lead, members: [lead, reviewer], bots: [lead, reviewer] }} />);
    await user.click(screen.getByRole("button", { name: "Mencionar bot" }));
    await user.click(await screen.findByRole("menuitem", { name: "Revisora" }));
    expect(screen.getByRole("textbox", { name: "Mensagem" })).toHaveTextContent('@"Revisora"');
    await user.click(screen.getByRole("button", { name: "Enviar mensagem" }));
    expect(send).toHaveBeenCalledWith(expect.stringContaining('@"Revisora"'), expect.any(Object), expect.arrayContaining([{ type: "attachment", attachment }, { type: "text", text: '@"Revisora" ' }]));
  });

  it("suggests group participants as soon as @ is typed and accepts the highlighted match without sending", async () => {
    const user = userEvent.setup();
    const lead: BotConversation["recipient"] = { id: "lead", name: "Planejador", description: "", instructions: "", soul: "", memory: "", model: null, appearance: { color: "cyan", shape: "round", eyes: "round" }, isDefault: false, sectionId: null, conversationId: null };
    const web = { ...lead, id: "web", name: "Revisor Web" };
    const reviewer = { ...lead, id: "review", name: "Revisóra Técnica" };
    const outsider = { ...lead, id: "outsider", name: "Revisor externo" };
    const attachment = { id: "doc", conversationId: "c1", name: "contrato.md", mime: "text/markdown", size: 10, kind: "document" as const };
    const drafts = new Map<string, ChatDraft>([["c1", { content: "", parts: [{ type: "attachment", attachment }] }]]);
    const send = vi.fn().mockResolvedValue(true);
    await renderComposer(<ChatComposer draftKey="c1" drafts={drafts} modelGroups={models} onSendMessage={send} botConversation={{ recipient: lead, members: [lead, web, reviewer], bots: [lead, web, reviewer, outsider] }} />);
    const field = screen.getByRole("textbox", { name: "Mensagem" });
    await user.type(field, "Escreva para time@exemplo.");
    expect(screen.queryByRole("listbox", { name: "Bots para mencionar" })).not.toBeInTheDocument();
    await user.keyboard(" @");
    const suggestions = await screen.findByRole("listbox", { name: "Bots para mencionar" });
    expect(field).toHaveAttribute("aria-controls", suggestions.id);
    expect(within(suggestions).getAllByRole("option")).toHaveLength(3);
    expect(within(suggestions).queryByRole("option", { name: "Revisor externo" })).not.toBeInTheDocument();
    await user.keyboard("reviso");
    expect(within(suggestions).getAllByRole("option")).toHaveLength(2);
    await user.keyboard("{ArrowDown}");
    expect(field).toHaveAttribute("aria-activedescendant", within(suggestions).getByRole("option", { name: "Revisóra Técnica" }).id);
    await user.keyboard("{Enter}");
    expect(send).not.toHaveBeenCalled();
    expect(screen.queryByRole("listbox", { name: "Bots para mencionar" })).not.toBeInTheDocument();
    await user.keyboard("confira o contrato.{Enter}");
    expect(send).toHaveBeenCalledWith('Escreva para time@exemplo. @"Revisóra Técnica" confira o contrato.', expect.any(Object), expect.arrayContaining([{ type: "attachment", attachment }]));
  });

  it("replaces only the mention at the caret when an option is clicked", async () => {
    const user = userEvent.setup();
    const lead: BotConversation["recipient"] = { id: "lead", name: "Planejador", description: "", instructions: "", soul: "", memory: "", model: null, appearance: { color: "cyan", shape: "round", eyes: "round" }, isDefault: false, sectionId: null, conversationId: null };
    const reviewer = { ...lead, id: "review", name: 'Revisora "Web"' };
    const draft = "Fale com @revisora para tratar do relatório.";
    const drafts = new Map([["c1", { content: draft }]]);
    await renderComposer(<ChatComposer draftKey="c1" drafts={drafts} modelGroups={models} onSendMessage={vi.fn()} botConversation={{ recipient: lead, members: [lead, reviewer], bots: [lead, reviewer] }} />);
    const field = screen.getByRole("textbox", { name: "Mensagem" });
    await user.click(field);
    const text = field.querySelector("p")?.firstChild;
    if (!text) throw new Error("Missing editor paragraph");
    document.getSelection()?.collapse(text, "Fale com @revi".length);
    fireEvent(document, new Event("selectionchange"));
    await user.click(await screen.findByRole("option", { name: 'Revisora "Web"' }));
    expect(field).toHaveTextContent("Fale com @review para tratar do relatório.");
  });

  it("uses the mentioned bot's saved model and reasoning while another bot is running", async () => {
    const user = userEvent.setup();
    const admin: BotConversation["recipient"] = { id: "admin", name: "Planejador", description: "", instructions: "", soul: "", memory: "", model: { account: "pessoal", model: "compact", reasoning: "medium" }, appearance: { color: "cyan", shape: "round", eyes: "round" }, isDefault: false, sectionId: null, conversationId: null };
    const reviewer = { ...admin, id: "review", name: "Revisora", model: { account: "pessoal", model: "flexible", reasoning: "high" } };
    const draft = '@"Revisora" Confira a autorização.';
    const drafts = new Map([["c1", { content: draft }]]);
    const send = vi.fn().mockResolvedValue(true);
    const edit = vi.fn();
    await renderComposer(<ChatComposer draftKey="c1" drafts={drafts} modelGroups={models} running initialOptions={savedTurn().options}
      onSendMessage={send} onEditBot={edit} botConversation={{ recipient: admin, members: [admin, reviewer], bots: [admin, reviewer] }} />);
    const model = screen.getByRole("button", { name: "Editar modelo e raciocínio de Revisora" });
    expect(model).toHaveTextContent("Flexible · Alto");
    expect(screen.queryByRole("button", { name: "Selecionar modelo de IA" })).not.toBeInTheDocument();
    await user.click(model);
    expect(edit).toHaveBeenCalledWith("review");
    await user.click(screen.getByRole("button", { name: "Enviar mensagem" }));
    expect(send).toHaveBeenCalledWith(draft, expect.objectContaining({ account: "pessoal", model: "flexible", reasoning: "high" }));
  });

  it("lets the native bot resolve its default without borrowing a model from the chat history", async () => {
    const user = userEvent.setup();
    const bot: BotConversation["recipient"] = { id: "main", name: "Jarvito", description: "", instructions: "", soul: "", memory: "", model: null, appearance: { color: "cyan", shape: "round", eyes: "round" }, isDefault: true, sectionId: null, conversationId: "c1" };
    const send = vi.fn().mockResolvedValue(true);
    await renderComposer(<ChatComposer modelGroups={[]} initialOptions={savedTurn().options} onSendMessage={send}
      botConversation={{ recipient: bot, members: [], bots: [bot] }} />);
    expect(screen.getByText("Padrão do Mutira")).toBeVisible();
    await user.type(screen.getByRole("textbox", { name: "Mensagem" }), "Crie um bot Planejador");
    await user.click(screen.getByRole("button", { name: "Enviar mensagem" }));
    expect(send).toHaveBeenCalledWith("Crie um bot Planejador", expect.objectContaining({ account: "", model: "", reasoning: null }));
  });

  it("changes a direct bot's next execution from the composer while a turn is running", async () => {
    const user = userEvent.setup();
    const fallback = { account: "pessoal", model: "plain", reasoning: null };
    const initial = { account: "pessoal", model: "compact", reasoning: "medium", fallback };
    const bot: BotConversation["recipient"] = {
      id: "main", name: "Jarvito", description: "", instructions: "", soul: "", memory: "",
      model: initial, appearance: { color: "cyan", shape: "round", eyes: "round" },
      isDefault: true, sectionId: null, conversationId: "c1",
    };
    const onSave = vi.fn();
    const onSendMessage = vi.fn().mockResolvedValue(true);
    const props = { modelGroups: models, onSendMessage, running: true };
    const view = await renderComposer(<ChatComposer {...props}
      botConversation={{ recipient: bot, members: [], bots: [bot] }} botModelControl={{ saving: false, onSave }} />);
    const picker = screen.getByRole("button", { name: "Selecionar modelo do bot" });
    expect(picker).toHaveTextContent("Compact");
    await user.click(picker);
    (await screen.findByRole("menuitem", { name: "OpenAI Codex · pessoal" })).focus();
    await user.keyboard("{ArrowRight}");
    (await screen.findByRole("menuitem", { name: /^Flexible/ })).focus();
    await user.keyboard("{ArrowRight}");
    await user.click(await screen.findByRole("menuitem", { name: "Alto" }));
    const selected = { ...initial, executor: "jarvis" as const, model: "flexible", reasoning: "high" };
    expect(onSave).toHaveBeenCalledWith(selected);

    const updatedBot = { ...bot, model: selected };
    view.rerender(<ChatComposer {...props}
      botConversation={{ recipient: updatedBot, members: [], bots: [updatedBot] }} botModelControl={{ saving: false, onSave }} />);
    expect(picker).toHaveTextContent("Flexible · Alto");
    await user.type(screen.getByRole("textbox", { name: "Mensagem" }), "Agora verifique os testes.");
    await user.click(screen.getByRole("button", { name: "Enviar mensagem" }));
    expect(onSendMessage).toHaveBeenCalledWith("Agora verifique os testes.", expect.objectContaining({ model: "flexible", reasoning: "high" }));
  });

  it("omits the redundant execution label while preserving compaction, stop, and drafts", async () => {
    const user = userEvent.setup();
    const stop = vi.fn().mockResolvedValue(undefined);
    const props = { modelGroups: models, onSendMessage: vi.fn(), onStop: stop };
    const view = await renderComposer(<ChatComposer {...props} running />);
    expect(screen.queryByText("Em execução")).not.toBeInTheDocument();
    await user.type(screen.getByRole("textbox", { name: "Mensagem" }), "Rascunho preservado");
    await user.click(screen.getByRole("button", { name: "Interromper execução" }));
    expect(stop).toHaveBeenCalledTimes(1);
    view.rerender(<ChatComposer {...props} running compacting />);
    expect(screen.getByRole("status", { name: "Estado da execução" })).toHaveTextContent("Organizando contexto");
    expect(screen.queryByRole("button", { name: "Interromper execução" })).not.toBeInTheDocument();
    view.rerender(<ChatComposer {...props} />);
    expect(screen.queryByRole("status", { name: "Estado da execução" })).not.toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Mensagem" })).toHaveTextContent("Rascunho preservado");
    expect(props.onSendMessage).not.toHaveBeenCalled();
  });
  it("recalls full sent text from this chat and lets the user edit and resend it", async () => {
    const user = userEvent.setup();
    const send = vi.fn().mockResolvedValue(true);
    const fullText = "Verifique o relatório\ne todos os resultados antes de concluir.";
    const snapshot = { ...emptyChat(), turns: [{ ...savedTurn(), user: fullText }] };
    await renderComposer(<ChatComposer draftKey="c1" historySnapshot={snapshot} modelGroups={models} onSendMessage={send} />);
    const field = screen.getByRole("textbox", { name: "Mensagem" });
    expect(screen.queryByRole("button", { name: /ditar|microfone|impeccable live/i })).not.toBeInTheDocument();
    await user.click(field);
    await user.keyboard("{ArrowUp}");
    await waitFor(() => expect(field.textContent).toBe(fullText.replace("\n", "")));
    expect(vi.mocked(invoke).mock.calls.some(([command]) => command === "get_chat_history")).toBe(false);
    await user.keyboard(" Agora.{ArrowUp}{ArrowDown}{Enter}");
    expect(send).toHaveBeenCalledWith(`${fullText} Agora.`, expect.any(Object));
    await waitFor(() => expect(field.textContent).toBe(""));
  });
  it("keeps the selected model and speed visible while its bindings are being checked", async () => {
    const fastModels = models.map(group => ({ ...group, providerKind: "openai-codex", models: group.models.map(model => ({ ...model, supportsFast: true })) }));
    const choice = { account: "pessoal", model: "compact", reasoning: "xhigh", serviceTier: "priority" as const };
    const chatModels = { data: { "standard/builder": choice }, error: null, saving: false, save: vi.fn(), refresh: vi.fn() };
    const props = { modelGroups: fastModels, chatModels, onSendMessage: vi.fn() };
    const { rerender } = await renderComposer(<ChatComposer {...props} />);
    const picker = screen.getByRole("button", { name: "Selecionar modelo de IA" });
    expect(picker).toHaveTextContent("Compact · Extra alto · Fast");
    rerender(<ChatComposer {...props} modelsReady={false} />);
    expect(picker).toHaveTextContent("Compact · Extra alto · Fast");
    expect(picker).not.toHaveTextContent("Indisponível");
    expect(picker).not.toHaveAttribute("aria-invalid", "true");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();

    const next = { ...choice, model: "flexible", reasoning: "high" };
    rerender(<ChatComposer {...props} chatModels={{ ...chatModels, data: { "standard/builder": next } }} modelsReady={false} />);
    expect(picker).toHaveTextContent("Flexible · Alto · Fast");
    expect(picker).not.toHaveAttribute("aria-invalid", "true");
    rerender(<ChatComposer {...props} chatModels={{ ...chatModels, data: { "standard/builder": { ...next, serviceTier: undefined } } }} modelsReady={false} />);
    expect(picker).toHaveTextContent("Flexible · Alto");
    expect(picker).not.toHaveTextContent(/Fast|Indisponível/);
    rerender(<ChatComposer {...props} chatModels={{ ...chatModels, data: { "standard/builder": next } }} />);
    expect(picker).toHaveTextContent("Flexible · Alto · Fast");
    expect(picker).not.toHaveAttribute("aria-invalid", "true");
  });
  it("publishes only a valid effective execution choice for retry, including its reasoning and speed", async () => {
    const changed = vi.fn();
    const fastModels = models.map(group => ({ ...group, providerKind: "openai-codex", models: group.models.map(model => ({ ...model, supportsFast: model.value === "pessoal/compact" })) }));
    const props = { modelGroups: fastModels, onSendMessage: vi.fn(), onExecutionChoiceChange: changed, initialOptions: { ...chatOptions, account: "pessoal", model: "compact", reasoning: "xhigh", serviceTier: "priority" as const } };
    const { rerender } = await renderComposer(<ChatComposer {...props} />);
    await waitFor(() => expect(changed).toHaveBeenLastCalledWith({ executor: "jarvis", account: "pessoal", model: "compact", reasoning: "xhigh", serviceTier: "priority" }));

    rerender(<ChatComposer {...props} modelsReady={false} />);
    await waitFor(() => expect(changed).toHaveBeenLastCalledWith(null));
    const chatModels = { data: { "standard/builder": { account: "pessoal", model: "flexible", reasoning: "high" } }, error: null, saving: true, save: vi.fn(), refresh: vi.fn() };
    rerender(<ChatComposer {...props} chatModels={chatModels} />);
    expect(changed).toHaveBeenLastCalledWith(null);
    rerender(<ChatComposer {...props} chatModels={{ ...chatModels, saving: false }} />);
    await waitFor(() => expect(changed).toHaveBeenLastCalledWith({ executor: "jarvis", account: "pessoal", model: "flexible", reasoning: "high" }));
  });
  it("appends an HTTP analysis reference once, preserves attachments, and uses the existing running-chat send path", async () => {
    const attachment = { id: "doc", conversationId: "c1", name: "contrato.md", mime: "text/markdown", size: 10, kind: "document" as const };
    const drafts = new Map<string, ChatDraft>([["c1", { content: "Meu contexto", parts: [{ type: "text", text: "Meu contexto" }, { type: "attachment", attachment }] }]]);
    const send = vi.fn().mockResolvedValue(true);
    const props = { modelGroups: models, onSendMessage: send, draftKey: "c1", drafts, running: true, initialOptions: { ...chatOptions, account: "pessoal", model: "compact" } };
    const { rerender } = await renderComposer(<ChatComposer {...props} />);
    const insertion = { id: "analysis-1", text: "Analise a execução HTTP historical-run usando http_result. Não reenvie a requisição." };
    rerender(<ChatComposer {...props} draftInsertion={insertion} />);
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Mensagem" })).toHaveTextContent("historical-run"));
    rerender(<ChatComposer {...props} draftInsertion={{ ...insertion }} />);
    expect(drafts.get("c1")?.content.match(/historical-run/g)).toHaveLength(1);
    expect(drafts.get("c1")?.content).toContain("Meu contexto");
    expect(screen.getByText("contrato.md")).toBeVisible();
    expect(send).not.toHaveBeenCalled();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Agendar mensagem" }));
    expect(send).toHaveBeenCalledWith(expect.stringContaining("historical-run"), expect.objectContaining({ account: "pessoal", model: "compact" }), expect.arrayContaining([{ type: "attachment", attachment }]));
    expect(vi.mocked(invoke).mock.calls.some(([command]) => command === "send_http_request")).toBe(false);
  });
  it("confirms an online catalog refresh without reauthenticating and keeps the composer usable", async () => {
    const user = userEvent.setup();
    const refresh = vi.fn().mockResolvedValue({ accounts: [], refreshed: ["openai-codex-pessoal"], failed: [] });
    const notice = vi.spyOn(toast, "success");
    await renderComposer(<ChatComposer modelGroups={models} onSendMessage={vi.fn()} onRefreshModels={refresh} />);
    await user.type(screen.getByRole("textbox", { name: "Mensagem" }), "Rascunho em andamento");
    expect(screen.queryByRole("button", { name: "Atualizar modelos" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Selecionar modelo de IA" }));
    await user.click(await screen.findByRole("menuitem", { name: "Atualizar lista de modelos" }));
    expect(screen.getByRole("alertdialog")).toHaveTextContent("pode demorar");
    expect(screen.getByRole("alertdialog")).toHaveTextContent("Não será necessário entrar nas contas novamente");
    expect(refresh).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Cancelar" }));
    expect(refresh).not.toHaveBeenCalled();
    await waitFor(() => expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument());
    await user.click(screen.getByRole("button", { name: "Selecionar modelo de IA" }));
    await user.click(await screen.findByRole("menuitem", { name: "Atualizar lista de modelos" }));
    await user.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Atualizar modelos" }));
    await waitFor(() => expect(refresh).toHaveBeenCalledTimes(1));
    expect(notice).toHaveBeenCalledWith("Modelos atualizados", expect.anything());
    expect(screen.getByRole("textbox", { name: "Mensagem" })).toHaveTextContent("Rascunho em andamento");
  });
  it("honors a new manual choice over an old remap and still applies later replacements", async () => {
    const source = { account: "pessoal", model: "compact", reasoning: "xhigh" };
    const bindings = [{ itemKey: "chat:c1", source, target: { account: "pessoal", model: "flexible", reasoning: "high" } }];
    const props = { modelGroups: models, onSendMessage: vi.fn(), draftKey: "c1", initialOptions: { ...chatOptions, ...source } };
    const { rerender } = await renderComposer(<ChatComposer {...props} modelBindings={bindings} />);
    const user = userEvent.setup(); const group = await openModel(user, /Compact/);
    await user.click(within(group).getByRole("menuitem", { name: "Extra alto" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("clear_chat_model_binding", { conversationId: "c1", choice: { ...source, executor: "jarvis" } }));
    expect(screen.getByRole("button", { name: "Selecionar modelo de IA" })).toHaveTextContent("Compact · Extra alto");
    rerender(<ChatComposer {...props} modelBindings={[]} />);
    expect(screen.getByRole("button", { name: "Selecionar modelo de IA" })).toHaveTextContent("Compact · Extra alto");
    rerender(<ChatComposer {...props} modelBindings={[{ itemKey: "chat:c1", source, target: { account: "pessoal", model: "plain", reasoning: null } }]} />);
    expect(screen.getByRole("button", { name: "Selecionar modelo de IA" })).toHaveTextContent("Plain");
  });
  it("preserves the draft and reports a removed model instead of selecting another account", async () => {
    const user = userEvent.setup(); const send = vi.fn(); const notice = vi.spyOn(toast, "error");
    const initialOptions = { ...chatOptions, account: "removed", model: "old" };
    await renderComposer(<ChatComposer modelGroups={models} onSendMessage={send} initialOptions={initialOptions} />);
    expect(screen.getByRole("alert")).toHaveTextContent("removed/old");
    expect(screen.getByRole("button", { name: "Selecionar modelo de IA" })).toHaveTextContent("Indisponível");
    await user.type(screen.getByRole("textbox"), "Meu pedido{Enter}");
    expect(send).not.toHaveBeenCalled(); expect(screen.getByRole("textbox")).toHaveTextContent("Meu pedido");
    expect(notice).not.toHaveBeenCalledWith("Chat: modelo indisponível", expect.anything());
  });
  it("uses the explicit chat remap when it arrives, without switching conversations", async () => {
    const user = userEvent.setup(); const send = vi.fn().mockResolvedValue(true);
    const initialOptions = { ...chatOptions, account: "removed", model: "old", reasoning: null };
    const { rerender } = await renderComposer(<ChatComposer modelGroups={models} onSendMessage={send} draftKey="c1" modelsReady={false} initialOptions={initialOptions} />);
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    await user.type(screen.getByRole("textbox"), "Continuar");
    const bindings = [{ itemKey: "chat:c1", source: { account: "removed", model: "old", reasoning: null }, target: { account: "pessoal", model: "compact", reasoning: "xhigh" } }];
    rerender(<ChatComposer modelGroups={models} onSendMessage={send} draftKey="c1" modelsReady initialOptions={initialOptions} modelBindings={bindings} />);
    expect(screen.getByRole("button", { name: "Selecionar modelo de IA" })).toHaveTextContent("Compact · Extra alto");
    await user.click(screen.getByRole("button", { name: "Enviar mensagem" }));
    expect(send).toHaveBeenCalledWith("Continuar", expect.objectContaining({ account: "pessoal", model: "compact", reasoning: "xhigh" }));
  });
  it("selects Designer with its own model profile and sends the direct design flow", async () => {
    const user = userEvent.setup(); const send = vi.fn().mockResolvedValue(true); const save = vi.fn(); const saveChat = vi.fn().mockResolvedValue(true);
    await renderComposer(<ChatComposer modelGroups={models} onSendMessage={send} agentModels={{ data: { "designer/designer": { account: "pessoal", model: "flexible", reasoning: "high" }, "planned/planner": { account: "pessoal", model: "compact", reasoning: "medium" } }, error: null, saving: false, save, refresh: vi.fn() }} chatModels={{ data: {}, error: null, saving: false, save: saveChat, refresh: vi.fn() }} />);
    await user.click(screen.getByRole("button", { name: "Selecionar fluxo" }));
    await user.click(await screen.findByRole("option", { name: "Designer" }));
    expect(screen.getByRole("button", { name: "Selecionar modelo de IA" })).toHaveTextContent("Flexible · Alto");
    await user.type(screen.getByRole("textbox"), "Desenhe o painel{Enter}");
    expect(send).toHaveBeenCalledWith("Desenhe o painel", { executor: "jarvis", account: "pessoal", model: "flexible", reasoning: "high", mode: "build", workflow: "designer", approvalMode: "yolo" });
    const reasoning = await openModel(user, /Compact/);
    await user.click(within(reasoning).getByRole("menuitem", { name: "Extra alto" }));
    expect(saveChat).toHaveBeenCalledWith("designer/designer", { executor: "jarvis", account: "pessoal", model: "compact", reasoning: "xhigh" });
    expect(save).not.toHaveBeenCalled();
  });
  it("does not offer the retired Video workflow", async () => {
    const user = userEvent.setup();
    await renderComposer(<ChatComposer modelGroups={models} onSendMessage={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Selecionar fluxo" }));
    expect(screen.queryByRole("option", { name: "Vídeo" })).not.toBeInTheDocument();
  });
  it("offers final manual validation only for coordinated flows and sends the enabled choice", async () => {
    const user = userEvent.setup(); const send = vi.fn().mockResolvedValue(true);
    await renderComposer(<ChatComposer modelGroups={models} onSendMessage={send} />);
    expect(screen.queryByRole("switch", { name: "Validação manual" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Selecionar fluxo" }));
    await user.click(await screen.findByRole("option", { name: "Planejado" }));
    await user.click(screen.getByRole("button", { name: "Configurações do chat" }));
    const validation = screen.getByRole("switch", { name: "Validação manual" });
    expect(validation).not.toBeChecked();
    expect(validation).toHaveAttribute("data-size", "sm");
    await user.click(validation);
    await user.type(screen.getByRole("textbox", { name: "Mensagem" }), "Implemente o ajuste{Enter}");
    expect(send).toHaveBeenCalledWith("Implemente o ajuste", expect.objectContaining({
      workflow: "planned",
      manualValidation: true,
    }));
  });
  it("preserves the saved automatic publication selection in the next user turn", async () => {
    const user = userEvent.setup(); const send = vi.fn().mockResolvedValue(true);
    const automaticPublication = { commit: true, push: true, pullRequest: false };
    await renderComposer(<ChatComposer modelGroups={models} onSendMessage={send} initialOptions={{ ...chatOptions, account: "pessoal", model: "compact", automaticPublication }} />);
    await user.type(screen.getByRole("textbox", { name: "Mensagem" }), "Implemente o ajuste{Enter}");
    expect(send).toHaveBeenCalledWith("Implemente o ajuste", expect.objectContaining({ automaticPublication }));
  });
  it.each(["planned", "custom"] as const)("asks before replacing %s agents and pending validations", async workflow => {
    const user = userEvent.setup();
    await renderComposer(<ChatComposer
      modelGroups={models}
      onSendMessage={vi.fn()}
      initialOptions={{ ...chatOptions, account: "pessoal", model: "compact", workflow, ...(workflow === "custom" ? { customWorkflowId: "canvas" } : {}) }}
      workflowSnapshot={{
        conversationId: "c1",
        revision: 1,
        flow: workflow,
        agents: [{
          id: "worker", parentId: "main", role: "builder", title: "Implementar ajuste", status: "completed",
          createdAt: 1, updatedAt: 2, startedAt: 1, durationMs: 1_000, currentThought: null, attempts: 1,
          options: { ...chatOptions, account: "pessoal", model: "compact", workflow: "planned" }, beadId: null,
          handoff: null, error: null, activeTurnId: null, pendingApproval: null, pendingQuestion: null,
        }],
        validation: null,
      }}
    />);

    const flow = screen.getByRole("button", { name: "Selecionar fluxo" });
    const originalLabel = flow.textContent ?? "";
    await user.click(flow);
    await user.click(await screen.findByRole("option", { name: "Padrão" }));
    expect(await screen.findByRole("alertdialog")).toHaveTextContent("Trocar para um agente direto?");
    expect(flow).toHaveTextContent(originalLabel);
    await user.click(screen.getByRole("button", { name: "Manter fluxo atual" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument());
    expect(flow).toHaveTextContent(originalLabel);

    await user.click(flow);
    await user.click(await screen.findByRole("option", { name: "Padrão" }));
    await user.click(await screen.findByRole("button", { name: "Trocar fluxo" }));
    expect(flow).toHaveTextContent("Padrão");
  });
  it("switches an individual custom agent directly without discarding a canvas checkpoint", async () => {
    const user = userEvent.setup();
    await renderComposer(<ChatComposer modelGroups={models} onSendMessage={vi.fn()}
      initialOptions={{ ...chatOptions, workflow: "custom", customAgentId: "individual" }}
      workflowSnapshot={{ conversationId: "c1", revision: 1, flow: "custom", agents: [{
        id: "old-worker", parentId: "main", role: "builder", title: "Histórico", status: "completed",
        createdAt: 1, updatedAt: 2, startedAt: 1, durationMs: 1000, currentThought: null, attempts: 1,
        options: chatOptions, beadId: null, handoff: null, error: null, activeTurnId: null,
        pendingApproval: null, pendingQuestion: null,
      }], validation: null }}
    />);
    await user.click(screen.getByRole("button", { name: "Selecionar fluxo" }));
    await user.click(await screen.findByRole("option", { name: "Padrão" }));
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Selecionar fluxo" })).toHaveTextContent("Padrão");
  });
  it("mostra somente provedores e permite navegar pelos três níveis com teclado", async () => {
    const user = userEvent.setup();
    await renderComposer(<ChatComposer modelGroups={models} onSendMessage={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Selecionar modelo de IA" }));
    expect((await screen.findAllByRole("menuitem")).map(item => item.textContent)).toEqual([models[0].provider, "Claude Code", "Muse Code"]);
    screen.getByRole("menuitem", { name: models[0].provider }).focus();
    await user.keyboard("{ArrowRight}");
    const model = await screen.findByRole("menuitem", { name: /Flexible/ });
    model.focus();
    await user.keyboard("{ArrowRight}");
    await user.click(await screen.findByRole("menuitem", { name: "Alto" }));
    expect(screen.getByRole("button", { name: "Selecionar modelo de IA" })).toHaveTextContent("Flexible · Alto");
  });
  it("has no approval selector and blocks the draft during compaction", async () => {
    const user = userEvent.setup(); const send = vi.fn();
    const { rerender } = await renderComposer(<ChatComposer modelGroups={models} onSendMessage={send} />);
    expect(screen.queryByRole("button", { name: "Selecionar autorização de ferramentas" })).not.toBeInTheDocument();
    await user.type(screen.getByRole("textbox"), "Rascunho");
    rerender(<ChatComposer modelGroups={models} onSendMessage={send} compacting />);
    expect(screen.getByRole("textbox")).toHaveAttribute("contenteditable", "false");
    expect(screen.getByRole("button", { name: "Enviar mensagem" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Selecionar modelo de IA" })).toBeDisabled();
    expect(screen.getByRole("group", { name: "Mensagem e opções de envio" })).toHaveAttribute("data-working", "true");
    rerender(<ChatComposer modelGroups={models} onSendMessage={send} />);
    expect(screen.getByRole("textbox")).toHaveTextContent("Rascunho");
    expect(screen.getByRole("textbox")).toHaveAttribute("contenteditable", "true");
  });
  it("allows typing and queueing during a run while locking all selectors", async () => {
    const user = userEvent.setup(); const send = vi.fn().mockResolvedValue(true);
    const options = { ...chatOptions, account: "pessoal", model: "compact" };
    await renderComposer(<ChatComposer modelGroups={models} onSendMessage={send} running initialOptions={{ ...options, approvalMode: "manual" }} />);
    for (const name of ["Selecionar modelo de IA", "Selecionar fluxo"]) expect(screen.getByRole("button", { name })).toBeDisabled();
    expect(screen.getByRole("textbox")).toHaveAttribute("contenteditable", "true");
    await user.type(screen.getByRole("textbox"), "Depois verifique os testes{Enter}");
    expect(send).toHaveBeenCalledWith("Depois verifique os testes", { ...options, approvalMode: "yolo" });
    expect(screen.getByRole("textbox").textContent).toBe("");
    expect(screen.getByRole("button", { name: "Interromper execução" })).toBeEnabled();
  });

  it("acknowledges a fast Enter immediately and preserves text typed while the request is pending", async () => {
    const user = userEvent.setup(); let resolve!: (value: boolean) => void;
    const send = vi.fn(() => new Promise<boolean>(done => { resolve = done; }));
    await renderComposer(<ChatComposer modelGroups={models} onSendMessage={send} running />);
    const field = screen.getByRole("textbox");
    await user.type(field, "Pedido{Enter}");
    expect(field).toHaveTextContent(/^$/);
    expect(field).toHaveAttribute("contenteditable", "true");
    await user.type(field, "Próxima mensagem");
    await act(async () => resolve(true));
    expect(field).toHaveTextContent("Próxima mensagem");
    expect(send).toHaveBeenCalledTimes(1);
  });

  it("restores a rejected submission without erasing the next draft", async () => {
    const user = userEvent.setup(); let resolve!: (value: boolean) => void;
    const send = vi.fn(() => new Promise<boolean>(done => { resolve = done; }));
    await renderComposer(<ChatComposer modelGroups={models} onSendMessage={send} />);
    const field = screen.getByRole("textbox");
    await user.type(field, "Pedido{Enter}");
    await user.type(field, "Próxima mensagem");
    await act(async () => resolve(false));
    await waitFor(() => expect(field).toHaveTextContent("Pedido"));
    expect(field).toHaveTextContent("Próxima mensagem");
  });

  it("restores removed queued text after the existing draft and offers resume when paused", async () => {
    const user = userEvent.setup(); const remove = vi.fn().mockResolvedValue({ content: "Verifique o build" }); const resume = vi.fn().mockResolvedValue(undefined);
    await renderComposer(<ChatComposer modelGroups={models} onSendMessage={vi.fn()} queuedMessages={[{ id: "q1", content: "Verifique o build", options: chatOptions }]} onRemoveQueued={remove} onResumeQueue={resume} />);
    await user.type(screen.getByRole("textbox"), "Meu rascunho");
    await user.click(screen.getByRole("button", { name: "Editar mensagem 1" }));
    expect(remove).toHaveBeenCalledWith("q1");
    expect(screen.getByRole("textbox")).toHaveTextContent("Meu rascunhoVerifique o build");
    expect(screen.getByRole("textbox")).toHaveFocus();
    await user.click(screen.getByRole("button", { name: "Continuar fila" }));
    expect(resume).toHaveBeenCalledTimes(1);
  });

  it("restores a pending cancellation to its original conversation after switching", async () => {
    const user = userEvent.setup(); const drafts = new Map<string, ChatDraft>();
    let resolve!: (value: ChatDraft) => void;
    const remove = vi.fn(() => new Promise<ChatDraft>(done => { resolve = done; }));
    const { rerender } = await renderComposer(<ChatComposer key="first" draftKey="first" drafts={drafts} modelGroups={models} onSendMessage={vi.fn()} queuedMessages={[{ id: "q1", content: "Pedido", options: chatOptions }]} onRemoveQueued={remove} />);
    await user.click(screen.getByRole("button", { name: "Editar mensagem 1" }));
    rerender(<ChatComposer key="second" draftKey="second" drafts={drafts} modelGroups={models} onSendMessage={vi.fn()} />);
    await user.type(screen.getByRole("textbox"), "Outra conversa");
    await act(async () => resolve({ content: "Pedido" }));
    expect(screen.getByRole("textbox")).toHaveTextContent("Outra conversa");
    rerender(<ChatComposer key="first" draftKey="first" drafts={drafts} modelGroups={models} onSendMessage={vi.fn()} />);
    await waitFor(() => expect(screen.getByRole("textbox")).toHaveTextContent("Pedido"));
  });
  it("uses YOLO for legacy Manual conversations and keeps rejected drafts", async () => {
    const user = userEvent.setup();
    const send = vi.fn().mockResolvedValue(false);
    await renderComposer(<ChatComposer modelGroups={models} onSendMessage={send} initialOptions={{ ...chatOptions, account: "pessoal", model: "compact", reasoning: "medium", approvalMode: "manual" }} />);
    screen.getByRole("button", { name: "Selecionar fluxo" }).focus();
    await user.keyboard("{Enter}");
    await user.click(await screen.findByRole("option", { name: /Plan/ }));
    await user.type(screen.getByRole("textbox"), "Analise o projeto{Enter}");
    expect(send).toHaveBeenCalledWith("Analise o projeto", { executor: "jarvis", account: "pessoal", model: "compact", reasoning: "medium", mode: "build", workflow: "planned", approvalMode: "yolo" });
    await waitFor(() => expect(screen.getByRole("textbox")).toHaveTextContent("Analise o projeto"));
  });
  it("uses the provider default and offers only this model's levels", async () => {
    const user = userEvent.setup();
    await renderComposer(<ChatComposer modelGroups={models} onSendMessage={vi.fn()} />);
    const button = screen.getByRole("button", { name: "Selecionar modelo de IA" });
    expect(button).toHaveTextContent("Compact · Médio");

    const group = await openModel(user, /Compact/);
    expect(within(group).getAllByRole("menuitem").map(item => item.textContent)).toEqual(["Médio", "Extra alto"]);
    await user.click(within(group).getByRole("menuitem", { name: "Extra alto" }));
    expect(button).toHaveTextContent("Compact · Extra alto");
  });

  it("offers disabled and minimal reasoning only when the selected model reports them", async () => {
    const user = userEvent.setup();
    await renderComposer(<ChatComposer modelGroups={models} onSendMessage={vi.fn()} />);
    const group = await openModel(user, /Flexible/);
    expect(within(group).getAllByRole("menuitem").map(item => item.textContent)).toEqual(["Desativado", "Mínimo", "Alto"]);
    await user.click(within(group).getByRole("menuitem", { name: "Desativado" }));
    expect(screen.getByRole("button", { name: "Selecionar modelo de IA" })).toHaveTextContent("Flexible · Desativado");
  });

  it("selects a model without reported levels without inventing a reasoning menu", async () => {
    const user = userEvent.setup();
    await renderComposer(<ChatComposer modelGroups={models} onSendMessage={vi.fn()} />);
    screen.getByRole("button", { name: "Selecionar modelo de IA" }).focus();
    await user.keyboard("{Enter}");
    (await screen.findAllByRole("menuitem"))[0].focus();
    await user.keyboard("{ArrowRight}");
    const plain = await screen.findByRole("menuitem", { name: "Plain" });
    expect(plain).not.toHaveAttribute("aria-haspopup");
    await user.click(plain);
    expect(screen.getByRole("button", { name: "Selecionar modelo de IA" })).toHaveTextContent(/^OpenAI Codex · pessoal · Plain$/);
  });

  it("requires reviewing a reasoning level that is no longer available", async () => {
    const user = userEvent.setup();
    const { rerender } = await renderComposer(<ChatComposer modelGroups={models} onSendMessage={vi.fn()} />);
    const group = await openModel(user, /Compact/);
    await user.click(within(group).getByRole("menuitem", { name: "Extra alto" }));

    rerender(<ChatComposer modelGroups={[{ provider: models[0].provider, models: [{
      ...models[0].models[0], reasoningLevels: ["low", "medium"], defaultReasoningLevel: "low",
    }] }]} onSendMessage={vi.fn()} />);
    expect(screen.getByRole("button", { name: "Selecionar modelo de IA" })).toHaveTextContent("Compact · Extra alto");
    expect(screen.getByRole("alert")).toHaveTextContent("indisponível");
  });

  it("keeps a removed selection visible until the user replaces it", async () => {
    const user = userEvent.setup();
    const { rerender } = await renderComposer(<ChatComposer modelGroups={models} onSendMessage={vi.fn()} />);
    const group = await openModel(user, /Compact/);
    await user.click(within(group).getByRole("menuitem", { name: "Extra alto" }));

    rerender(<ChatComposer modelGroups={[{ provider: "OpenAI Codex · trabalho", models: [{
      ...models[0].models[0], value: "trabalho/compact", defaultReasoningLevel: "medium",
    }] }]} onSendMessage={vi.fn()} />);
    expect(screen.getByRole("button", { name: "Selecionar modelo de IA" })).toHaveTextContent("compact · Indisponível");
    expect(screen.getByRole("alert")).toHaveTextContent("modelo indisponível");
    expect(screen.getByRole("button", { name: "Selecionar modelo de IA" })).toHaveAttribute("aria-invalid", "true");

    rerender(<ChatComposer modelGroups={[]} onSendMessage={vi.fn()} />);
    expect(screen.getByRole("button", { name: "Selecionar modelo de IA" })).toHaveTextContent("compact · Indisponível");
  });

  it("uses the first reported level when no default exists and preserves unknown identifiers", async () => {
    const user = userEvent.setup();
    await renderComposer(<ChatComposer modelGroups={[{ provider: "OpenAI Codex", models: [{
      value: "pessoal/new", label: "New", reasoningLevels: ["future", "constructor"], defaultReasoningLevel: null,
    }] }]} onSendMessage={vi.fn()} />);
    expect(screen.getByRole("button", { name: "Selecionar modelo de IA" })).toHaveTextContent("New · future");
    const group = await openModel(user, /New/);
    await user.click(within(group).getByRole("menuitem", { name: "constructor" }));
    expect(screen.getByRole("button", { name: "Selecionar modelo de IA" })).toHaveTextContent("New · constructor");
  });
});
