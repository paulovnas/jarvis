import { ROLE_LABELS, type WorkflowAgent } from "@/core/workflow";
import { questionKey, type QuestionDraft } from "@/core/questions";
import { ToolApproval } from "./ToolApproval";
import { QuestionCard } from "./QuestionCard";
import { AuthoringApprovalDrawer } from "./AuthoringApprovalDrawer";
import { answerWorkerRequest } from "./worker-requests";

export function WorkerRequests({ conversationId, projectPath, agents, drafts, includeQuestions = true }: { conversationId: string; projectPath: string; agents: WorkflowAgent[]; drafts: Map<string, QuestionDraft>; includeQuestions?: boolean }) {
  const agent = agents.find(agent => agent.pendingApproval || (includeQuestions && agent.pendingQuestion) || agent.pendingAuthoring);
  if (!agent) return null;
  const answer = (command: string, args: Record<string, unknown>) => answerWorkerRequest(conversationId, agent.id, command, args);
  return <section aria-label={`Solicitação de ${ROLE_LABELS[agent.role]}`} className="mb-2">
    <p className="micro-label mb-2 px-1 text-primary">{ROLE_LABELS[agent.role]} · {agent.title}</p>
    {agent.pendingApproval && <ToolApproval key={agent.pendingApproval.tool.id} request={agent.pendingApproval} projectPath={projectPath} conversationId={conversationId} onAnswer={decision => answer("approve_workflow_tool", { turnId: agent.activeTurnId, toolId: agent.pendingApproval?.tool.id, decision })} />}
    {includeQuestions && agent.pendingQuestion && <QuestionCard key={agent.pendingQuestion.toolId} request={agent.pendingQuestion} drafts={drafts} draftKey={questionKey(`${conversationId}/${agent.id}`, agent.pendingQuestion)} onInteract={request => answer("pause_workflow_question", { turnId: request.turnId, toolId: request.toolId })} onAnswer={async (request, response) => { const accepted = await answer("answer_workflow_question", { turnId: request.turnId, toolId: request.toolId, response }); if (accepted) drafts.delete(questionKey(`${conversationId}/${agent.id}`, request)); return accepted; }} />}
    {agent.pendingAuthoring && <AuthoringApprovalDrawer key={`${agent.id}:${agent.pendingAuthoring.turnId}:${agent.pendingAuthoring.toolId}`} request={agent.pendingAuthoring} owner={`${ROLE_LABELS[agent.role]} · ${agent.title}`} onAnswer={(approved, note, mcpValues) => answer("answer_workflow_authoring", { decision: { turnId: agent.pendingAuthoring?.turnId, toolId: agent.pendingAuthoring?.toolId, approved, note, ...(mcpValues ? { mcpValues } : {}) } })} />}
  </section>;
}
