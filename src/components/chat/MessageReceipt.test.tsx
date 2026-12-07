import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";
import { chatMessageReceiptAnchor, type ChatMessageReceipt } from "@/core/chat-message-receipts";
import { MessageReceipt } from "./MessageReceipt";

const human = { id: "human", name: "Dona da conversa" };
const sender = { id: "sender", name: "Validador" };
const recipient = { id: "recipient", name: "Agente de revisão com nome longo" };
const pending = { participant: recipient, deliveredAt: null, seenAt: null, unavailableAt: null };
const receipt: ChatMessageReceipt = {
  target: { turnId: "t1", kind: "group", messageId: "m1" },
  sender, recipient, participants: [pending, { participant: human, deliveredAt: 1000, seenAt: 2000, unavailableAt: null }],
};

it("uses the intended recipient's state and shows named participants with local timestamps by keyboard", async () => {
  const user = userEvent.setup();
  render(<MessageReceipt receipt={receipt} observe />);
  const control = screen.getByRole("button", { name: "Aguardando destinatário · detalhes da mensagem" });
  expect(control).not.toHaveAttribute(chatMessageReceiptAnchor);
  await user.tab();
  expect(control).toHaveFocus();
  await user.keyboard("{Enter}");
  const details = await screen.findByRole("dialog", { name: "Detalhes da mensagem" });
  expect(within(details).getByText("Enviada por Validador")).toBeVisible();
  const [destination, you] = within(details).getAllByRole("listitem");
  expect(destination).toHaveTextContent(recipient.name);
  expect(destination).toHaveTextContent("Aguardando destinatário");
  expect(you).toHaveTextContent("Você");
  expect(you).toHaveTextContent("Entregue");
  expect(you).toHaveTextContent("Visto");
  expect(you.querySelector('time[datetime="1970-01-01T00:00:02.000Z"]')).toBeVisible();
  await user.keyboard("{Escape}");
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  await waitFor(() => expect(control).toHaveFocus());
});

it.each([
  { label: "Não entregue", deliveredAt: null, seenAt: null, unavailableAt: 1100 },
  { label: "Entregue", deliveredAt: 1000, seenAt: null, unavailableAt: null },
  { label: "Visto", deliveredAt: 1000, seenAt: 2000, unavailableAt: null },
])("shows a confirmed $label status for an outgoing message without an observation anchor", ({ label, ...dates }) => {
  render(<MessageReceipt observe receipt={{ ...receipt, target: { turnId: "t1", kind: "correction", messageId: "m1" }, sender: human, participants: [{ ...pending, ...dates }] }} />);
  expect(screen.getByRole("button", { name: `${label} · detalhes da mensagem` })).not.toHaveAttribute(chatMessageReceiptAnchor);
});

it("observes only a committed message with a delivered human row and omits untracked history", () => {
  const view = render(<MessageReceipt />);
  expect(screen.queryByRole("button")).not.toBeInTheDocument();
  view.rerender(<MessageReceipt observe receipt={{ ...receipt, participants: [pending] }} />);
  expect(screen.getByRole("button")).not.toHaveAttribute(chatMessageReceiptAnchor);
  view.rerender(<MessageReceipt observe receipt={{ ...receipt, participants: [pending, { participant: human, deliveredAt: 1000, seenAt: null, unavailableAt: null }] }} />);
  expect(screen.getByRole("button")).toHaveAttribute(chatMessageReceiptAnchor, JSON.stringify(receipt.target));
});
