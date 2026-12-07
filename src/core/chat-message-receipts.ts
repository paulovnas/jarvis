import { z } from "zod";
import { reactionKey, type ReactionTarget } from "./chat-reactions";

export const chatMessageReceiptBatchSize = 64;
export const chatMessageReceiptAnchor = "data-chat-receipt-target";
export const chatMessageTargetSchema = z.object({
  turnId: z.string(),
  kind: z.enum(["user", "correction", "group", "response"]),
  messageId: z.string(),
});
const speakerSchema = z.object({ id: z.string(), name: z.string() });
const timestamp = z.number().int().nonnegative().nullable();
const participantReceiptSchema = z.object({
  participant: speakerSchema,
  deliveredAt: timestamp,
  seenAt: timestamp,
  unavailableAt: timestamp,
});
const receiptSchema = z.object({
  target: chatMessageTargetSchema,
  sender: speakerSchema,
  recipient: speakerSchema,
  participants: z.array(participantReceiptSchema),
});

export const chatMessageReceiptsSchema = z.array(receiptSchema);
export type ChatMessageReceipt = z.infer<typeof receiptSchema>;
export type ChatMessageParticipantReceipt = z.infer<typeof participantReceiptSchema>;
export type MarkChatMessagesSeen = (conversationId: string, targets: ReactionTarget[]) => Promise<unknown>;
export type MessageReceiptLookup = (target: ReactionTarget) => ChatMessageReceipt | undefined;

export function indexChatMessageReceipts(receipts: ChatMessageReceipt[]) {
  return new Map(receipts.map(receipt => [reactionKey(receipt.target), receipt]));
}

export function humanMayMarkSeen(receipt: ChatMessageReceipt) {
  return receipt.sender.id !== "human" && (receipt.target.kind === "group" || receipt.target.kind === "response")
    && receipt.participants.some(entry => entry.participant.id === "human" && entry.deliveredAt !== null && entry.seenAt === null);
}
