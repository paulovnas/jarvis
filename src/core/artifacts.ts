import { invoke } from "@tauri-apps/api/core";
import { z } from "zod";
import type { ToolCallItem } from "@/components/chat/types";

export const artifactSchema = z.object({
  id: z.string().min(1), revision: z.number().int().positive(), title: z.string(),
  filename: z.string(), mime: z.string(), size: z.number().int().nonnegative(), updatedAt: z.number().int(),
});
export type Artifact = z.infer<typeof artifactSchema>;

export const artifactChangeSchema = z.object({
  conversationId: z.string(), projectId: z.string().nullable(),
  artifact: artifactSchema, open: z.boolean(), saved: z.boolean(),
});

const pageSchema = z.object({ items: z.array(artifactSchema), hasMore: z.boolean() });
const detailsSchema = z.object({
  artifact: artifactSchema,
  versions: z.array(artifactSchema),
  preview: z.discriminatedUnion("kind", [
    z.object({ kind: z.literal("text"), value: z.string() }),
    z.object({ kind: z.literal("html"), value: z.object({ rendered: z.string(), source: z.string() }) }),
    z.object({ kind: z.literal("image"), value: z.string() }),
    z.object({ kind: z.literal("pdfText"), value: z.string() }),
    z.object({ kind: z.literal("file") }),
  ]),
});
export type ArtifactPage = z.infer<typeof pageSchema>;
export type ArtifactDetails = z.infer<typeof detailsSchema>;

export async function listArtifacts(conversationId: string, query: string, page: number) {
  return pageSchema.parse(await invoke("list_project_artifacts", { conversationId, query, page }));
}

export async function readArtifact(conversationId: string, artifactId: string, revision?: number) {
  return detailsSchema.parse(await invoke("read_project_artifact", { conversationId, artifactId, revision: revision ?? null }));
}

export async function importArtifact(conversationId: string) {
  return artifactSchema.nullable().parse(await invoke("import_project_artifact", { conversationId }));
}

export function exportArtifact(conversationId: string, artifact: Artifact) {
  return invoke<boolean>("export_project_artifact", { conversationId, artifactId: artifact.id, revision: artifact.revision });
}

export function artifactReceipt(tool: ToolCallItem): Artifact | null {
  if (tool.status !== "completed" || (tool.name !== "artifact_publish" && tool.name !== "artifact_open") || !tool.output) return null;
  try {
    const receipt = z.object({ artifact: artifactSchema }).safeParse(JSON.parse(tool.output));
    return receipt.success ? receipt.data.artifact : null;
  } catch {
    return null;
  }
}

export function artifactSize(bytes: number): string {
  const format = new Intl.NumberFormat("pt-BR", { maximumFractionDigits: 1 });
  if (bytes < 1024) return `${format.format(bytes)} B`;
  if (bytes < 1024 * 1024) return `${format.format(bytes / 1024)} KB`;
  return `${format.format(bytes / (1024 * 1024))} MB`;
}
