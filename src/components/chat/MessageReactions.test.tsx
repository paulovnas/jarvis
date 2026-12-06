import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import type { ChatReaction } from "@/core/chat-reactions";
import { MessageReactions } from "./MessageReactions";

it("shows who reacted and lets the user remove only their reaction", async () => {
  const target = { turnId: "turn", messageId: "turn", kind: "user" } as const;
  const reactions: ChatReaction[] = [
    { ...target, actorId: "bot", actorName: "Construtor", emoji: "👀" },
    { ...target, actorId: "", actorName: "Você", emoji: "👀" },
  ];
  const onChange = vi.fn().mockResolvedValue(undefined);
  const user = userEvent.setup();
  render(<MessageReactions reactions={reactions} onChange={onChange} />);
  await user.click(screen.getByRole("button", { name: "De olho, 2 reações" }));
  const authors = await screen.findByRole("list");
  expect(within(authors).getByText("Construtor")).toBeVisible();
  expect(within(authors).getByText("Você")).toBeVisible();
  await user.click(within(authors).getByRole("button", { name: "Remover minha reação 👀" }));
  expect(onChange).toHaveBeenCalledExactlyOnceWith("👀", false);
});
