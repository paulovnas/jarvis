import { invoke } from "@tauri-apps/api/core";
import { z } from "zod";
import { modelChoiceSchema } from "./workflow-catalog";

const appearanceSchema = z.object({
  shape: z.enum(["round", "square", "diamond", "triangle", "hexagon", "star", "moon", "cloud", "drop", "flame", "pebble", "seed", "petal", "comet"]),
  color: z.string(),
  eyes: z.enum(["round", "wide", "sleepy", "smiling", "focused"]),
});
const sectionSchema = z.object({ id: z.string(), name: z.string(), collapsed: z.boolean().optional() });
export const MAX_PARALLEL_SUBAGENTS = 4;
const subagentSettingsSchema = z.object({
  enabled: z.boolean(),
  maxParallel: z.number().int().min(1).max(MAX_PARALLEL_SUBAGENTS),
  models: z.array(modelChoiceSchema.omit({ fallback: true })),
});
export const botTargetSchema = z.object({ kind: z.enum(["bot", "group"]), id: z.string() });
const botSchema = z.object({
  id: z.string(), name: z.string(), description: z.string(), instructions: z.string(),
  soul: z.string(), memory: z.string(), model: modelChoiceSchema.nullable(), appearance: appearanceSchema,
  sectionId: z.string().nullable(), conversationId: z.string().nullable(), isDefault: z.boolean(),
  computerUseEnabled: z.boolean().optional(),
  subagents: subagentSettingsSchema.optional(),
  scopeProjectId: z.string().nullish(),
});
const groupWelcomeSchema = z.object({ botId: z.string(), botName: z.string(), createdAt: z.number(), recipientName: z.string().optional() });
const groupSchema = z.object({
  id: z.string(), workspaceId: z.string(), name: z.string(), path: z.string(), icon: z.string(), color: z.string(),
  sectionId: z.string().nullable(), adminBotId: z.string(), memberBotIds: z.array(z.string()), conversationId: z.string().nullable(),
  botChats: z.array(z.object({ botId: z.string(), conversationId: z.string(), open: z.boolean() })).optional(),
  welcome: groupWelcomeSchema.nullish(),
});
const snapshotSchema = z.object({
  migration: z.enum(["pending", "completed"]),
  bots: z.array(botSchema), groups: z.array(groupSchema), sections: z.array(sectionSchema),
  order: z.array(botTargetSchema).optional(),
});
export const companionRosterSchema = z.object({
  bots: z.array(botSchema.pick({ id: true, name: true, appearance: true, conversationId: true, scopeProjectId: true })),
  groups: z.array(groupSchema.pick({ id: true, name: true, adminBotId: true, memberBotIds: true, conversationId: true, welcome: true })),
});

export type BotsSnapshot = z.infer<typeof snapshotSchema>;
export type BotAppearance = z.infer<typeof appearanceSchema>;
export type GroupWelcome = z.infer<typeof groupWelcomeSchema>;
export type SubagentSettings = z.infer<typeof subagentSettingsSchema>;
export const defaultSubagents: SubagentSettings = { enabled: false, maxParallel: 2, models: [] };
export type BotTarget = z.infer<typeof botTargetSchema>;
export type BotMove = { target: BotTarget; sectionId: string | null; before: BotTarget | null };
export type BotConversation = { recipient: BotsSnapshot["bots"][number]; members: BotsSnapshot["bots"]; bots: BotsSnapshot["bots"]; welcome?: GroupWelcome | null };

export function botMentionToken(bot: { id: string; name: string }, members: readonly { id: string; name: string }[]) {
  const duplicate = members.some(member => member.id !== bot.id && member.name.toLowerCase() === bot.name.toLowerCase());
  return duplicate || bot.name.includes('"') ? `@${bot.id}` : `@"${bot.name}"`;
}

/** This previews the selected model only. The native router decides who receives a message. */
export function previewBotRecipient(conversation: BotConversation, content: string) {
  const input = content.toLowerCase();
  const vocative = input.trimStart().match(/^([^,:]+)[,:]/u)?.[1].trimEnd();
  if (vocative) {
    const addressed = conversation.members.filter(member => member.name.toLowerCase() === vocative);
    if (addressed.length === 1) return addressed[0];
  }
  const word = /[\p{L}\p{N}_@-]$/u;
  for (const mention of input.matchAll(/@/g)) {
    if (word.test(input.slice(0, mention.index))) continue;
    const tail = input.slice(mention.index + 1);
    const quoted = tail.startsWith('"');
    const candidate = quoted ? tail.slice(1).match(/^([^"]*)"/)?.[1] : tail;
    if (!candidate) continue;
    let bestLength = 0;
    let bestPreferred = false;
    let selected: BotConversation["recipient"] | undefined;
    for (const member of conversation.members) {
      for (const [key, preferred] of [[member.name.toLowerCase(), quoted], [member.id.toLowerCase(), !quoted]] as const) {
        if (key.length < bestLength || key.length === bestLength && (!preferred || bestPreferred)) continue;
        if (quoted ? candidate === key : candidate.startsWith(key) && !word.test(candidate.slice(key.length, key.length + 1))) {
          selected = member;
          bestLength = key.length;
          bestPreferred = preferred;
        }
      }
    }
    if (selected) return selected;
  }
  return conversation.recipient;
}

export async function readBots() {
  return snapshotSchema.parse(await invoke("get_bots_snapshot"));
}

export async function migrateBots() {
  const snapshot = snapshotSchema.parse(await invoke("migrate_bots"));
  if (snapshot.migration !== "completed") throw new Error("A migração de bots ainda não foi concluída.");
  return snapshot;
}

export async function mutateBots(command: "save_bot" | "save_bot_model" | "save_bot_group" | "save_bot_section" | "delete_bot" | "delete_bot_section" | "open_project_bot_chat" | "collapse_bot_section", args: Record<string, unknown>) {
  return snapshotSchema.parse(await invoke(command, args));
}

export async function moveBotSidebarEntry(placement: BotMove) {
  return snapshotSchema.parse(await invoke("move_bot_sidebar_entry", { placement }));
}

export async function moveBotSidebarSection(sectionId: string, beforeSectionId: string | null) {
  return snapshotSchema.parse(await invoke("move_bot_sidebar_section", { sectionId, beforeSectionId }));
}
