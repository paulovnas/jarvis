import { useState } from "react";
import { SmilePlus, UserRound } from "lucide-react";
import { toast } from "sonner";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTitle, PopoverTrigger } from "@/components/ui/popover";
import { BotAvatar } from "@/components/bots/BotAvatar";
import type { BotIdentity } from "@/components/bots/types";
import { reactionOptions, type ChatReaction, type ReactionEmoji } from "@/core/chat-reactions";
import { libraryError } from "@/core/library";

const emojis = Object.keys(reactionOptions) as ReactionEmoji[];

export function ReactionPicker({ reactions, onChange }: { reactions: readonly ChatReaction[]; onChange: (emoji: ReactionEmoji, enabled: boolean) => Promise<void> }) {
  const [open, setOpen] = useState(false);
  const [pending, setPending] = useState(false);
  const mine = new Set(reactions.filter(reaction => !reaction.actorId).map(reaction => reaction.emoji));
  const change = async (emoji: ReactionEmoji) => {
    setPending(true);
    try {
      await onChange(emoji, !mine.has(emoji));
      setOpen(false);
    } catch (error) {
      toast.error(libraryError(error, "Não foi possível atualizar a reação."));
    } finally { setPending(false); }
  };
  return <Popover open={open} onOpenChange={setOpen}>
    <PopoverTrigger render={<Button type="button" variant="ghost" size="icon-sm" />} aria-label="Reagir à mensagem"
      className="absolute -right-1 -top-3 z-10 size-7 cursor-pointer rounded-full border border-border bg-card text-muted-foreground opacity-0 shadow-sm transition-opacity group-hover/message:opacity-100 group-focus-within/message:opacity-100 focus-visible:opacity-100 data-popup-open:opacity-100 motion-reduce:transition-none pointer-coarse:opacity-100">
      <SmilePlus aria-hidden="true" className="size-3.5" />
    </PopoverTrigger>
    <PopoverContent aria-label="Escolher reação" side="top" align="end" className="dark w-auto gap-1.5 p-2">
      <PopoverTitle className="px-1 text-xs">Reagir à mensagem</PopoverTitle>
      <div className="grid grid-cols-7">
        {emojis.map(emoji => <Button key={emoji} type="button" variant="ghost" size="icon-sm" aria-label={reactionOptions[emoji]}
          aria-pressed={mine.has(emoji)} disabled={pending} onClick={() => void change(emoji)}
          className="size-7 cursor-pointer rounded-md text-base aria-pressed:bg-accent">{emoji}</Button>)}
      </div>
    </PopoverContent>
  </Popover>;
}

export function MessageReactions({ reactions, bots, onChange }: { reactions: readonly ChatReaction[]; bots?: BotIdentity[]; onChange?: (emoji: ReactionEmoji, enabled: boolean) => Promise<void> }) {
  const [removing, setRemoving] = useState<ReactionEmoji>();
  const remove = async (emoji: ReactionEmoji) => {
    if (!onChange) return;
    setRemoving(emoji);
    try { await onChange(emoji, false); }
    catch (error) { toast.error(libraryError(error, "Não foi possível remover a reação.")); }
    finally { setRemoving(undefined); }
  };
  const grouped = new Map<ReactionEmoji, ChatReaction[]>();
  for (const reaction of reactions) {
    const group = grouped.get(reaction.emoji);
    if (group) group.push(reaction);
    else grouped.set(reaction.emoji, [reaction]);
  }
  if (!grouped.size) return null;
  if (!onChange) return <div role="group" aria-label="Reações da mensagem" className="relative -mt-1.5 flex flex-wrap gap-1 self-end px-2">
    {Array.from(grouped, ([emoji, entries]) => {
      const names = entries.map(entry => bots?.find(bot => bot.id === entry.actorId)?.name ?? entry.actorName).join(", ");
      return <Badge key={emoji} role="img" aria-label={`${reactionOptions[emoji]} · ${names}`} title={names} variant="outline" className="h-5 rounded-full bg-card px-1.5 font-normal">
        <span aria-hidden="true">{emoji}</span>{entries.length > 1 && <span aria-hidden="true" className="font-mono text-[9px] text-muted-foreground">{entries.length}</span>}
      </Badge>;
    })}
  </div>;
  return <div role="group" aria-label="Reações da mensagem" className="relative z-10 -mt-1.5 flex flex-wrap justify-end gap-1 self-end px-2">
    {Array.from(grouped, ([emoji, entries]) => <Popover key={emoji}>
      <PopoverTrigger render={<Button variant="outline" type="button" size="sm" />}
        aria-label={`${reactionOptions[emoji]}, ${entries.length} ${entries.length === 1 ? "reação" : "reações"}`}
        className={`h-6 cursor-pointer gap-1 rounded-full bg-card px-2 font-normal leading-none shadow-sm transition-colors hover:bg-accent motion-reduce:transition-none ${entries.some(entry => !entry.actorId) ? "border-primary/45" : "border-border"}`}>
        <span aria-hidden="true">{emoji}</span>{entries.length > 1 && <span aria-hidden="true" className="font-mono text-[10px] text-muted-foreground">{entries.length}</span>}
      </PopoverTrigger>
      <PopoverContent aria-label={`Quem reagiu com ${emoji}`} side="top" align="end" className="dark w-52 gap-1">
        <PopoverTitle className="px-1 text-xs"><span aria-hidden="true">{emoji} </span>{reactionOptions[emoji]}</PopoverTitle>
        <ul className="max-h-44 overflow-auto overscroll-contain">
          {entries.map(entry => {
            const bot = bots?.find(candidate => candidate.id === entry.actorId);
            return <li key={entry.actorId} className="flex min-w-0 items-center gap-2 px-1 py-1 text-xs">
              {bot ? <BotAvatar appearance={bot.appearance} size="small" /> : <span className="grid size-6 shrink-0 place-items-center rounded-full bg-accent"><UserRound aria-hidden="true" className="size-3 text-muted-foreground" /></span>}
              <span className="min-w-0 flex-1 truncate">{bot?.name ?? entry.actorName}</span>
              {!entry.actorId && <Button type="button" size="sm" variant="ghost" disabled={removing !== undefined} onClick={() => void remove(emoji)}
                aria-label={`Remover minha reação ${emoji}`} className="h-6 shrink-0 cursor-pointer px-1.5 text-xs text-muted-foreground">Remover</Button>}
            </li>;
          })}
        </ul>
      </PopoverContent>
    </Popover>)}
  </div>;
}
