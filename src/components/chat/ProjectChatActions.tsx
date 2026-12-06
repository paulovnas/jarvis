import { useState } from "react";
import { ArrowRight, Plus } from "lucide-react";
import { BotAvatar } from "@/components/bots/BotAvatar";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger } from "@/components/ui/dialog";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Textarea } from "@/components/ui/textarea";
import type { BotsSnapshot } from "@/core/bots";
import { finalTurnResponse, type AgentTurn } from "@/core/chat";

type ChatBot = Pick<BotsSnapshot["bots"][number], "id" | "name" | "appearance">;

export interface ProjectChatTabs {
  groupConversationId: string;
  activeConversationId: string;
  tabs: { conversationId: string; bot: ChatBot; running: boolean; unread: boolean }[];
  bots: readonly ChatBot[];
  turns: readonly AgentTurn[];
  pending: boolean;
  onOpen: (botId: string) => void;
  onSelect: (conversationId: string) => void;
  onClose: (conversationId: string) => Promise<boolean>;
  onContinue: (text: string) => Promise<boolean>;
}

export function OpenProjectBotChat({ bots, pending, onOpen }: Pick<ProjectChatTabs, "bots" | "pending" | "onOpen">) {
  return <DropdownMenu>
    <DropdownMenuTrigger render={<Button type="button" variant="ghost" size="icon" className="size-7 cursor-pointer text-muted-foreground" aria-label="Abrir chat individual" title="Abrir chat individual" disabled={pending || !bots.length} />}>
      <Plus aria-hidden="true" className="size-4" />
    </DropdownMenuTrigger>
    <DropdownMenuContent className="dark w-56" aria-label="Bots do Mutira">
      {bots.map(bot => <DropdownMenuItem key={bot.id} className="cursor-pointer gap-2" onClick={() => onOpen(bot.id)}>
        <BotAvatar appearance={bot.appearance} size="small" />
        <span className="truncate">{bot.name}</span>
      </DropdownMenuItem>)}
    </DropdownMenuContent>
  </DropdownMenu>;
}

function excerpt(text: string, limit: number) {
  const characters = Array.from(text.trim());
  return characters.length <= limit ? characters.join("") : `${characters.slice(0, limit).join("").trimEnd()}…`;
}

function handoffDraft(name: string, turns: readonly AgentTurn[]) {
  const turn = [...turns].reverse().find(candidate => candidate.user.trim() || candidate.status === "completed" && finalTurnResponse(candidate).text.trim());
  if (!turn) return "";
  const request = excerpt(turn.user, 600);
  const response = turn.status === "completed" ? excerpt(finalTurnResponse(turn).text, 1800) : "";
  return [`Contexto da conversa com ${name}`, request && `Último pedido\n${request}`, response && `Última resposta\n${response}`].filter(Boolean).join("\n\n");
}

export function ContinueInGroup({ name, turns, pending, onContinue }: Pick<ProjectChatTabs, "turns" | "pending" | "onContinue"> & { name: string }) {
  const [draft, setDraft] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);
  return <Dialog open={draft !== null} onOpenChange={open => {
    if (!submitting) setDraft(open ? handoffDraft(name, turns) : null);
  }}>
    <DialogTrigger render={<Button type="button" variant="ghost" size="sm" className="h-7 cursor-pointer gap-1.5 text-xs" disabled={pending} />}>
      <ArrowRight aria-hidden="true" className="size-3.5" />Continuar no grupo
    </DialogTrigger>
    <DialogContent className="dark" showCloseButton={!submitting}>
      <form className="space-y-4" onSubmit={async event => {
        event.preventDefault();
        const text = draft?.trim();
        if (!text || submitting || pending) return;
        setSubmitting(true);
        try {
          if (await onContinue(text)) setDraft(null);
        } finally {
          setSubmitting(false);
        }
      }}>
        <DialogHeader>
          <DialogTitle>Continuar no grupo</DialogTitle>
          <DialogDescription>Revise o contexto que quer levar ao grupo. O texto será adicionado ao rascunho do chat.</DialogDescription>
        </DialogHeader>
        <Textarea className="min-h-36 max-h-[50dvh] resize-y cursor-text" aria-label="Contexto para o grupo" placeholder="Escreva o que quer compartilhar" value={draft ?? ""} disabled={submitting} onChange={event => setDraft(event.target.value)} />
        <DialogFooter>
          <Button type="button" variant="outline" className="cursor-pointer" onClick={() => setDraft(null)} disabled={submitting}>Cancelar</Button>
          <Button type="submit" className="cursor-pointer" disabled={!draft?.trim() || submitting || pending}>Abrir chat do grupo</Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>;
}
