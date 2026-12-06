import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen, type EventCallback } from "@tauri-apps/api/event";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { FileWorkspace } from "@/components/files/FileWorkspace";
import { AssistantMessageTurn } from "@/components/chat/AssistantMessageTurn";
import { ArtifactLibrary } from "./ArtifactLibrary";
import type { Artifact } from "@/core/artifacts";
import { useArtifactWorkspace, type ArtifactTab } from "@/hooks/use-artifact-workspace";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

const report = { id: "report", revision: 1, title: "Relatório semanal", filename: "relatorio.md", mime: "text/markdown", size: 36, updatedAt: 1735689600 } satisfies Artifact;
const dashboard = { ...report, id: "dashboard", title: "Painel de estoque", filename: "painel.htm", mime: "text/html" } satisfies Artifact;
const html = "<h1>Estoque</h1><button>Atualizar</button>";
let notify: EventCallback<unknown> | undefined;

function Workspace({ onRevise }: { onRevise?: (artifact: Artifact) => void }) {
  const [cache] = useState(() => new Map<string, ArtifactTab[]>());
  const [draft, setDraft] = useState("em andamento");
  const artifacts = useArtifactWorkspace("conversation", "project", cache);
  return <><FileWorkspace artifacts={artifacts} onReviseArtifact={artifact => { artifacts.select(null); onRevise?.(artifact); }}>
    <input aria-label="Rascunho do chat" value={draft} onChange={event => setDraft(event.target.value)} />
  </FileWorkspace><aside aria-label="Lateral direita"><ArtifactLibrary workspace={artifacts} /></aside></>;
}

beforeEach(() => {
  notify = undefined;
  vi.mocked(listen).mockImplementation(async (event, handler) => { if (event === "artifacts:changed") notify = handler; return () => {}; });
  vi.mocked(invoke).mockReset().mockImplementation(async (command, input) => {
    if (command === "list_project_artifacts") return { items: [report], hasMore: false };
    if (command === "read_project_artifact") {
      const id = typeof input === "object" && input !== null && "artifactId" in input ? input.artifactId : null;
      const artifact = id === dashboard.id ? dashboard : report;
      return { artifact, versions: [artifact], preview: { kind: "text", value: id === dashboard.id ? html : "# Resumo da operação" } };
    }
    if (command === "import_project_artifact") return report;
    if (command === "export_project_artifact") return true;
    throw new Error(`Unexpected command ${command}`);
  });
});

afterEach(() => vi.unstubAllGlobals());

it("opens a published artifact in its own tab and keeps the chat draft available", { timeout: 15000 }, async () => {
  const createObjectURL = vi.fn(() => "blob:test-preview");
  const revokeObjectURL = vi.fn();
  vi.stubGlobal("URL", class extends URL { static createObjectURL = createObjectURL; static revokeObjectURL = revokeObjectURL; });
  const user = userEvent.setup();
  const revise = vi.fn();
  render(<Workspace onRevise={revise} />);

  const publish = (conversationId: string, projectId: string) => act(() => notify?.({ event: "artifacts:changed", id: 1, payload: { conversationId, projectId, artifact: dashboard, saved: true, open: true } }));
  publish("other-conversation", "other-project");
  expect(screen.queryByRole("tab", { name: dashboard.title })).not.toBeInTheDocument();
  publish("conversation", "project");
  const preview = await screen.findByTitle(`Prévia de ${dashboard.title}`);
  expect(preview).toHaveAttribute("sandbox", "allow-scripts");
  expect(preview).toHaveAttribute("src", "blob:test-preview");
  expect(screen.getByRole("tab", { name: dashboard.title })).toHaveAttribute("aria-selected", "true");

  await user.click(screen.getByRole("button", { name: "Código-fonte" }));
  expect(screen.getByLabelText("Conteúdo do artefato")).toHaveTextContent(html);
  expect(revokeObjectURL).toHaveBeenCalledWith("blob:test-preview");
  await user.click(screen.getByRole("button", { name: `Fechar artefato ${dashboard.title}` }));
  expect(screen.getByRole("tab", { name: "Chat" })).toHaveAttribute("aria-selected", "true");
  expect(screen.queryByRole("tab", { name: "Artefatos" })).not.toBeInTheDocument();
  await user.click(await within(screen.getByRole("complementary", { name: "Lateral direita" })).findByRole("button", { name: /Relatório semanal/ }));
  expect(await screen.findByRole("heading", { name: "Resumo da operação" })).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Pedir ajustes" }));
  expect(revise).toHaveBeenCalledWith(report);
  expect(screen.getByRole("textbox", { name: "Rascunho do chat" })).toHaveValue("em andamento");
});

it("imports through the active library and exports the exact displayed version", async () => {
  vi.mocked(invoke).mockResolvedValueOnce({ items: [], hasMore: false });
  const user = userEvent.setup();
  render(<Workspace />);
  expect(await screen.findByText("Peça a um bot para criar um artefato ou adicione um arquivo local.")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Adicionar arquivo" }));
  expect(await screen.findByRole("heading", { name: "Resumo da operação" })).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Salvar" }));
  expect(invoke).toHaveBeenCalledWith("import_project_artifact", { conversationId: "conversation" });
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("export_project_artifact", { conversationId: "conversation", artifactId: report.id, revision: 1 }));
});

it("previews the embedded image and shows its editable reference in the source", async () => {
  const source = '<img alt="Praia" src="jarvis-image:original">';
  const rendered = '<img alt="Praia" src="data:image/png;jarvis-id=original;base64,AAAA">';
  vi.mocked(invoke).mockImplementation(async (command) => {
    if (command === "list_project_artifacts") return { items: [dashboard], hasMore: false };
    if (command === "read_project_artifact") return { artifact: dashboard, versions: [dashboard], preview: { kind: "html", value: { rendered, source } } };
    throw new Error(`Unexpected command ${command}`);
  });
  const createObjectURL = vi.fn(() => "blob:image-preview");
  vi.stubGlobal("URL", class extends URL { static createObjectURL = createObjectURL; static revokeObjectURL = vi.fn(); });
  const user = userEvent.setup();
  render(<Workspace />);
  const library = within(screen.getByRole("complementary", { name: "Lateral direita" }));
  await user.click(await library.findByRole("button", { name: /Painel de estoque/ }));
  const preview = await screen.findByTitle(`Prévia de ${dashboard.title}`);
  expect(preview).toHaveAttribute("sandbox", "allow-scripts");
  expect(preview).toHaveAttribute("src", "blob:image-preview");
  expect(createObjectURL).toHaveBeenCalledWith(expect.any(Blob));
  await user.click(screen.getByRole("button", { name: "Código-fonte" }));
  const code = screen.getByLabelText("Conteúdo do artefato");
  expect(code).toHaveTextContent(source);
  expect(code).not.toHaveTextContent("base64");
});

it("reopens a saved artifact from its chat card", async () => {
  const onOpenArtifact = vi.fn();
  const user = userEvent.setup();
  render(<AssistantMessageTurn onOpenArtifact={onOpenArtifact} message={{
    id: "turn", role: "assistant", content: "Documento pronto.", timestamp: "17:00",
    work: { durationSeconds: 1, steps: [{ thinking: "", commentary: "", tools: [{ id: "publish", name: "artifact_publish", status: "completed", args: { _jarvisHistoryDetailsDeferred: true }, output: JSON.stringify({ artifact: report }) }] }] },
  }} />);
  await user.click(screen.getByRole("button", { name: `Abrir artefato ${report.title}` }));
  expect(onOpenArtifact).toHaveBeenCalledWith(report);
});
