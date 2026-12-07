import { lazy, Suspense, useCallback, useEffect, useRef, useState } from "react";
import { useGroupRef } from "react-resizable-panels";
import { visiblePanels, rememberPanelResize } from "@/core/desktop-layout";
import { PanelToggle } from "./PanelToggle";
import { TitleBarSlot } from "./TitleBar";
import { StatusBar } from "./StatusBar";
import { readResource } from "@/core/resource-request";
import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
} from "@/components/ui/resizable";
import { ChatArea } from "@/components/chat/ChatArea";
import type { ProjectChatTabs } from "@/components/chat/ProjectChatActions";
import { DocumentSkeleton, SettingsSkeleton } from "./LoadingSkeletons";
import { accountList, canRefreshProviderModels, enabledModels, mergeModelCatalogRefresh, providerDisplayName, type ProviderAccount } from "@/core/provider-accounts";
import { Inspector, InspectorNavigation, type InspectorSection } from "./Inspector";
import { AppSidebar } from "./Sidebar";
import { BotsSidebar } from "@/components/bots/BotsSidebar";
import { BotDialog, GroupDialog, SectionDialog } from "@/components/bots/BotDialogs";
import { BotConversationProfile, ConversationDetails, ConversationIdentity } from "@/components/bots/ConversationIdentity";
import { Skeleton } from "@/components/ui/skeleton";
import { Button } from "@/components/ui/button";
import type { BotsSnapshot, BotTarget } from "@/core/bots";
import { useBotMotions } from "@/hooks/use-bot-motions";
import { useBotWorkspace } from "@/hooks/use-bot-workspace";
import { useLibrary } from "@/hooks/use-library";
import { useChat } from "@/hooks/use-chat";
import { useWorkflow } from "@/hooks/use-workflow";
import { useAgentModels } from "@/hooks/use-agent-models";
import { useProviderReferences } from "@/hooks/use-provider-references";
import { useAgentActivity } from "@/hooks/use-agent-activity";
import { useTerminalActivity } from "@/hooks/use-terminal-activity";
import { useDesktopLayout } from "@/hooks/use-desktop-layout";
import { DashboardSkeleton } from "@/components/dashboard/DashboardSkeleton";
import { EmptyWorkspace } from "./EmptyWorkspace";
import { useSettingsMenu } from "@/hooks/use-settings-menu";
import { useUnreadConversations } from "@/hooks/use-unread-conversations";
import { useProjectFiles } from "@/hooks/use-project-files";
import { mergeDrafts, type ChatDraft } from "@/core/chat";
import type { QuestionDraft } from "@/core/questions";
import { useBootstrapResources } from "@/hooks/use-bootstrap-resources";
import { openAuxiliaryWindow } from "@/core/auxiliary-windows";
import { useProviderSettingsChanges } from "@/hooks/use-provider-settings-changes";
import { toast } from "sonner";

const SettingsDialog = lazy(() => import("@/components/settings/SettingsDialog").then(module => ({ default: module.SettingsDialog })));
const ProjectDashboard = lazy(() => import("@/components/dashboard/ProjectDashboard").then(module => ({ default: module.ProjectDashboard })));
const ProjectOptions = lazy(() => import("@/components/dashboard/ProjectOptions").then(module => ({ default: module.ProjectOptions })));

export function Home({ initialBots }: { initialBots?: BotsSnapshot } = {}) {
  const bootstrapResources = useBootstrapResources();
  const updateBootstrapAccounts = bootstrapResources?.updateAccounts;
  // Outlive ChatArea remounts when navigating through dashboards/empty workspaces.
  const [drafts] = useState(() => new Map<string, ChatDraft>());
  const [questionDrafts] = useState(() => new Map<string, QuestionDraft>());
  const { layout, updateLayout } = useDesktopLayout();
  const library = useLibrary();
  const files = useProjectFiles(library.snapshot?.selection.projectId ?? null);
  const botWorkspace = useBotWorkspace(initialBots, library);
  const [details, setDetails] = useState<BotTarget | null>(null);
  const activeDetails = details && botWorkspace.selected?.kind === details.kind && botWorkspace.selected.id === details.id ? details : null;
  const attemptedJarvito = useRef<string | null>(null);
  useEffect(() => {
    if (botWorkspace.selected) {
      attemptedJarvito.current = null;
      return;
    }
    if (!botWorkspace.jarvito || !library.snapshot || botWorkspace.opening || library.pending) return;
    const fallback = library.snapshot.selection.conversationId ?? "empty";
    if (attemptedJarvito.current === fallback) return;
    attemptedJarvito.current = fallback;
    const jarvito = botWorkspace.jarvito;
    const open = botWorkspace.open;
    void Promise.resolve().then(() => open({ kind: "bot", id: jarvito.id }));
  }, [botWorkspace, library.pending, library.snapshot]);
  const sidebarLibrary = { ...library, select: (target: Parameters<typeof library.select>[0]) => {
    if (target.kind === "conversation") {
      const projectId = library.snapshot?.conversations.find(item => item.id === target.id)?.projectId;
      if (projectId) updateLayout(current => {
        const tabs = current.fileTabs[projectId];
        return tabs ? { fileTabs: { ...current.fileTabs, [projectId]: { ...tabs, activePath: null } } } : {};
      });
    }
    return library.select(target);
  } };
  const chat = useChat(library.snapshot?.selection.conversationId ?? null);
  const conversationId = library.snapshot?.selection.conversationId ?? null;
  const conversationScope = library.snapshot?.selection.projectId ?? `global:${library.snapshot?.globalDirectory ?? ""}`;
  const workflow = useWorkflow(library.snapshot?.selection.conversationId ?? null);
  const botMotions = useBotMotions(conversationId, chat.snapshot, chat.pendingTurn, workflow.data);
  const agentModels = useAgentModels(!initialBots);
  const runningConversationIds = useAgentActivity();
  const terminalCounts = useTerminalActivity();
  const dashboardProject = !initialBots && !library.snapshot?.selection.conversationId
    ? library.snapshot?.projects.find(project => project.id === library.snapshot?.selection.projectId)
    : undefined;
  const emptyWorkspace = !initialBots && library.snapshot && !library.snapshot.selection.conversationId && !library.snapshot.projects.length;
  const [artifactSlot, setArtifactSlot] = useState<HTMLDivElement | null>(null);
  const [windowWidth, setWindowWidth] = useState(() => window.innerWidth);
  const [preferredPanel, setPreferredPanel] = useState<"sidebar" | "inspector">("inspector");
  useEffect(() => {
    const resized = () => setWindowWidth(window.innerWidth);
    window.addEventListener("resize", resized);
    return () => window.removeEventListener("resize", resized);
  }, []);
  const projectTools = botWorkspace.selected?.kind !== "bot" && library.snapshot?.conversations.some(
    item => item.id === conversationId && item.projectId !== null,
  ) === true;
  const inspectorSection = conversationId && (layout.inspectorTab === "artifacts"
    || projectTools && (layout.inspectorTab === "github" || layout.inspectorTab === "explorer")) ? layout.inspectorTab : null;
  const inspectorLayout = inspectorSection || activeDetails ? layout : { ...layout, inspectorCollapsed: true };
  const panelLayout = visiblePanels(inspectorLayout, Boolean(dashboardProject || emptyWorkspace), windowWidth, preferredPanel);
  const sidebarCollapsed = panelLayout["home-sidebar-panel"] === 0;
  const inspectorCollapsed = !panelLayout["home-inspector-panel"];
  const availableWidth = Math.max(0, windowWidth - 32);
  const groupRef = useGroupRef();
  const [animating, setAnimating] = useState(false);
  const [closingInspector, setClosingInspector] = useState(false);
  const pendingSection = useRef<InspectorSection | null>(null);
  const layoutKey = JSON.stringify(panelLayout);
  useEffect(() => {
    // Let the panel group finish registering its resized pixel constraints.
    const frame = requestAnimationFrame(() => groupRef.current?.setLayout(JSON.parse(layoutKey) as Record<string, number>));
    return () => cancelAnimationFrame(frame);
  }, [groupRef, layoutKey, windowWidth]);
  useEffect(() => {
    if (!animating) return;
    const timer = setTimeout(() => setAnimating(false), 240);
    return () => clearTimeout(timer);
  }, [animating, layout.sidebarCollapsed, layout.inspectorCollapsed]);
  const toggleSidebar = () => {
    setAnimating(true);
    setPreferredPanel("sidebar");
    updateLayout({ sidebarCollapsed: !sidebarCollapsed });
  };
  const leftToggle = <TitleBarSlot side="left"><PanelToggle side="left" collapsed={sidebarCollapsed} onToggle={toggleSidebar} /></TitleBarSlot>;
  const openDetails = (target: BotTarget) => {
    pendingSection.current = null;
    setClosingInspector(false);
    setAnimating(true);
    setPreferredPanel("inspector");
    setDetails(target);
    updateLayout({ inspectorCollapsed: false });
  };
  const closeDetails = () => {
    setDetails(null);
    setAnimating(true);
    updateLayout({ inspectorCollapsed: true });
  };
  const selectInspector = (section: InspectorSection) => {
    if (activeDetails) {
      setDetails(null);
      setPreferredPanel("inspector");
      updateLayout({ inspectorTab: section, inspectorCollapsed: false });
      return;
    }
    if (closingInspector) { pendingSection.current = pendingSection.current === section ? null : section; return; }
    setAnimating(true);
    setPreferredPanel("inspector");
    if (inspectorCollapsed) { updateLayout({ inspectorTab: section, inspectorCollapsed: false }); return; }
    pendingSection.current = inspectorSection === section ? null : section;
    setClosingInspector(true);
    updateLayout({ inspectorCollapsed: true });
  };
  useEffect(() => {
    if (!closingInspector) return;
    const reducedMotion = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    const timer = setTimeout(() => {
      const section = pendingSection.current;
      setClosingInspector(false);
      if (section) { setAnimating(true); updateLayout({ inspectorTab: section, inspectorCollapsed: false }); }
    }, reducedMotion ? 0 : 240);
    return () => { clearTimeout(timer); pendingSection.current = null; };
  }, [closingInspector, conversationId, conversationScope, updateLayout]);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const openSettings = useCallback(() => {
    void openAuxiliaryWindow("settings").then(native => { if (!native) setSettingsOpen(true); }).catch(() => toast.error("Não foi possível abrir Configurações."));
  }, [setSettingsOpen]);
  const [latestVisibleId, setLatestVisibleId] = useState<string | null>(null);
  const onLatestVisibility = useCallback((id: string, visible: boolean) => {
    setLatestVisibleId(current => visible ? id : current === id ? null : current);
  }, []);
  const selectedId = library.snapshot?.selection.conversationId;
  const visibleChat = !settingsOpen && !files.tabs.activePath && !chat.error && latestVisibleId === selectedId && chat.snapshot?.conversationId === selectedId ? chat.snapshot : null;
  const unreadConversationIds = useUnreadConversations(visibleChat?.conversationId ?? null, visibleChat?.revision);
  useSettingsMenu(openSettings);
  const [localAccounts, setLocalAccounts] = useState<ProviderAccount[]>(() => bootstrapResources?.resources.accounts ?? []);
  const [localAccountsReady, setLocalAccountsReady] = useState(() => bootstrapResources?.resources.loaded.accounts ?? false);
  const accounts = bootstrapResources ? bootstrapResources.resources.accounts : localAccounts;
  const accountsReady = bootstrapResources ? bootstrapResources.resources.loaded.accounts : localAccountsReady;
  const accountsRef = useRef(accounts);
  useEffect(() => { accountsRef.current = accounts; }, [accounts]);
  const references = useProviderReferences(accounts, accountsReady);
  const accountsVersion = useRef(0);
  const loadAccountsInitially = useRef(!(bootstrapResources?.resources.loaded.accounts ?? false));
  const updateAccounts = useCallback((updated: ProviderAccount[]) => {
    accountsVersion.current += 1;
    if (updateBootstrapAccounts) updateBootstrapAccounts(updated);
    else { setLocalAccounts(updated); setLocalAccountsReady(true); }
  }, [updateBootstrapAccounts]);
  useProviderSettingsChanges(updateAccounts);
  const [refreshingModels, setRefreshingModels] = useState(false);
  const refreshInFlight = useRef(false);
  const refreshModels = useCallback(async () => {
    if (refreshInFlight.current) return null;
    refreshInFlight.current = true;
    setRefreshingModels(true);
    try {
      const fetched = accountList(await readResource("refresh_provider_models", { alias: null }));
      const report = mergeModelCatalogRefresh(accountsRef.current, fetched);
      if (report.refreshed.length > 0) updateAccounts(report.accounts);
      return report;
    } finally {
      refreshInFlight.current = false;
      setRefreshingModels(false);
    }
  }, [updateAccounts]);

  useEffect(() => {
    if (!loadAccountsInitially.current) return;
    loadAccountsInitially.current = false;
    let active = true;
    const version = accountsVersion.current;
    void readResource<ProviderAccount[]>("list_provider_accounts").then(
      (result) => {
        if (active && version === accountsVersion.current) updateAccounts(accountList(result));
      },
      () => {
        if (active && version === accountsVersion.current) setLocalAccounts([]);
      },
    );
    return () => {
      active = false;
    };
  }, [updateAccounts]);

  const modelGroups = accounts
    .filter((account) => account.enabled && account.modelsAvailable && enabledModels(account).length > 0)
    .map((account) => ({
      provider: account.alias,
      displayName: providerDisplayName(account),
      providerKind: account.providerKind,
      modelsStale: account.modelsStale,
      models: enabledModels(account).map((model) => ({
        value: `${account.alias}/${model.id}`,
        label: model.name,
        reasoningLevels: model.reasoningLevels,
        defaultReasoningLevel: model.defaultReasoningLevel,
        supportsFast: model.supportsFast === true,
      })),
    }));
  const canRefreshModels = accounts.some(canRefreshProviderModels);
  const editor = botWorkspace.editor;
  const bots = botWorkspace.snapshot;
  const sidebar = bots ? <BotsSidebar botMotions={botMotions} bots={bots.bots} groups={bots.groups} sections={bots.sections} order={bots.order} onMove={botWorkspace.move} onMoveSection={botWorkspace.moveSection} onCollapse={botWorkspace.collapseSection} selected={botWorkspace.opening ?? botWorkspace.selected}
    onSelect={(kind, id) => { if (activeDetails && (activeDetails.kind !== kind || activeDetails.id !== id)) closeDetails(); files.select(null); void botWorkspace.open({ kind, id }); }}
    onCreate={(kind, sectionId) => botWorkspace.showEditor({ kind, sectionId })}
    onEdit={(kind, id) => botWorkspace.showEditor({ kind, id })}
    unreadConversationIds={unreadConversationIds} runningConversationIds={runningConversationIds} />
    : <AppSidebar library={sidebarLibrary} runningConversationIds={runningConversationIds} unreadConversationIds={unreadConversationIds} terminalCounts={terminalCounts} />;
  const selectedGroup = botWorkspace.selectedGroup;
  const selectedProjectChat = botWorkspace.selectedProjectChat;
  const groupProject = library.snapshot?.projects.find(project => project.id === selectedGroup?.id);
  const groupMembers = bots?.bots.filter(bot => selectedGroup?.memberBotIds.includes(bot.id)) ?? [];
  const conversationMembers = selectedProjectChat ? [] : groupMembers;
  const groupHeaderMembers = [...conversationMembers].sort((left, right) => Number(botMotions.has(right.id)) - Number(botMotions.has(left.id))).slice(0, 3);
  const selectedBot = botWorkspace.selectedBot;
  const recipient = selectedBot ?? conversationMembers.find(bot => bot.id === selectedGroup?.adminBotId);
  const botConversation = recipient && bots ? { recipient, members: conversationMembers, bots: bots.bots, welcome: selectedProjectChat ? undefined : selectedGroup?.welcome } : undefined;
  const openingError = botWorkspace.openingError;
  const identity = selectedBot ? { name: selectedGroup ? `${selectedBot.name} · ${selectedGroup.name}` : selectedBot.name, participants: [selectedBot], group: false } : selectedGroup ? { name: selectedGroup.name, participants: groupHeaderMembers, group: true } : null;
  const chatSnapshot = chat.snapshot?.conversationId === conversationId ? chat.snapshot : null;
  const groupConversationId = selectedGroup?.conversationId;
  const projectChats: ProjectChatTabs | undefined = bots && selectedGroup && groupConversationId && conversationId ? {
    groupConversationId,
    activeConversationId: conversationId,
    bots: bots.bots.filter(bot => !bot.scopeProjectId || bot.scopeProjectId === selectedGroup.id),
    tabs: (selectedGroup.botChats ?? []).flatMap(tab => {
      const bot = bots.bots.find(item => item.id === tab.botId);
      return bot && (tab.open || tab.conversationId === conversationId) ? [{
        conversationId: tab.conversationId,
        bot,
        running: runningConversationIds.has(tab.conversationId),
        unread: unreadConversationIds.has(tab.conversationId),
      }] : [];
    }),
    turns: chatSnapshot?.turns ?? [],
    pending: Boolean(botWorkspace.opening || botWorkspace.pending || library.pending),
    onOpen: botId => {
      files.select(null);
      void botWorkspace.open({ kind: "group", id: selectedGroup.id }, botId);
    },
    onSelect: id => { void sidebarLibrary.select({ kind: "conversation", id }); },
    onClose: async id => {
      if (!await botWorkspace.closeProjectChat(id)) return false;
      drafts.delete(id);
      for (const key of questionDrafts.keys()) {
        if (key.startsWith(`[${JSON.stringify(id)},`)) questionDrafts.delete(key);
      }
      if (id === conversationId) files.select(null);
      return true;
    },
    onContinue: async text => {
      const previous = drafts.get(groupConversationId);
      drafts.set(groupConversationId, mergeDrafts(previous ?? { content: "" }, { content: text }));
      if (await sidebarLibrary.select({ kind: "conversation", id: groupConversationId })) return true;
      if (previous) drafts.set(groupConversationId, previous);
      else drafts.delete(groupConversationId);
      return false;
    },
  } : undefined;
  const openingCurrentGroup = botWorkspace.opening?.kind === "group" && botWorkspace.opening.id === selectedGroup?.id;
  const goalTurn = chat.pendingTurn ?? chatSnapshot?.turns.find(turn => turn.id === chatSnapshot.activeTurnId) ?? chatSnapshot?.turns[chatSnapshot.turns.length - 1];
  const goal = goalTurn?.tasks?.length ? { id: goalTurn.id, request: goalTurn.user, tasks: goalTurn.tasks, active: goalTurn.id === chatSnapshot?.activeTurnId } : undefined;
  const showsDetails = Boolean(activeDetails && !inspectorCollapsed);
  const rightDetails = activeDetails?.kind === "group" && selectedGroup && groupProject ? (
    <ConversationDetails name={selectedGroup.name} title="Opções do grupo" onClose={closeDetails}>
      <Suspense fallback={<DocumentSkeleton label="Carregando opções do grupo" />}>
        <ProjectOptions key={groupProject.id} project={groupProject} projectUpdater={library} group={{
          members: groupMembers,
          adminBotId: selectedGroup.adminBotId,
          pending: botWorkspace.pending,
          onEditBot: id => botWorkspace.showEditor({ kind: "bot", id }),
          onEditMembers: () => botWorkspace.showEditor({ kind: "group", id: selectedGroup.id }),
        }} />
      </Suspense>
    </ConversationDetails>
  ) : activeDetails?.kind === "bot" && selectedBot && conversationId ? (
    <ConversationDetails name={selectedBot.name} onClose={closeDetails}>
      <BotConversationProfile key={selectedBot.id} bot={selectedBot} groups={bots?.groups} motions={botMotions} modelGroups={modelGroups} conversationId={conversationId} pending={botWorkspace.pending} error={botWorkspace.error} busy={chat.pending || chat.compacting || !chat.snapshot || Boolean(chat.snapshot.activeTurnId || chat.snapshot.queuedMessages?.length)} onSave={draft => botWorkspace.save("save_bot", { bot: { ...draft, id: selectedBot.id } })} onDelete={selectedBot.isDefault ? undefined : () => void botWorkspace.save("delete_bot", { botId: selectedBot.id })} onCleared={chat.acceptClearedHistory} />
    </ConversationDetails>
  ) : null;
  const chatArea = <ChatArea group={!!selectedGroup} projectChats={projectChats} botModelControl={selectedBot ? {
    saving: botWorkspace.pending,
    onSave: model => botWorkspace.save("save_bot_model", { botId: selectedBot.id, model }),
  } : undefined} artifactSlot={artifactSlot} drafts={drafts} questionDrafts={questionDrafts} onLatestVisibility={onLatestVisibility} modelGroups={modelGroups} modelBindings={references.bindings} modelsReady={accountsReady && !references.loading} onRefreshModels={canRefreshModels ? refreshModels : undefined} refreshingModels={refreshingModels} library={library.snapshot} chat={chat} workflow={workflow} agentModels={agentModels} files={files} botConversation={botConversation} botMotions={botMotions} />;

  if (emptyWorkspace) {
    return <div data-testid="home-shell" className="desktop-shell dark flex h-full min-h-0 w-full flex-col bg-background text-foreground">{leftToggle}<div className="flex min-h-0 flex-1 gap-2 px-2 pb-2"><div inert={sidebarCollapsed} aria-hidden={sidebarCollapsed} className={`shrink-0 overflow-hidden transition-[width] duration-200 motion-reduce:transition-none ${sidebarCollapsed ? "w-0" : "w-64"}`}><div id="workspace-panel-content" className="h-full w-64 overflow-hidden rounded-xl border border-border bg-sidebar shadow-sm"><AppSidebar library={sidebarLibrary} runningConversationIds={runningConversationIds} unreadConversationIds={unreadConversationIds} terminalCounts={terminalCounts} /></div></div><EmptyWorkspace /></div><StatusBar accounts={accounts} onOpenSettings={openSettings} /><Suspense fallback={<SettingsSkeleton open={settingsOpen} onOpenChange={setSettingsOpen} />}><SettingsDialog open={settingsOpen} onOpenChange={setSettingsOpen} onAccountsChange={updateAccounts} /></Suspense></div>;
  }

  return (
    <div
      data-testid="home-shell"
      className="desktop-shell dark flex h-full min-h-0 w-full min-w-0 flex-col overflow-hidden bg-background font-sans text-foreground"
    >
      {leftToggle}
      <ResizablePanelGroup
        key={dashboardProject ? "dashboard" : "chat"}
        id="home-shell-panels"
        orientation="horizontal"
        defaultLayout={panelLayout}
        groupRef={groupRef}
        onLayoutChanged={(panels, meta) => {
          if (!meta.isUserInteraction) return;
          const update = rememberPanelResize(layout, panels, Boolean(dashboardProject));
          if (sidebarCollapsed && !layout.sidebarCollapsed) update.sidebarCollapsed = false;
          if (inspectorCollapsed && !layout.inspectorCollapsed) update.inspectorCollapsed = false;
          updateLayout(update);
        }}
        className={`h-full min-h-0 w-full flex-1 px-2 pb-2 ${animating ? "panels-animating" : ""}`}
      >
        <ResizablePanel
          id="home-sidebar-panel"
          collapsible
          defaultSize="20%"
          minSize={`${Math.min(220, availableWidth * 0.6)}px`}
          maxSize="500px"
          className="h-full min-h-0 min-w-0"
        >
          <div id="workspace-panel-content" inert={sidebarCollapsed} aria-hidden={sidebarCollapsed} className={`h-full min-w-0 overflow-hidden rounded-xl border border-border bg-sidebar shadow-sm transition-transform duration-200 motion-reduce:transition-none ${sidebarCollapsed ? "-translate-x-full" : ""}`}>{sidebar}</div>
        </ResizablePanel>

        {/* Keep each separator in geometric order: display:none breaks the panel
            library's adjacency map when a collapsed layout is restored. */}
        <ResizableHandle
          aria-label="Redimensionar barra lateral"
          aria-hidden={sidebarCollapsed}
          inert={sidebarCollapsed}
          className={`panel-separator cursor-col-resize bg-transparent hover:bg-accent/50 ${sidebarCollapsed ? "invisible w-0 pointer-events-none" : "w-2"}`}
        />

        <ResizablePanel
          id="home-main-panel"
          defaultSize={dashboardProject ? "80%" : "56%"}
          minSize={`${Math.min(360, availableWidth * 0.4)}px`}
          className="h-full min-h-0 min-w-0"
        >
          {botWorkspace.opening && !openingCurrentGroup ? <div role="status" aria-label="Abrindo conversa do bot" className="space-y-3 p-6"><Skeleton className="h-9 w-48" /><Skeleton className="h-20 max-w-lg" /></div>
          : dashboardProject ? <Suspense fallback={<DashboardSkeleton />}><ProjectDashboard key={dashboardProject.id} project={dashboardProject} projectUpdater={library} terminalCount={terminalCounts.get(dashboardProject.id) ?? 0} onSelectSession={id => { files.select(null); void library.select({ kind: "conversation", id }); }} /></Suspense>
            : bots && !botWorkspace.selected ? openingError ? <div className="space-y-3 p-6"><p role="alert" className="text-sm text-destructive">{openingError.message}</p><Button variant="outline" className="cursor-pointer" onClick={() => void botWorkspace.open(openingError.target)}>Tentar novamente</Button></div> : <div role="status" aria-label="Abrindo conversa do bot" className="space-y-3 p-6"><Skeleton className="h-9 w-48" /><Skeleton className="h-20 max-w-lg" /></div>
              : identity && botWorkspace.selected ? <div className="relative isolate flex h-full min-h-0 flex-col overflow-hidden pt-14">
                <div data-slot="conversation-island-overlay" className="pointer-events-none absolute inset-x-0 top-0 z-30">
                  <ConversationIdentity key={conversationId} {...identity} goal={goal} motions={botMotions} expanded={showsDetails} onToggle={() => { const target = botWorkspace.selected; if (showsDetails) closeDetails(); else if (target) openDetails(target); }} />
                </div>
                <div className="min-h-0 flex-1">{chatArea}</div>
              </div> : chatArea}
        </ResizablePanel>

        {!dashboardProject && <><ResizableHandle
          aria-label="Redimensionar inspector"
          aria-hidden={inspectorCollapsed}
          inert={inspectorCollapsed}
          className={`panel-separator cursor-col-resize bg-transparent hover:bg-accent/50 ${inspectorCollapsed ? "invisible w-0 pointer-events-none" : "w-2"}`}
        />

        <ResizablePanel
          id="home-inspector-panel"
          collapsible
          defaultSize="24%"
          minSize={`${Math.min(280, availableWidth * 0.6)}px`}
          maxSize="550px"
          className="h-full min-h-0 min-w-0"
        >
          <div id="inspector-panel-content" inert={inspectorCollapsed} aria-hidden={inspectorCollapsed} className={`h-full min-w-0 overflow-hidden rounded-xl border border-border bg-sidebar shadow-sm transition-transform duration-200 motion-reduce:transition-none ${inspectorCollapsed ? "translate-x-full" : ""}`}>{conversationId && (rightDetails ? <><InspectorNavigation section={null} collapsed projectTools={projectTools} onSelect={selectInspector} />{rightDetails}</> : <Inspector artifactSlotRef={setArtifactSlot} section={inspectorSection} collapsed={inspectorCollapsed} projectTools={projectTools} key={`${conversationId}:${conversationScope}`} onSelect={selectInspector} library={library.snapshot} files={files} />)}</div>
        </ResizablePanel></>}
      </ResizablePanelGroup>
      <StatusBar accounts={accounts} onOpenSettings={openSettings} />
      {bots && editor?.kind === "bot" && <BotDialog key={editor.id ?? "new-bot"} bot={bots.bots.find(bot => bot.id === editor.id)} modelGroups={modelGroups} initialSectionId={editor.sectionId} initialProjectId={editor.projectId} groups={bots.groups} pending={botWorkspace.pending} error={botWorkspace.error} onClose={botWorkspace.closeEditor} onSave={draft => void botWorkspace.save("save_bot", { bot: { ...draft, id: editor.id } }, "bot")} onDelete={editor.id && editor.id !== botWorkspace.jarvito?.id ? () => void botWorkspace.save("delete_bot", { botId: editor.id }) : undefined} />}
      {bots && editor?.kind === "group" && <GroupDialog key={editor.id ?? "new-group"} group={bots.groups.find(group => group.id === editor.id)} groups={bots.groups} bots={bots.bots} onNewBot={editor.id ? () => botWorkspace.showEditor({ kind: "bot", projectId: editor.id }) : undefined} onEditBot={id => botWorkspace.showEditor({ kind: "bot", id, projectId: editor.id })} pending={botWorkspace.pending} error={botWorkspace.error} onClose={botWorkspace.closeEditor} onSave={draft => void botWorkspace.save("save_bot_group", { group: { ...draft, id: editor.id } }, "group")} onDelete={editor.id ? () => void botWorkspace.deleteGroup(editor.id!) : undefined} />}
      {bots && editor?.kind === "section" && <SectionDialog key={editor.id ?? "new-section"} section={bots.sections.find(section => section.id === editor.id)} pending={botWorkspace.pending} error={botWorkspace.error} onClose={botWorkspace.closeEditor} onSave={name => void botWorkspace.save("save_bot_section", { section: { id: editor.id, name } })} onDelete={editor.id ? () => void botWorkspace.save("delete_bot_section", { sectionId: editor.id }) : undefined} />}

      <Suspense fallback={<SettingsSkeleton open={settingsOpen} onOpenChange={setSettingsOpen} />}><SettingsDialog
        open={settingsOpen}
        onOpenChange={setSettingsOpen}
        onAccountsChange={updateAccounts}
      /></Suspense>
    </div>
  );
}

export default Home;
