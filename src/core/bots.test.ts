import { describe, expect, it } from "vitest";
import { previewBotRecipient, type BotConversation } from "./bots";

const bot = (id: string, name: string): BotConversation["recipient"] => ({
  id, name, description: "", instructions: "", soul: "", memory: "", model: null,
  appearance: { shape: "round", color: "cyan", eyes: "wide" }, sectionId: null, conversationId: null, isDefault: false,
});

describe("group model preview", () => {
  const recipient = bot("admin", "Planejador");
  const ana = bot("ana", "Ana");
  const review = bot("code-review", "Ana Revisora");
  const conversation = { recipient, members: [recipient, ana, review], bots: [recipient, ana, review] };

  it("uses the admin for ordinary text and the first complete, longest mention for addressed text", () => {
    expect(previewBotRecipient(conversation, "Analise ana@exemplo.com")).toBe(recipient);
    expect(previewBotRecipient(conversation, "@Ana Revisora, verifique a correção. @Ana")).toBe(review);
    expect(previewBotRecipient(conversation, 'Olá, @"Ana Revisora"')).toBe(review);
    expect(previewBotRecipient(conversation, "@code-review")).toBe(review);
    expect(previewBotRecipient(conversation, "@Anabela")).toBe(recipient);
  });

  it("follows a leading addressee when another bot is named inside the request", () => {
    expect(previewBotRecipient(conversation, "Planejador, peça a @Ana Revisora para responder.")).toBe(recipient);
    expect(previewBotRecipient(conversation, "Ana: mostre isso a @Planejador.")).toBe(ana);
  });
});
