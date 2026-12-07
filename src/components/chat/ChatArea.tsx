import { JARVITO_CHAT_ID } from "@/core/companion";
import { createPortal } from "react-dom";
import { ArtifactLibrary } from "@/components/artifacts/ArtifactLibrary";
import { lazy, Suspense, useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { Globe, MessageSquare, Send } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { ConversationSkeleton } from "@/components/layout/LoadingSkeletons";
import type { ChatDraft } from "@/core/chat";
import type { BotConversation } from "@/core/bots";
import type { ExecutionChoice } from "@/core/executors";
import type { ModelBinding } from "@/core/provider-references";
import type { ModelCatalogRefresh } from "@/core/provider-accounts";
import { questionKey, type QuestionDraft } from "@/core/questions";
import type { ConversationDetails, LibrarySnapshot } from "@/core/library";
import type { ChatController } from "@/hooks/use-chat";
import { ChatComposer, type BotModelControl, type ProviderModelGroup } from "./ChatComposer";
import { Transcript, type LatestVisibility } from "./Transcript";
import { ToolApproval } from "./ToolApproval";
import { QuestionCard } from "./QuestionCard";
import { WorkerRequests } from "./WorkerRequests";
import type { AgentModelsController } from "@/hooks/use-agent-models";
import { useChatAgentModels } from "@/hooks/use-chat-agent-models";
import type { WorkflowController } from "@/hooks/use-workflow";
import type { ProjectFilesController } from "@/hooks/use-project-files";
import { FileWorkspace } from "@/components/files/FileWorkspace";
import { httpAnalysisPrompt, useHttpClient, type HttpTab } from "@/hooks/use-http-client";
import { useBrowser } from "@/hooks/use-browser";
import { MutiraLogo } from "@/components/MutiraLogo";
import { AuthoringApprovalDrawer } from "./AuthoringApprovalDrawer";
import { WorkflowRecoveryAlert } from "./WorkflowRecoveryAlert";
import { Hint } from "@/components/ui/hint";
import { ActiveExecutionStatus } from "./ActiveExecutionStatus";
import { ComputerUseSession } from "./ComputerUseSession";
import type { BotMotions } from "@/hooks/use-bot-motions";
import { BotAvatar } from "@/components/bots/BotAvatar";
import type { Artifact } from "@/core/artifacts";
import { useArtifactWorkspace, type ArtifactTab } from "@/hooks/use-artifact-workspace";

import { DashboardSkeleton } from "@/components/dashboard/DashboardSkeleton";
import { ChatTerminalPanel } from "./ChatTerminalPanel";
import type { ProjectChatTabs } from "./ProjectChatActions";

const ProjectKanban = lazy(() => import("@/components/dashboard/ProjectKanban").then(module => ({ default: module.ProjectKanban })));

function ConversationView({ context, group, projectChats, modelGroups, modelBindings, modelsReady, onRefreshModels, refreshingModels, chat, workflow, agentModels, drafts, questionDrafts, httpDrafts, artifactTabs, onLatestVisibility, files, botConversation, botModelControl, botMotions, artifactSlot }: { group?: boolean; projectChats?: ProjectChatTabs; botModelControl?: BotModelControl; artifactSlot?: HTMLElement | null; botConversation?: BotConversation; botMotions?: BotMotions; context: ConversationDetails; modelGroups: ProviderModelGroup[]; modelBindings?: ModelBinding[]; modelsReady?: boolean; onRefreshModels?: () => Promise<ModelCatalogRefresh | null>; refreshingModels?: boolean; chat: ChatController; workflow?: WorkflowController; agentModels?: AgentModelsController; drafts: Map<string, ChatDraft>; questionDrafts: Map<string, QuestionDraft>; httpDrafts: Map<string, HttpTab[]>; artifactTabs: Map<string, ArtifactTab[]>; onLatestVisibility?: LatestVisibility; files?: ProjectFilesController }) {
  const footer = useRef<HTMLElement>(null);
  const previousQuestion = useRef<string | undefined>(undefined);
  const snapshot = chat.snapshot;
  const chatModels = useChatAgentModels(botConversation ? null : context.conversation.id);
  const [retryChoice, setRetryChoice] = useState<ExecutionChoice | null>(null);
  const projectId = context.project?.id ?? "";
  const directory = context.project?.path ?? context.directory;
  const global = context.conversation.projectId === null;
  const http = useHttpClient(context.conversation.id, projectId, !!snapshot && !global, httpDrafts);
  const [draftInsertion, setDraftInsertion] = useState<{ id: string; text: string }>();
  const artifacts = useArtifactWorkspace(context.conversation.id, context.project?.id, artifactTabs);
  const { open: openArtifact } = artifacts;
  const openArtifactReceipt = useCallback((artifact: Artifact) => openArtifact(artifact, artifact.revision), [openArtifact]);
  const browser = useBrowser(context.conversation.id, () => { files?.select(null); http.select(null); artifacts.select(null); }, !!snapshot);
  const attention = [snapshot?.pendingApproval?.tool.id, snapshot?.pendingQuestion?.toolId, snapshot?.pendingAuthoring?.toolId, ...(workflow?.data?.agents ?? []).flatMap(agent => [agent.pendingApproval?.tool.id, agent.pendingQuestion?.toolId, agent.pendingAuthoring?.toolId])].filter(Boolean).join("|");
  const [kanban, setKanban] = useState({ selected: false, attention });
  if (kanban.attention !== attention) {
    setKanban({ selected: !attention && kanban.selected, attention });
  }
  const previousAttention = useRef("");
  useEffect(() => {
    if (attention !== previousAttention.current) {
      previousAttention.current = attention;
      if (attention) { browser.select(null); files?.select(null); http.select(null); artifacts.select(null); }
    }
  }, [attention, artifacts, browser, files, http]);
  useEffect(() => {
    const question = snapshot?.pendingQuestion;
    if (previousQuestion.current && !question) {
      questionDrafts.delete(previousQuestion.current);
      footer.current?.querySelector<HTMLElement>('[role="textbox"][contenteditable="true"]')?.focus();
    }
    previousQuestion.current = question ? questionKey(context.conversation.id, question) : undefined;
  }, [snapshot?.pendingQuestion, context.conversation.id, questionDrafts]);
  const groupProject = group ? context.project : null;
  const outsideChat = kanban.selected || !!files?.tabs.activePath || !!browser.snapshot.activeId || !!http.activeId || !!artifacts.activeId;
  const embeddedBrowser = browser.loaded && browser.snapshot.backend === "embedded";
  const openHttp = () => { files?.select(null); browser.select(null); artifacts.select(null); void http.open(); };
  const reviseArtifact = (artifact: Artifact) => {
    artifacts.select(null);
    setDraftInsertion({ id: crypto.randomUUID(), text: `Revise o artefato “${artifact.title}” (ID ${artifact.id}) com base na versão ${artifact.revision}. ` });
  };
  const browserLauncher = embeddedBrowser && <Hint content="Abrir navegador"><Button type="button" variant="ghost" size="icon" aria-label="Abrir navegador" disabled={browser.busy} onClick={() => void browser.open()} className="size-7 cursor-pointer text-muted-foreground hover:text-onedark-cyan"><Globe className="size-3.5" /></Button></Hint>;
  const httpLauncher = !global && <Hint content="Nova requisição HTTP"><Button type="button" variant="ghost" size="icon" aria-label="Nova requisição HTTP" disabled={!!http.busy} onClick={openHttp} className="size-7 cursor-pointer text-muted-foreground hover:text-onedark-green"><Send className="size-3.5" /></Button></Hint>;
  const renderWorkspace = (content: ReactNode) => <>
    {artifactSlot && createPortal(<ArtifactLibrary workspace={artifacts} />, artifactSlot)}
    <FileWorkspace files={files} browser={browser} http={http} artifacts={artifacts} projectChats={projectChats} onReviseArtifact={reviseArtifact} onAnalyzeHttp={run => { http.select(null); browser.select(null); files?.select(null); setDraftInsertion({ id: crypto.randomUUID(), text: httpAnalysisPrompt(run) }); }} terminalLauncher={outsideChat ? <>{browserLauncher}{httpLauncher}</> : undefined} kanban={groupProject ? {
      selected: kanban.selected,
      onSelect: selected => setKanban({ selected, attention }),
      content: <Suspense fallback={<DashboardSkeleton board />}><ProjectKanban project={groupProject} /></Suspense>,
    } : undefined}>{content}</FileWorkspace>
  </>;
  if (!snapshot) {
    const loading = chat.error
      ? <Empty><EmptyHeader><EmptyTitle>Não foi possível abrir a conversa</EmptyTitle><EmptyDescription role="alert">{chat.error}</EmptyDescription></EmptyHeader><Button className="cursor-pointer" variant="outline" onClick={chat.retry}>Tentar novamente</Button></Empty>
      : <ConversationSkeleton />;
    return projectChats ? renderWorkspace(loading) : loading;
  }
  const composerOptions = [...snapshot.turns].reverse().find(turn => turn.options.workflow !== "publication")?.options;
  const isNewConversation = (snapshot.history?.total ?? snapshot.turns.length) === 0
    && !botConversation?.welcome
    && snapshot.activeTurnId === null
    && !chat.pendingTurn
    && !snapshot.pendingApproval
    && !snapshot.pendingQuestion
    && !snapshot.pendingAuthoring
    && !snapshot.queuedMessages?.length;
  const activeTurn = snapshot.activeTurnId
    ? chat.pendingTurn?.id === snapshot.activeTurnId
      ? chat.pendingTurn
      : snapshot.turns.find(turn => turn.id === snapshot.activeTurnId)
    : chat.pendingTurn?.status === "running" && !snapshot.turns.some(turn => turn.id === chat.pendingTurn?.id)
      ? chat.pendingTurn
      : undefined;
  const composer = (terminalControl?: ReactNode) => <footer ref={footer} aria-label="Área de composição" className="chat-footer mx-auto max-h-[65dvh] w-full max-w-4xl min-w-0 shrink-0 overflow-y-auto overscroll-none px-5 pt-3">
    {chat.error && <Alert className="mb-3"><AlertTitle>Atualizações da conversa indisponíveis</AlertTitle><AlertDescription className="flex flex-wrap items-center justify-between gap-2"><p>{chat.error}</p><Button variant="outline" size="sm" className="cursor-pointer" onClick={chat.retry}>Tentar novamente</Button></AlertDescription></Alert>}
    {activeTurn && !botConversation && <ActiveExecutionStatus turn={activeTurn} waitingForUser={!!attention} />}
    {workflow?.data?.recovery && <WorkflowRecoveryAlert recovery={workflow.data.recovery} onResume={chat.resumeWorkflow} />}
    {snapshot.pendingApproval && <ToolApproval key={snapshot.pendingApproval.tool.id} request={snapshot.pendingApproval} projectPath={directory ?? ""} conversationId={context.conversation.id} onAnswer={chat.approve} />}
    {!botConversation && snapshot.pendingQuestion && <QuestionCard key={questionKey(context.conversation.id, snapshot.pendingQuestion)} request={snapshot.pendingQuestion} drafts={questionDrafts} draftKey={questionKey(context.conversation.id, snapshot.pendingQuestion)} onAnswer={chat.answerQuestion} onInteract={chat.pauseQuestion} />}
    {snapshot.pendingAuthoring && <AuthoringApprovalDrawer key={`${snapshot.pendingAuthoring.turnId}:${snapshot.pendingAuthoring.toolId}`} request={snapshot.pendingAuthoring} onAnswer={(approved, note, values) => chat.answerAuthoring(snapshot.pendingAuthoring!, approved, note, values)} />}
    <WorkerRequests includeQuestions={!botConversation} conversationId={context.conversation.id} projectPath={directory ?? ""} agents={workflow?.data?.agents ?? []} drafts={questionDrafts} />
    <ChatComposer computerControl={<ComputerUseSession key={context.conversation.id} conversationId={context.conversation.id} onStop={chat.stop} />} terminalControl={terminalControl} botModelControl={botModelControl} botConversation={botConversation} projectless={global} companion={!botConversation && global && context.conversation.id === JARVITO_CHAT_ID} draftInsertion={draftInsertion} onOpenBrowser={embeddedBrowser ? () => void browser.open() : undefined} browserBusy={browser.busy} onOpenHttp={global ? undefined : openHttp} httpBusy={!!http.busy} agentModels={agentModels} chatModels={botConversation ? undefined : chatModels} compacting={chat.compacting} drafts={drafts} draftKey={context.conversation.id} historySnapshot={snapshot} queuedMessages={snapshot.queuedMessages} onRemoveQueued={chat.removeQueued} onDeleteQueued={chat.deleteQueued} onSendQueuedNow={chat.sendQueuedNow} onReorderQueued={chat.reorderQueued} onResumeQueue={chat.resumeQueue} running={snapshot.activeTurnId !== null} onStop={chat.stop} onSendMessage={chat.send} onExecutionChoiceChange={setRetryChoice} modelGroups={modelGroups} modelBindings={modelBindings} modelsReady={modelsReady} onRefreshModels={onRefreshModels} refreshingModels={refreshingModels} initialOptions={composerOptions} workflowSnapshot={workflow?.data} />
    {modelGroups.length === 0 && !botConversation && <p className="mt-2 text-center text-xs text-muted-foreground">Conecte uma conta em Configurações para enviar mensagens.</p>}
  </footer>;
  const conversation = (terminalControl?: ReactNode) =>
    <section aria-label={isNewConversation ? "Nova conversa" : undefined} data-empty={isNewConversation} className="new-conversation-stage relative isolate grid min-h-0 flex-1 overflow-hidden">
      <div className="conversation-transcript-slot relative z-10 flex min-h-0 overflow-hidden">
        {!isNewConversation && <Transcript questionDrafts={questionDrafts} snapshot={snapshot} chat={chat} retryChoice={retryChoice} receiptObscured={Boolean(outsideChat)} compact={botConversation ? { fallback: botConversation.recipient, adminId: botConversation.members.length ? botConversation.recipient.id : undefined, welcome: botConversation.welcome, workers: workflow?.data?.conversationId === context.conversation.id ? workflow.data.agents : undefined, awaitingUser: Boolean(snapshot.pendingQuestion || snapshot.pendingApproval || snapshot.pendingAuthoring) } : undefined} bots={botConversation?.bots} botMotions={botMotions} projectId={context.project?.id} onLatestVisibility={onLatestVisibility} onOpenArtifact={openArtifactReceipt} />}
      </div>
      <div className="new-conversation-brand-slot relative z-10 min-h-0 overflow-hidden" aria-hidden={!isNewConversation}>
        <div className="new-conversation-brand flex flex-col items-center gap-1 pb-5 text-center">
          {botConversation ? <><BotAvatar appearance={botConversation.recipient.appearance} size="large" motion="idle" /><p className="mt-2 text-sm text-muted-foreground">{botConversation.members.length ? `Envie uma mensagem a ${botConversation.recipient.name} ou mencione um participante.` : botConversation.recipient.description || `Envie uma mensagem a ${botConversation.recipient.name}.`}</p></> : <>
            <MutiraLogo variant="horizontal" alt="Mutira" className="h-auto w-64 max-w-full" />
            <h2 className="text-lg font-medium tracking-tight text-foreground">O que vamos construir?</h2>
          </>}
        </div>
      </div>
      <div className="conversation-composer-slot relative z-20 mx-auto w-full min-w-0">
        {composer(terminalControl)}
      </div>
      <div aria-hidden="true" className="new-conversation-spacer min-h-0" />
    </section>;
  return renderWorkspace(groupProject ? <ChatTerminalPanel projectId={groupProject.id}>{conversation}</ChatTerminalPanel> : conversation());
}

export function ChatArea({ group, projectChats, modelGroups = [], modelBindings, modelsReady, onRefreshModels, refreshingModels, library, chat, workflow, agentModels, onLatestVisibility, files, drafts: sharedDrafts, questionDrafts: sharedQuestionDrafts, botConversation, botModelControl, botMotions, artifactSlot }: { group?: boolean; projectChats?: ProjectChatTabs; botModelControl?: BotModelControl; artifactSlot?: HTMLElement | null; botConversation?: BotConversation; botMotions?: BotMotions; modelGroups?: ProviderModelGroup[]; modelBindings?: ModelBinding[]; modelsReady?: boolean; onRefreshModels?: () => Promise<ModelCatalogRefresh | null>; refreshingModels?: boolean; library: LibrarySnapshot | null; chat: ChatController; workflow?: WorkflowController; agentModels?: AgentModelsController; onLatestVisibility?: LatestVisibility; files?: ProjectFilesController; drafts?: Map<string, ChatDraft>; questionDrafts?: Map<string, QuestionDraft> }) {
  const [httpDrafts] = useState(() => new Map<string, HttpTab[]>());
  const [artifactTabs] = useState(() => new Map<string, ArtifactTab[]>());
  const [localDrafts] = useState(() => new Map<string, ChatDraft>());
  const [localQuestionDrafts] = useState(() => new Map<string, QuestionDraft>());
  const drafts = sharedDrafts ?? localDrafts;
  const questionDrafts = sharedQuestionDrafts ?? localQuestionDrafts;
  const id = library?.selection.conversationId;
  const project = library?.projects.find(item => item.id === library.selection.projectId);
  const workspace = library?.workspaces.find(item => item.id === project?.workspaceId);
  const conversation = library?.conversations.find(item => item.id === id);
  const global = conversation?.projectId === null;
  return <main aria-label="Conversa" aria-description={conversation?.title} className="flex h-full min-h-0 min-w-0 flex-col overflow-hidden bg-background">
    {!library ? <ConversationSkeleton /> : id && conversation && (global || project && workspace) ? <ConversationView group={group} projectChats={projectChats} botModelControl={botModelControl} artifactSlot={artifactSlot} key={`${id}:${conversation.projectId ?? "global"}:${global ? library.globalDirectory : ""}`} httpDrafts={httpDrafts} artifactTabs={artifactTabs} drafts={drafts} questionDrafts={questionDrafts} context={{ workspace: workspace ?? null, project: project ?? null, conversation, directory: library.globalDirectory }} botConversation={botConversation} botMotions={botMotions} modelGroups={modelGroups} modelBindings={modelBindings} modelsReady={modelsReady} onRefreshModels={onRefreshModels} refreshingModels={refreshingModels} chat={chat} workflow={workflow} agentModels={agentModels} onLatestVisibility={onLatestVisibility} files={files} /> : <Empty className="flex-1"><EmptyHeader><EmptyMedia variant="icon"><MessageSquare /></EmptyMedia><EmptyTitle>{project ? "Inicie uma conversa" : "Seu próximo projeto começa aqui"}</EmptyTitle><EmptyDescription>{project ? `Crie ou selecione uma conversa em ${project.name} pela barra lateral.` : "Adicione ou selecione um projeto na barra lateral."}</EmptyDescription></EmptyHeader></Empty>}
  </main>;
}
