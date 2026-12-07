import { lazy, Suspense, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Tabs as OptionsTabs } from "@base-ui/react/tabs";
import { AlertTriangle, BookOpen, Brain, Bug, ChevronLeft, ChevronRight, FolderCog, FolderGit2, GitCommitHorizontal, Globe2, Save, ShieldCheck, Sparkles, Users } from "lucide-react";
import { toast } from "sonner";
import { BotAvatar } from "@/components/bots/BotAvatar";
import type { BotItem } from "@/components/bots/types";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Hint } from "@/components/ui/hint";
import { Label } from "@/components/ui/label";
import { Skeleton } from "@/components/ui/skeleton";
import { TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { MarkdownEditor } from "@/components/MarkdownEditor";
import { libraryError, type Project } from "@/core/library";
import type { LibraryController } from "@/hooks/use-library";
import { useIsMobile } from "@/hooks/use-mobile";
import { publicationSettingsSchema, type PublicationSettings } from "@/core/publication";
import { ProjectRepositoriesSettings } from "./ProjectRepositoriesSettings";
import { ExecutionGrantsSettings } from "./ExecutionGrantsSettings";
import { ProjectIdentitySettings } from "./ProjectIdentitySettings";
import { ProjectKnowledgeSettings } from "./ProjectKnowledgeSettings";
import { ProjectLearningSettings } from "./ProjectLearningSettings";
import { CardsSkeleton } from "@/components/layout/LoadingSkeletons";
import { useSelfDevelopment } from "@/hooks/use-self-development";

const ProjectHttpSettings = lazy(() => import("@/components/http/ProjectHttpSettings").then(module => ({ default: module.ProjectHttpSettings })));
const ProjectSelfDevelopmentSettings = lazy(() => import("@/components/self-development/ProjectSelfDevelopmentSettings").then(module => ({ default: module.ProjectSelfDevelopmentSettings })));

const SECTIONS = [
  { value: "general", label: "Geral", Icon: FolderCog, description: "Nome, pasta e aparência do projeto na barra lateral." },
  { value: "knowledge", label: "Conhecimento", Icon: BookOpen, description: "Produto, arquitetura, regras e design que orientam os agentes." },
  { value: "learning", label: "Aprendizados", Icon: Brain, description: "Lembretes e preferências aprendidos com o seu feedback." },
  { value: "repositories", label: "Repositórios", Icon: FolderGit2, description: "Pastas Git e branches de referência usadas pelos agentes." },
  { value: "http", label: "Cliente HTTP", Icon: Globe2, description: "Ambientes, variáveis e configurações dos testes de API deste projeto." },
  { value: "commit", label: "Commit", Icon: GitCommitHorizontal, description: "Instruções do projeto para revisar mudanças e preparar commits." },
  { value: "execution", label: "Autorizações", Icon: ShieldCheck, description: "Autorizações de execução reutilizáveis neste projeto." },
] as const;

const GROUP_SECTIONS = [
  { ...SECTIONS[0], label: "Identidade" },
  { value: "bots", label: "Bots", Icon: Users, description: "Perfis dos bots que participam do grupo." },
  ...SECTIONS.slice(1).filter(section => section.value !== "execution"),
] as const;

type GroupBotOptions = {
  members: readonly BotItem[];
  adminBotId: string;
  pending: boolean;
  onEditBot: (id: string) => void;
  onEditMembers: () => void;
};

export function ProjectOptions({ project, projectUpdater, group }: {
  project: Project;
  projectUpdater: Pick<LibraryController, "pending" | "error" | "clearError" | "updateProject">;
  group?: GroupBotOptions;
}) {
  const groupMode = group !== undefined;
  const [active, setActive] = useState<string | null>(groupMode ? null : "general");
  const [visited, setVisited] = useState(groupMode ? [] : ["general"]);
  const previousOption = useRef<HTMLButtonElement | null>(null);
  const backButton = useRef<HTMLButtonElement>(null);
  const compact = useIsMobile();
  const selfDevelopment = useSelfDevelopment(project.id);
  const standardSections = groupMode ? GROUP_SECTIONS : SECTIONS;
  const sections = [...standardSections, ...(selfDevelopment.status?.eligible ? [{ value: "self-development", label: "Autodesenvolvimento", Icon: Bug, description: "Diagnósticos locais compartilhados explicitamente para corrigir o próprio Mutira." }] : [])];
  const selected = sections.find(section => section.value === active);
  const selectedValue = selected?.value;
  const open = (value: string) => {
    setActive(value);
    setVisited(current => current.includes(value) ? current : [...current, value]);
  };
  useEffect(() => {
    if (!groupMode) return;
    if (selectedValue) backButton.current?.focus();
    else previousOption.current?.focus();
  }, [groupMode, selectedValue]);
  const panels = {
    general: <ProjectIdentitySettings key={`${project.id}:${project.name}:${project.path}:${project.icon ?? ""}:${project.color ?? ""}`} project={project} updater={projectUpdater} onEditMembers={group?.onEditMembers} />,
    bots: group ? <GroupBotsSettings {...group} /> : null,
    knowledge: <ProjectKnowledgeSettings key={`${project.id}:${project.path}`} projectId={project.id} showBeadsImport={groupMode} />,
    learning: <ProjectLearningSettings key={`${project.id}:${project.path}`} projectId={project.id} />,
    repositories: <ProjectRepositoriesSettings key={`${project.id}:${project.path}`} projectId={project.id} projectPath={project.path} />,
    http: <Suspense fallback={<CardsSkeleton label="Carregando configurações HTTP" />}><ProjectHttpSettings key={project.id} projectId={project.id} /></Suspense>,
    commit: <ProjectCommitSettings key={project.id} projectId={project.id} />,
    execution: <ExecutionGrantsSettings key={project.id} projectId={project.id} />,
    "self-development": <Suspense fallback={<CardsSkeleton label="Carregando autodesenvolvimento" />}><ProjectSelfDevelopmentSettings key={project.id} controller={selfDevelopment} /></Suspense>,
  };

  if (groupMode) return <div className="@container/group-options flex h-full min-h-0 min-w-0 flex-col overflow-hidden">
    <nav aria-label="Opções do grupo" hidden={!!selected} className="min-h-0 overflow-y-auto overscroll-contain p-3">
      <Card size="sm" className="divide-y divide-border gap-0 py-0">
        {sections.map(section => <Button key={section.value} variant="ghost" type="button" className="h-11 w-full cursor-pointer justify-start gap-3 rounded-none px-3 text-left text-sm font-normal" onClick={event => {
          previousOption.current = event.currentTarget;
          open(section.value);
        }}>
          <section.Icon aria-hidden="true" className="size-4 text-muted-foreground" />
          <span className="min-w-0 flex-1 truncate">{section.label}</span>
          <ChevronRight aria-hidden="true" className="size-3.5 text-muted-foreground" />
        </Button>)}
      </Card>
    </nav>
    {selected && <div className="flex h-10 shrink-0 items-center gap-1 border-b border-border px-2">
      <Hint content="Voltar às opções"><Button ref={backButton} type="button" variant="ghost" size="icon-sm" aria-label="Voltar às opções do grupo" onClick={() => setActive(null)} className="cursor-pointer"><ChevronLeft aria-hidden="true" /></Button></Hint>
      <h3 className="truncate text-xs font-medium">{selected.label}</h3>
    </div>}
    {sections.filter(section => visited.includes(section.value)).map(section => <section
      key={section.value} aria-label={section.label} hidden={selected?.value !== section.value}
      className="min-h-0 min-w-0 flex-1 overflow-y-auto overscroll-contain p-3 scroll-pb-16"
    >
      {panels[section.value as keyof typeof panels]}
    </section>)}
  </div>;

  const projectSection = selected ?? SECTIONS[0];
  return <OptionsTabs.Root orientation="vertical" value={projectSection.value} onValueChange={value => {
    if (typeof value === "string") open(value);
  }} className="flex h-full min-h-0 min-w-0 gap-0 overflow-hidden">
    <div className="flex min-h-0 min-w-0 flex-1 flex-col">
      <header className="shrink-0 border-b border-border px-4 py-4 md:px-6">
        <h2 className="text-sm font-medium">{projectSection.label}</h2>
        <p className="mt-1 text-xs text-muted-foreground">{projectSection.description}</p>
      </header>
      {sections.map(section => <TabsContent key={section.value} value={section.value} keepMounted={visited.includes(section.value)} className="m-0 min-h-0 min-w-0 overflow-y-auto p-4 md:p-6">
        <div className="mx-auto w-full max-w-4xl">{panels[section.value as keyof typeof panels]}</div>
      </TabsContent>)}
    </div>
    <nav aria-label="Seções das opções do projeto" className="settings-navigation w-14 shrink-0 overflow-y-auto border-l border-border bg-sidebar p-2 md:w-48 md:p-3">
      <TabsList aria-label="Opções do projeto" className="h-auto w-full flex-col items-stretch justify-start gap-1 rounded-none bg-transparent p-0 group-data-horizontal/tabs:h-auto">
        {sections.map(section => <Hint key={section.value} content={section.label} disabled={!compact} side="left"><TabsTrigger value={section.value} className="h-10 flex-none cursor-pointer justify-center gap-2.5 px-2 text-xs md:justify-start">
          <section.Icon aria-hidden="true" className="size-4" />
          <span className="sr-only min-w-0 flex-1 text-left md:not-sr-only">{section.label}</span>
        </TabsTrigger></Hint>)}
      </TabsList>
    </nav>
  </OptionsTabs.Root>;
}

function GroupBotsSettings({ members, adminBotId, pending, onEditBot, onEditMembers }: GroupBotOptions) {
  return <div className="space-y-3">
    <Card size="sm" className="gap-0 py-0">
      {members.length ? <ul aria-label="Bots do grupo" className="divide-y divide-border">
        {members.map(bot => <li key={bot.id} className="flex items-center gap-2 px-3 py-2">
          <BotAvatar appearance={bot.appearance} size="small" />
          <div className="min-w-0 flex-1">
            <p className="font-medium [overflow-wrap:anywhere]">{bot.name}</p>
            <p className="text-xs text-muted-foreground">
              {bot.id === adminBotId && "Administrador · "}
              {bot.scopeProjectId ? "Só neste grupo" : "Global"}
            </p>
          </div>
          <Button type="button" variant="ghost" size="sm" className="shrink-0 cursor-pointer" aria-label={`Editar ${bot.name}`} disabled={pending} onClick={() => onEditBot(bot.id)}>
            Editar
          </Button>
        </li>)}
      </ul> : <p className="px-3 py-3 text-sm text-muted-foreground">Nenhum bot no grupo.</p>}
    </Card>
    <Button type="button" variant="outline" size="sm" className="max-w-full cursor-pointer" disabled={pending} onClick={onEditMembers}>
      <Users aria-hidden="true" />
      Gerenciar participantes
    </Button>
  </div>;
}

type Draft = Pick<PublicationSettings, "publishPrompt" | "prMode" | "prPrompt">;

function draftOf(settings: PublicationSettings): Draft {
  return { publishPrompt: settings.publishPrompt, prMode: settings.prMode, prPrompt: settings.prPrompt };
}

function OptionsSkeleton() {
  return <div role="status" aria-label="Carregando instruções de commit" className="space-y-4"><Skeleton className="h-24 w-full" /><Skeleton className="h-80 w-full" /></div>;
}

function ProjectCommitSettings({ projectId }: { projectId: string }) {
  const [settings, setSettings] = useState<PublicationSettings | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const generation = useRef(0);

  useEffect(() => {
    const request = ++generation.current;
    void invoke<unknown>("get_project_publication_settings", { projectId }).then(value => {
      if (generation.current !== request) return;
      const loaded = publicationSettingsSchema.parse(value);
      if (loaded.projectId !== projectId) throw new Error("Mismatched project settings");
      setSettings(loaded); setDraft(draftOf(loaded)); setError(null);
    }).catch(cause => {
      if (generation.current === request) setError(libraryError(cause, "Não foi possível carregar as opções de publicação."));
    });
    return () => { if (generation.current === request) generation.current += 1; };
  }, [projectId]);

  const changed = useMemo(() => settings && draft ? JSON.stringify(draft) !== JSON.stringify(draftOf(settings)) : false, [draft, settings]);
  if (error) return <Alert variant="destructive"><AlertTriangle /><AlertTitle>Opções de publicação indisponíveis</AlertTitle><AlertDescription>{error}</AlertDescription></Alert>;
  if (!settings || !draft) return <OptionsSkeleton />;

  const save = async () => {
    if (saving || !changed) return;
    setSaving(true);
    try {
      const saved = publicationSettingsSchema.parse(await invoke<unknown>("save_project_publication_settings", { projectId, settings: draft }));
      setSettings(saved); setDraft(draftOf(saved));
      toast.success("Opções de publicação salvas");
    } catch (cause) {
      toast.error(libraryError(cause, "Não foi possível salvar as opções de publicação."));
    } finally { setSaving(false); }
  };

  return <div className="space-y-5">
    <Card>
      <CardHeader className="border-b border-border">
        <div className="flex items-center gap-2"><CardTitle>Commit</CardTitle><Badge variant="outline" className="gap-1 text-[10px] text-primary"><Sparkles className="size-3" />IA</Badge></div>
        <CardDescription>Defina como o agente deve revisar, validar, separar arquivos e escrever a mensagem de commit.</CardDescription>
      </CardHeader>
      <CardContent className="space-y-2 pt-5">
        <Label htmlFor="project-publish-prompt">Instrução de publicação</Label>
        <MarkdownEditor id="project-publish-prompt" label="Instrução de publicação" value={draft.publishPrompt} maxLength={16_000} disabled={saving} onChange={publishPrompt => setDraft(current => current ? { ...current, publishPrompt } : current)} />
        <p className="text-[11px] text-muted-foreground">O agente Github combina esta instrução com o estado real do Git e as ações autorizadas na conversa.</p>
      </CardContent>
    </Card>

    <div className="sticky bottom-0 flex justify-end border-t border-border bg-background/95 py-4 backdrop-blur">
      <Button className="cursor-pointer gap-2" disabled={saving || !changed || !draft.publishPrompt.trim()} onClick={() => { void save(); }}><Save className="size-4" />{saving ? "Salvando…" : "Salvar opções"}</Button>
    </div>
  </div>;
}
