import { cn } from "@/lib/utils";
import "./bot-presence.css";

export function BotPresence({ placement, className }: { placement: "chat" | "sidebar" | "inline"; className?: string }) {
  return <span aria-hidden="true" data-bot-presence={placement} className={cn("bot-presence pointer-events-none z-10 inline-flex shrink-0 items-center", className)}>
    <i /><i /><i />
  </span>;
}
