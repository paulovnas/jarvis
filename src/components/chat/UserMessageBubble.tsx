import { FileCode2, User } from "lucide-react";
import { useMemo, type ReactNode } from "react";
import { Hint } from "@/components/ui/hint";
import { Button } from "@/components/ui/button";
import type { ChatMessage } from "./types";
import { MessageContent } from "./MessageContent";
import { LiveRequestCard } from "./LiveRequestCard";
import { liveRequestMessage } from "./live-request-message";

interface UserMessageBubbleProps {
  message: ChatMessage;
  conversational?: boolean;
  dock?: boolean;
  onOpenExecution?: () => void;
  reactionPicker?: ReactNode;
  reactions?: ReactNode;
  receipt?: ReactNode;
}

export function UserMessageBubble({ message, conversational = false, dock = false, onOpenExecution, reactionPicker, reactions, receipt }: UserMessageBubbleProps) {
  const liveRequest = useMemo(() => liveRequestMessage(message.content), [message.content]);
  const expandedRequest = dock ? null : liveRequest;
  return (
    <div
      data-testid={`user-message-${message.id}`}
      className={`${dock ? "my-2" : conversational ? "my-3" : "my-5"} flex w-full justify-end`}
    >
      <div className={`flex min-w-0 max-w-[90%] flex-col items-end gap-2 ${expandedRequest ? "w-[min(32rem,90%)]" : ""}`}>
        {message.attachments && message.attachments.length > 0 && (
          <div className="flex min-w-0 max-w-full flex-wrap justify-end gap-1.5">
            {message.attachments.map((att) => (
              <div
                key={att.id}
                className="flex min-w-0 max-w-full items-center gap-2 rounded-lg border border-border bg-card px-3.5 py-2 text-xs text-foreground shadow-sm"
              >
                <FileCode2 className="size-3.5 shrink-0 text-[#61afef]" />
                <Hint content={att.name} whenTruncated><span className="min-w-0 truncate font-mono text-[11px] text-foreground">
                  {att.name}
                </span></Hint>
                {att.size && (
                  <span className="text-[10px] text-muted-foreground">({att.size})</span>
                )}
              </div>
            ))}
          </div>
        )}

        <div className="group/message relative flex min-w-0 max-w-full flex-col items-end">
        {expandedRequest ? <><LiveRequestCard request={expandedRequest} timestamp={message.timestamp} />{receipt}</> : <div className={`group relative min-w-0 max-w-full leading-relaxed text-foreground ${dock ? "rounded-xl rounded-br-sm border border-primary/18 bg-primary/12 px-3 py-1.5 text-xs" : conversational ? "rounded-2xl rounded-br-md border border-primary/22 bg-primary/15 px-3.5 py-2.5 text-sm" : "instrument-panel border-primary/15 bg-secondary/60 px-4 py-3 text-sm"}`}>
          <div className="markdown-editor-prose min-w-0 break-words [&_p]:whitespace-pre-wrap"><MessageContent content={liveRequest?.instruction ?? message.content} parts={liveRequest ? undefined : message.parts} markdown interactive={!dock} /></div>
          <div className="mt-2 flex items-center justify-end gap-1.5 font-mono text-[10px] tabular-nums text-muted-foreground">
            {onOpenExecution ? <Hint content="Abrir detalhes da execução"><Button type="button" variant="ghost" size="sm" className="h-5 cursor-pointer px-1 font-mono text-[10px] text-muted-foreground" aria-label="Abrir a execução desta mensagem" onClick={onOpenExecution}><time>{message.timestamp}</time></Button></Hint> : <time>{message.timestamp}</time>}
            {!conversational && <User className="size-3 text-[#61afef]" />}
            {receipt}
          </div>
        </div>}
        {reactionPicker}
        {reactions}
        </div>
      </div>
    </div>
  );
}
