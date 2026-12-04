import { z } from "zod";

export const ACTIVE_CORE_IDS = ["context-mode", "ponytail", "beads", "context7", "lsp", "comfyui", "graft"] as const;
export const coreIdSchema = z.enum([...ACTIVE_CORE_IDS, "impeccable", "open-design", "hyperframes", "audiovisual", "openmontage"]);
export type CoreId = z.infer<typeof coreIdSchema>;
type ActiveCoreId = (typeof ACTIVE_CORE_IDS)[number];
export const optionalCore = (id: CoreId) => id === "context7";
export const coreDownloadSchema = z.object({
  receivedBytes: z.number().int().nonnegative(), totalBytes: z.number().int().positive().nullable(),
});
export const coreDownloadEventSchema = z.object({ id: coreIdSchema, download: coreDownloadSchema });
export const browserRuntimeSchema = z.object({
  version: z.string().min(1), state: z.enum(["included", "development", "unavailable"]),
  diagnostics: z.array(z.object({ label: z.string(), passed: z.boolean(), message: z.string() })),
});
export type BrowserRuntime = z.infer<typeof browserRuntimeSchema>;
export const coreSnapshotSchema = z.object({
  ready: z.boolean(), checking: z.boolean(),
  browserRuntime: browserRuntimeSchema.optional(),
  items: z.array(z.object({
    id: coreIdSchema, name: z.string(), repository: z.string().url(),
    installedVersion: z.string().nullable(), latestVersion: z.string().nullable(),
    installed: z.boolean(), configured: z.boolean(), updateAvailable: z.boolean(), stage: z.string().nullable(), error: z.string().nullable(),
    bundled: z.boolean().default(false),
    download: coreDownloadSchema.nullable(),
    healthError: z.string().nullable().default(null),
    diagnostics: z.array(z.object({ label: z.string(), passed: z.boolean(), message: z.string() })).default([]),
  })).refine(items => {
    const ids = new Set(items.map(item => item.id));
    if (ids.size !== items.length) return false;
    return ACTIVE_CORE_IDS.every(id => ids.has(id));
  }),
}).refine(value => value.ready === value.items.filter(activeCoreItem).every(item => optionalCore(item.id) || (item.installed && item.configured && !item.healthError)));
export type CoreSnapshot = z.infer<typeof coreSnapshotSchema>;
export function activeCoreItem<Item extends { id: CoreId }>(item: Item): item is Item & { id: ActiveCoreId } {
  return ACTIVE_CORE_IDS.some(id => item.id === id);
}
export function coreError(cause: unknown): string {
  const error = z.object({ message: z.string().min(1) }).safeParse(cause);
  return error.success ? error.data.message : "Não foi possível acessar o Core. Tente novamente.";
}
