import { useEffect, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { BotAvatar } from "@/components/bots/BotAvatar";
import type { BotIdentity } from "@/components/bots/types";
import { Badge } from "@/components/ui/badge";
import { readChat } from "@/core/chat";
import { questionKey, readQuestionResponse, type PendingQuestion, type QuestionDraft, type QuestionMessageData } from "@/core/questions";
import type { ChatController } from "@/hooks/use-chat";
import { QuestionCard } from "./QuestionCard";
import { ExpandQuestionVisual, QuestionVisual } from "./QuestionVisual";
import { answerWorkerRequest } from "./worker-requests";

export function BotQuestionMessage({ name, bot, nameColor, data, pending, conversationId, agentId, chat, drafts, running, dock = false, reactionPicker, reactions, receipt }: {
  name: string; bot?: BotIdentity; nameColor?: string; data: QuestionMessageData; pending?: PendingQuestion | null;
  conversationId: string; agentId?: string; chat: Pick<ChatController, "answerQuestion" | "pauseQuestion">;
  drafts: Map<string, QuestionDraft>; running: boolean; dock?: boolean;
  reactionPicker?: ReactNode; reactions?: ReactNode; receipt?: ReactNode;
}) {
  const active = !data.closed && !data.response && pending?.turnId === data.turnId && pending.toolId === data.toolId ? pending : undefined;
  const [recovered, setRecovered] = useState<{ toolId: string; response: QuestionMessageData["response"] }>();
  const draftKey = questionKey(agentId ? `${conversationId}/${agentId}` : conversationId, data);
  const response = data.response ?? (recovered?.toolId === data.toolId ? recovered.response : null);
  const { closed, response: saved, toolId, turnId } = data;
  useEffect(() => {
    if (active || running || closed || saved || !agentId) return;
    let current = true;
    void invoke("get_workflow_transcript", { conversationId, agentId }).then(value => {
      const turn = readChat(value, agentId).turns.find(turn => turn.id === turnId);
      const tool = turn?.steps.flatMap(step => step.tools).find(tool => tool.id === toolId && tool.name === "ask_user");
      if (current && tool) setRecovered({ toolId, response: readQuestionResponse(tool.output) });
    }).catch(() => {});
    return () => { current = false; };
  }, [active, agentId, closed, conversationId, running, saved, toolId, turnId]);

  return <article aria-label={`Pergunta de ${name}`} className="my-3 flex min-w-0 items-end gap-2">
    <span aria-hidden="true" className="mb-0.5 grid size-8 shrink-0 place-items-center">{bot && <BotAvatar appearance={bot.appearance} size="small" />}</span>
    <div className="w-[min(100%,39rem)] min-w-0">
      <p className="mb-1 truncate px-2 text-xs font-semibold" style={{ color: nameColor }}>{name}</p>
      <div className="group/message relative flex min-w-0 flex-col">
      {active ? <QuestionCard request={active} drafts={drafts} draftKey={draftKey} bubble autoFocus={false} showPreviews={!dock}
        onInteract={request => agentId ? answerWorkerRequest(conversationId, agentId, "pause_workflow_question", { turnId: request.turnId, toolId: request.toolId }) : chat.pauseQuestion(request)}
        onAnswer={async (request, answer) => {
          const accepted = agentId ? await answerWorkerRequest(conversationId, agentId, "answer_workflow_question", { turnId: request.turnId, toolId: request.toolId, response: answer }) : await chat.answerQuestion(request, answer);
          if (accepted) drafts.delete(draftKey);
          return accepted;
        }} /> : <div className="space-y-3 rounded-2xl rounded-bl-md border border-border/70 bg-card px-3.5 py-3 text-sm">
        {data.questions.map(question => {
          const answer = response?.answers.find(entry => entry.id === question.id);
          const index = question.options.findIndex(option => option.label === answer?.selectedLabel);
          const preview = question.options[index]?.preview;
          return <div key={question.id} className="space-y-2">
            <p className="whitespace-pre-wrap break-words font-medium text-muted-foreground">{question.question}</p>
            {answer && <div className="flex min-w-0 items-start gap-2">
              <Badge aria-hidden="true" variant="secondary" className="mt-0.5 shrink-0 rounded-md bg-onedark-green/15 font-mono text-onedark-green">{index >= 0 ? String.fromCharCode(index + 65) : "✓"}</Badge>
              <div className="min-w-0">
                <p className="whitespace-pre-wrap break-words text-foreground">{answer.value}</p>
                {!dock && preview && <div className="mt-2 max-w-64"><QuestionVisual preview={preview} label={answer.value} /><ExpandQuestionVisual preview={preview} label={answer.value} /></div>}
              </div>
            </div>}
          </div>;
        })}
        {(response?.cancelled || !response) && <p className="text-xs text-muted-foreground">{response?.cancelled ? "Pergunta pulada" : running && !closed ? "Aguardando sua resposta" : "Sem resposta registrada"}</p>}
      </div>}
      {receipt && <div className="flex justify-end px-2 pt-0.5">{receipt}</div>}
      {reactionPicker}
      {reactions}
      </div>
    </div>
  </article>;
}
