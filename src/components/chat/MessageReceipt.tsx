import { Check, CheckCheck, Clock, UserRound, X } from "lucide-react";
import { BotAvatar } from "@/components/bots/BotAvatar";
import type { BotIdentity } from "@/components/bots/types";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTitle, PopoverTrigger } from "@/components/ui/popover";
import { chatMessageReceiptAnchor, humanMayMarkSeen, type ChatMessageParticipantReceipt, type ChatMessageReceipt } from "@/core/chat-message-receipts";

const states = {
  seen: { label: "Visto", icon: CheckCheck, color: "text-onedark-blue" },
  delivered: { label: "Entregue", icon: Check, color: "text-muted-foreground" },
  unavailable: { label: "Não entregue", icon: X, color: "text-destructive" },
  waiting: { label: "Aguardando destinatário", icon: Clock, color: "text-muted-foreground" },
};
const stateOf = (entry?: ChatMessageParticipantReceipt) => {
  if (entry?.seenAt != null) return states.seen;
  if (entry?.deliveredAt != null) return states.delivered;
  if (entry?.unavailableAt != null) return states.unavailable;
  return states.waiting;
};
const dateTime = new Intl.DateTimeFormat("pt-BR", { dateStyle: "short", timeStyle: "short" });

function ReceiptTime({ at, label }: { at: number; label: string }) {
  const date = new Date(at);
  return <p className="flex flex-wrap gap-x-1.5 text-xs text-muted-foreground">
    <span>{label}</span><time className="font-mono tabular-nums" dateTime={date.toISOString()}>{dateTime.format(date)}</time>
  </p>;
}

export function MessageReceipt({ receipt, bots, observe = false }: { receipt?: ChatMessageReceipt; bots?: BotIdentity[]; observe?: boolean }) {
  if (!receipt) return null;
  const destination = receipt.participants.find(entry => entry.participant.id === receipt.recipient.id);
  const others = receipt.participants.filter(entry => entry.participant.id !== receipt.recipient.id && (entry.deliveredAt !== null || entry.seenAt !== null || entry.unavailableAt !== null));
  const state = stateOf(destination);
  const Icon = state.icon;
  const anchor = observe && humanMayMarkSeen(receipt) ? { [chatMessageReceiptAnchor]: JSON.stringify(receipt.target) } : {};
  return <Popover>
    <PopoverTrigger render={<Button type="button" variant="ghost" size="icon-sm" />}
      aria-label={`${state.label} · detalhes da mensagem`} title={state.label}
      className={`size-6 shrink-0 cursor-pointer pointer-coarse:size-8 ${state.color}`} {...anchor}>
      <Icon aria-hidden="true" className="size-3.5" />
    </PopoverTrigger>
    <PopoverContent side="top" align="end" className="w-72 max-w-[calc(100vw-1rem)] gap-2 motion-reduce:animate-none">
      <PopoverTitle className="text-sm">Detalhes da mensagem</PopoverTitle>
      <p className="break-words text-xs text-muted-foreground">Enviada por {receipt.sender.name}</p>
      <ul aria-label="Participantes" className="max-h-60 divide-y divide-border overflow-y-auto overscroll-contain">
        {[destination ?? { participant: receipt.recipient, deliveredAt: null, seenAt: null, unavailableAt: null }, ...others].map(entry => {
          const { participant, deliveredAt, seenAt, unavailableAt } = entry;
          const bot = bots?.find(item => item.id === participant.id);
          return <li key={participant.id} className="flex min-w-0 items-start gap-2 py-2">
            <span aria-hidden="true" className="grid size-6 shrink-0 place-items-center rounded-full bg-secondary">
              {bot ? <BotAvatar appearance={bot.appearance} size="small" /> : participant.id === "human" ? <UserRound className="size-3.5 text-muted-foreground" /> : <span className="text-xs">{participant.name.slice(0, 1)}</span>}
            </span>
            <div className="grid min-w-0 gap-0.5">
              <p className="break-words text-xs font-medium">{participant.id === "human" ? "Você" : participant.name}</p>
              {deliveredAt === null && seenAt === null && unavailableAt === null && <p className="text-xs text-muted-foreground">{states.waiting.label}</p>}
              {deliveredAt !== null && <ReceiptTime at={deliveredAt} label={states.delivered.label} />}
              {seenAt !== null && <ReceiptTime at={seenAt} label={states.seen.label} />}
              {unavailableAt !== null && deliveredAt === null && <ReceiptTime at={unavailableAt} label={states.unavailable.label} />}
            </div>
          </li>;
        })}
      </ul>
    </PopoverContent>
  </Popover>;
}
