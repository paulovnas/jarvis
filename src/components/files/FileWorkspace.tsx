import { Component, lazy, Suspense, useEffect, useRef, useState, type ReactNode } from "react";
import { FileSearch, Globe, Kanban, LockKeyhole, MessageSquare, Plus, RefreshCw, Send, X } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle } from "@/components/ui/alert-dialog";
import { Skeleton } from "@/components/ui/skeleton";
import { fileName, isAudioFile, isVideoFile } from "@/core/project-files";
import type { ProjectFilesController } from "@/hooks/use-project-files";
import { FileIcon } from "./FileIcon";
import type { BrowserController } from "@/hooks/use-browser";
import { BrowserPanel } from "@/components/browser/BrowserPanel";
import { BrowserDiscovery } from "@/components/browser/BrowserDiscovery";
import { useDesktopLayout } from "@/hooks/use-desktop-layout";
import { orderedItems } from "@/core/item-order";
import { SortableItem, SortableList } from "@/components/layout/SortableList";
import { Hint } from "@/components/ui/hint";
import type { HttpClientController } from "@/hooks/use-http-client";
import type { HttpRun } from "@/core/http-client";
import { HttpPanel } from "@/components/http/HttpPanel";
import { HttpCloseDialog } from "@/components/http/HttpCloseDialog";
import { VideoSkeleton, VideoViewer } from "./VideoViewer";
import { ArtifactPanel } from "@/components/artifacts/ArtifactPanel";
import type { ArtifactWorkspaceController } from "@/hooks/use-artifact-workspace";
import type { Artifact } from "@/core/artifacts";
import { BotAvatar } from "@/components/bots/BotAvatar";
import { ContinueInGroup, OpenProjectBotChat, type ProjectChatTabs } from "@/components/chat/ProjectChatActions";

const CodeViewer = lazy(async () => {
  // Monaco resolves translated labels while its modules initialize. Finish the
  // locale import before loading the editor's dependency graph.
  await import("./monaco-locale");
  return import("./CodeViewer");
});

function FileSkeleton() {
  return <div role="status" aria-label="Carregando visualização do arquivo" className="h-full space-y-3 p-5"><Skeleton className="h-4 w-3/4" /><Skeleton className="h-4 w-1/2" /><Skeleton className="h-4 w-4/5" /><Skeleton className="h-4 w-2/3" /></div>;
}

class ViewerBoundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError() { return { failed: true }; }
  render() { return this.state.failed ? <p role="alert" className="p-5 text-sm text-destructive">Não foi possível carregar o visualizador. Reabra o Jarvis para tentar novamente.</p> : this.props.children; }
}

export function FileWorkspace({ files, browser, http, onAnalyzeHttp, terminalLauncher, browserBanner, artifacts, onReviseArtifact, kanban, projectChats, children }: { files?: ProjectFilesController; browser?: BrowserController; http?: HttpClientController; onAnalyzeHttp?: (run: HttpRun) => void; terminalLauncher?: ReactNode; browserBanner?: ReactNode; artifacts?: ArtifactWorkspaceController; onReviseArtifact?: (artifact: Artifact) => void; kanban?: { selected: boolean; onSelect: (selected: boolean) => void; content: ReactNode }; projectChats?: ProjectChatTabs; children: ReactNode }) {
  const { layout, updateLayout } = useDesktopLayout();
  const [closingChat, setClosingChat] = useState<{ id: string; name: string } | null>(null);
  const sorting = useRef(false);
  const orderKey = `tabs:${browser?.conversationId ?? http?.conversationId ?? files?.projectId ?? ""}`;
  const tabs = orderedItems([...(files?.tabs.paths.map(path => `file:${path}`) ?? []), ...(browser?.snapshot.tabs.map(tab => `browser:${tab.id}`) ?? []), ...(http?.tabs.map(tab => `http:${tab.draft.id}`) ?? []), ...(artifacts?.tabs.map(tab => `artifact:${tab.artifact.id}`) ?? [])], layout.itemOrder[orderKey], id => id);
  const previousFile = useRef(files?.tabs.activePath);
  useEffect(() => {
    if (files?.tabs.activePath && files.tabs.activePath !== previousFile.current) { if (browser?.snapshot.activeId) browser.select(null); if (http?.activeId) http.select(null); if (artifacts?.activeId) artifacts.select(null); }
    previousFile.current = files?.tabs.activePath;
  }, [files?.tabs.activePath, browser, http, artifacts]);
  const previousArtifact = useRef<string | null>(null);
  const artifactSelection = artifacts?.activeId ?? null;
  useEffect(() => {
    if (artifactSelection && artifactSelection !== previousArtifact.current) {
      if (files?.tabs.activePath) files.select(null);
      if (browser?.snapshot.activeId) browser.select(null);
      if (http?.activeId) http.select(null);
    }
    previousArtifact.current = artifactSelection;
  }, [artifactSelection, browser, files, http]);
  const activeProjectChat = projectChats?.tabs.find(tab => tab.conversationId === projectChats.activeConversationId);
  const activeProjectChatId = activeProjectChat?.conversationId;
  const activeTab = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (activeProjectChatId) activeTab.current?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  }, [activeProjectChatId]);
  if (!files?.projectId && !browser && !http && !artifacts && !kanban && !projectChats) return children;
  const activeArtifact = artifacts?.tabs.find(tab => tab.artifact.id === artifactSelection);
  const artifactVisible = !!activeArtifact;
  const activeHttp = artifactVisible ? undefined : http?.tabs.find(tab => tab.draft.id === http.activeId);
  const activeBrowser = artifactVisible ? undefined : browser?.snapshot.tabs.find(tab => tab.id === browser.snapshot.activeId);
  const active = artifactVisible || activeBrowser || activeHttp ? null : files?.tabs.activePath;
  const chatValue = activeProjectChatId ? `bot:${activeProjectChatId}` : "chat";
  const tabValue = activeArtifact ? `artifact:${activeArtifact.artifact.id}` : activeHttp ? `http:${activeHttp.draft.id}` : activeBrowser ? `browser:${activeBrowser.id}` : active ? `file:${active}` : kanban?.selected ? "kanban" : chatValue;
  const backgroundChat = tabValue !== chatValue;
  const select = (value: unknown) => {
    if (sorting.current) return;
    kanban?.onSelect(value === "kanban");
    if (typeof value === "string" && value.startsWith("artifact:")) {
      artifacts?.select(value.slice(9));
      return;
    }
    artifacts?.select(null);
    if (typeof value === "string" && value.startsWith("http:")) { files?.select(null); browser?.select(null); http?.select(value.slice(5)); }
    else if (typeof value === "string" && value.startsWith("browser:")) { files?.select(null); http?.select(null); browser?.select(value.slice(8)); }
    else { browser?.select(null); http?.select(null); files?.select(typeof value === "string" && value.startsWith("file:") ? value.slice(5) : null); }
    if (projectChats && !projectChats.pending && value !== chatValue) {
      const id = value === "chat" ? projectChats.groupConversationId : projectChats.tabs.find(tab => value === `bot:${tab.conversationId}`)?.conversationId;
      if (id) projectChats.onSelect(id);
    }
  };
  const close = (event: React.MouseEvent<HTMLButtonElement>) => { const path = event.currentTarget.dataset.path; if (path) files?.close(path); };
  return <Tabs value={tabValue} onValueChange={select} className="h-full min-h-0 min-w-0 flex-1 gap-0">
    <div className="flex min-h-9 min-w-0 shrink-0 items-center gap-2 bg-transparent px-2">
      <div className="min-w-0 flex-1 overflow-x-auto overflow-y-hidden"><TabsList aria-label={artifacts ? "Abas da conversa e de artefatos" : "Chat, arquivos, navegador e HTTP"} onKeyDown={event => {
        // Let the drag sensor receive arrows without the tab list moving focus
        // or stopping propagation before the event reaches the document.
        if (sorting.current) event.preventBaseUIHandler();
      }} className="h-9 justify-start gap-1 rounded-none bg-transparent p-0">
        <TabsTrigger value="chat" className="h-7 flex-none cursor-pointer gap-1.5 px-3 text-xs"><MessageSquare aria-hidden="true" className="size-3.5" />Chat</TabsTrigger>
        {kanban && <TabsTrigger value="kanban" className="h-7 flex-none cursor-pointer gap-1.5 px-3 text-xs"><Kanban aria-hidden="true" className="size-3.5" />Kanban</TabsTrigger>}
        {projectChats?.tabs.map(tab => <div key={tab.conversationId} className="group/workspace-tab relative shrink-0">
          <TabsTrigger ref={tab.conversationId === activeProjectChatId ? activeTab : undefined} value={`bot:${tab.conversationId}`} title={tab.bot.name} aria-description={tab.running ? "Em atividade" : tab.unread ? "Mensagens não lidas" : undefined} className="h-7 max-w-48 cursor-pointer gap-1.5 pl-1.5 pr-7 text-xs">
            <BotAvatar appearance={tab.bot.appearance} size="small" />
            <span className="truncate">{tab.bot.name}</span>
            {(tab.running || tab.unread) && <span aria-hidden="true" className={`size-1.5 shrink-0 rounded-full ${tab.running ? "bg-primary motion-safe:animate-pulse" : "bg-primary"}`} />}
          </TabsTrigger>
          <Button type="button" variant="ghost" size="icon" aria-label={`Fechar chat com ${tab.bot.name}`} disabled={projectChats.pending} onClick={() => setClosingChat({ id: tab.conversationId, name: tab.bot.name })} className="absolute inset-y-0 right-0.5 my-auto size-5 cursor-pointer opacity-60 group-hover/workspace-tab:opacity-100 focus-visible:opacity-100"><X aria-hidden="true" className="size-3" /></Button>
        </div>)}
        <SortableList ids={tabs} horizontal onSortingChange={value => { sorting.current = value; }} onReorder={ids => updateLayout(current => ({ itemOrder: { ...current.itemOrder, [orderKey]: ids } }))}>{tabs.map(id => {
          const path = id.startsWith("file:") ? id.slice(5) : null;
          const tab = path === null ? browser?.snapshot.tabs.find(item => `browser:${item.id}` === id) : undefined;
          const httpTab = http?.tabs.find(item => `http:${item.draft.id}` === id);
          const artifact = artifacts?.tabs.find(item => `artifact:${item.artifact.id}` === id)?.artifact;
          const title = path ? fileName(path) : artifact?.title || httpTab?.request.name || tab?.title || "Navegador";
          return <SortableItem key={id} id={id}>{sort => <div data-workspace-tab={id} ref={sort.setNodeRef} style={sort.style} className="group/workspace-tab relative shrink-0">
            <Hint content={path ?? artifact?.filename ?? httpTab?.request.url ?? tab?.url}><TabsTrigger ref={sort.setActivatorNodeRef} {...sort.listeners} onKeyDown={event => {
              sort.listeners?.onKeyDown?.(event);
              if (sorting.current) event.preventBaseUIHandler();
            }} aria-describedby={sort.attributes["aria-describedby"]} value={id} className="h-7 max-w-64 cursor-pointer gap-1.5 pl-2 pr-7 text-xs">
              {artifact ? <FileIcon path={artifact.filename} /> : path ? <FileIcon path={path} /> : httpTab ? <Send className="size-3.5 shrink-0 text-onedark-green" /> : <Globe className="size-3.5 shrink-0 text-onedark-cyan" />}
              <span className={`truncate ${path ? "font-mono text-[11px]" : ""}`}>{httpTab && <span className="mr-1 font-mono text-[10px] text-onedark-green">{httpTab.request.method}</span>}{title}{httpTab?.dirty && <span aria-label="Edições não salvas"> *</span>}{path && files?.tabs.paths.some(other => other !== path && fileName(other) === fileName(path)) && <span className="ml-1 text-muted-foreground">· {path.slice(0, path.lastIndexOf("/")) || "/"}</span>}</span>
            </TabsTrigger></Hint>
            <Hint content={`Fechar ${path ?? title}`}><Button type="button" variant="ghost" size="icon" aria-label={path ? `Fechar arquivo ${path}` : artifact ? `Fechar artefato ${title}` : httpTab ? `Fechar requisição ${title}` : `Fechar navegador ${title}`} data-path={path ?? undefined} onClick={event => { if (path) close(event); else if (artifact) artifacts?.close(artifact.id); else if (httpTab) http?.requestClose(httpTab.draft.id); else if (tab) void browser?.command({ action: "close", id: tab.id }); }} className="absolute inset-y-0 right-0.5 my-auto size-5 cursor-pointer opacity-60 group-hover/workspace-tab:opacity-100 focus-visible:opacity-100 active:not-aria-[haspopup]:translate-y-0"><X className="size-3" /></Button></Hint>
          </div>}</SortableItem>;
        })}</SortableList>
        {browser?.loaded && browser.snapshot.backend === "embedded" && browser.snapshot.tabs.length > 0 && <Hint content="Nova aba do navegador"><Button type="button" variant="ghost" size="icon" aria-label="Nova aba do navegador" disabled={browser.busy} onClick={() => void browser.open()} className="size-6 shrink-0 cursor-pointer"><Plus className="size-3.5" /></Button></Hint>}
      </TabsList></div>
      {projectChats && <div className="flex shrink-0 items-center gap-1">
        {activeProjectChat && !backgroundChat && <ContinueInGroup key={activeProjectChat.conversationId} name={activeProjectChat.bot.name} turns={projectChats.turns} pending={projectChats.pending} onContinue={projectChats.onContinue} />}
        <OpenProjectBotChat bots={projectChats.bots} pending={projectChats.pending} onOpen={projectChats.onOpen} />
      </div>}
      {terminalLauncher}
      {browser?.snapshot.backend === "extension" && <BrowserDiscovery browser={browser} />}
    </div>
    {projectChats && closingChat && <AlertDialog open onOpenChange={open => { if (!open && !projectChats.pending) setClosingChat(null); }}>
      <AlertDialogContent className="dark">
        <AlertDialogHeader>
          <AlertDialogTitle>Fechar chat com {closingChat.name}?</AlertDialogTitle>
          <AlertDialogDescription>Ao fechar a aba, a sessão e o histórico desta conversa serão excluídos.</AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel disabled={projectChats.pending} className="cursor-pointer">Cancelar</AlertDialogCancel>
          <AlertDialogAction type="button" variant="destructive" disabled={projectChats.pending} className="cursor-pointer" onClick={async () => {
            if (await projectChats.onClose(closingChat.id)) setClosingChat(null);
          }}>{projectChats.pending ? "Excluindo…" : "Excluir sessão"}</AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>}
    <TabsContent value={chatValue} keepMounted inert={backgroundChat} className={`min-h-0 min-w-0 flex-1 flex-col ${backgroundChat ? "hidden" : "flex"}`}>{children}</TabsContent>
    {kanban && <TabsContent value="kanban" className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">{kanban.content}</TabsContent>}
    {activeArtifact && artifacts && <TabsContent value={`artifact:${activeArtifact.artifact.id}`} className="m-0 flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden"><ArtifactPanel key={`${activeArtifact.artifact.id}:${activeArtifact.revision ?? "latest"}`} conversationId={artifacts.conversationId} tab={activeArtifact} onRevise={onReviseArtifact} /></TabsContent>}
    {activeHttp && http && <TabsContent value={`http:${activeHttp.draft.id}`} className="m-0 min-h-0 min-w-0 flex-1 overflow-hidden"><HttpPanel http={http} tab={activeHttp} onAnalyze={run => onAnalyzeHttp?.(run)} /></TabsContent>}
    {http && <HttpCloseDialog http={http} />}
    {activeBrowser && browser && <TabsContent value={`browser:${activeBrowser.id}`} className="m-0 flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
      {browserBanner && <div className="shrink-0 pt-2">{browserBanner}</div>}
      <div className="min-h-0 min-w-0 flex-1"><BrowserPanel key={activeBrowser.id} browser={browser} tab={activeBrowser} /></div>
    </TabsContent>}
    {active && files && <TabsContent value={`file:${active}`} className="m-0 flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
      <div className="flex h-10 shrink-0 items-center gap-2 border-b border-border px-3 text-xs text-muted-foreground">
        <FileIcon path={active} />
        <Hint content={active} whenTruncated><span className="min-w-0 flex-1 truncate font-mono">{active}</span></Hint>
        <Badge variant="outline" className="h-6 gap-1.5 rounded-md border-onedark-yellow/30 bg-onedark-yellow/10 px-2.5 text-xs font-medium text-onedark-yellow">
          <LockKeyhole aria-hidden="true" />
          Somente leitura
        </Badge>
        <Hint content="Atualizar arquivo"><Button type="button" variant="ghost" size="icon" aria-label="Atualizar arquivo" onClick={files.refresh} disabled={files.active.loading} className="size-6 cursor-pointer"><RefreshCw className="size-3.5" /></Button></Hint>
      </div>
      <div className="min-h-0 min-w-0 flex-1">
        {files.active.loading ? isAudioFile(active) || isVideoFile(active) ? <VideoSkeleton audio={isAudioFile(active)} /> : <FileSkeleton /> : files.active.error ? <div className="flex h-full flex-col items-center justify-center gap-3 p-6 text-center"><FileSearch className="size-8 text-muted-foreground" /><p role="alert" className="max-w-md text-sm text-muted-foreground">{files.active.error}</p><Button type="button" variant="outline" onClick={files.refresh} className="cursor-pointer">Tentar novamente</Button></div> : files.active.video && files.projectId ? <VideoViewer key={files.active.video.url} projectId={files.projectId} file={files.active.video} /> : files.active.data ? <ViewerBoundary key={files.projectId}><Suspense fallback={<FileSkeleton />}><CodeViewer file={files.active.data} paths={files.tabs.paths} visible /></Suspense></ViewerBoundary> : null}
      </div>
      {files.active.data && <div className="flex h-6 shrink-0 items-center justify-end gap-3 border-t border-border px-3 font-mono text-[10px] text-muted-foreground"><span>{files.active.data.encoding}</span><span>{files.active.data.size.toLocaleString("pt-BR")} bytes</span></div>}
      {files.active.video && <div className="flex h-6 shrink-0 items-center justify-end gap-3 border-t border-border px-3 font-mono text-[10px] text-muted-foreground"><span>{files.active.video.mime}</span><span>{files.active.video.size.toLocaleString("pt-BR")} bytes</span></div>}
    </TabsContent>}
  </Tabs>;
}
