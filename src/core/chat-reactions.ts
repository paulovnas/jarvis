import { invoke } from "@tauri-apps/api/core";
import { z } from "zod";

export const reactionOptions = {
  "👍": "Curtir", "👀": "De olho", "❤️": "Amei", "🎉": "Celebrar", "😂": "Risada", "✅": "Confirmar",
  "🙌": "Comemorar", "🙏": "Agradecer", "🔥": "Fogo", "🚀": "Foguete", "👏": "Aplaudir",
  "🤔": "Pensativo", "🫡": "Continência",
} as const;
export type ReactionEmoji = keyof typeof reactionOptions;

const targetSchema = z.object({ turnId: z.string(), kind: z.enum(["user", "correction", "group", "response"]), messageId: z.string() });
const reactionSchema = targetSchema.extend({ actorId: z.string(), actorName: z.string(), emoji: z.enum(Object.keys(reactionOptions) as [ReactionEmoji, ...ReactionEmoji[]]) });
export type ReactionTarget = z.infer<typeof targetSchema>;
export type ChatReaction = z.infer<typeof reactionSchema>;
export const reactionKey = ({ turnId, kind, messageId }: ReactionTarget) => JSON.stringify([turnId, kind, messageId]);

export function isRepeatedReaction(text: string, reactions: readonly ChatReaction[], botId: string) {
  if (!text.trim()) return false;
  const emojis = reactions.filter(reaction => reaction.actorId === botId).map(reaction => reaction.emoji);
  return emojis.length > 0 && !emojis.reduce((rest, emoji) => rest.split(emoji.replace(/\uFE0F/g, "")).join(""), text.replace(/\uFE0F/g, "")).trim();
}

export async function listChatReactions(conversationId: string, turnIds: string[]) {
  return z.array(reactionSchema).parse(await invoke("list_chat_reactions", { conversationId, turnIds }));
}

export async function setChatReaction(conversationId: string, target: ReactionTarget, emoji: ReactionEmoji, enabled: boolean) {
  await invoke("set_chat_reaction", { conversationId, change: { target, emoji, enabled } });
}
