import { useState, type Ref } from "react";
import { Archive, ChevronRight, GitBranch, FolderOpen } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { Hint } from "@/components/ui/hint";
import { ProjectExplorer } from "@/components/files/ProjectExplorer";
import type { LibrarySnapshot } from "@/core/library";
import type { ProjectFilesController } from "@/hooks/use-project-files";
import { useSessionFiles } from "@/hooks/use-session-files";
import { ChangedFiles } from "./ChangedFiles";
import { GithubRepositoriesPanel } from "./GithubRepositoriesPanel";
import { TitleBarSlot } from "./TitleBar";

export type InspectorSection = "github" | "explorer" | "artifacts";
const sections = [
  { value: "github", label: "GitHub", icon: GitBranch },
  { value: "explorer", label: "Explorer", icon: FolderOpen },
  { value: "artifacts", label: "Artefatos", icon: Archive },
] as const;

type InspectorNavigationProps = {
  section: InspectorSection | null;
  collapsed: boolean;
  projectTools: boolean;
  onSelect: (section: InspectorSection) => void;
};

export function InspectorNavigation({ section, collapsed, projectTools, onSelect }: InspectorNavigationProps) {
  return <TitleBarSlot side="right"><div role="group" aria-label="Lateral direita" className="flex items-center gap-0.5 px-1">
    {sections.filter(item => projectTools || item.value === "artifacts").map(({ value, label, icon: Icon }) => {
      const active = !collapsed && section === value;
      return <Hint key={value} content={`${active ? "Recolher" : "Abrir"} ${label}`}>
        <Button type="button" variant="ghost" size="icon-sm" aria-label={label} aria-pressed={active} aria-expanded={active} aria-controls="inspector-panel-content"
          onClick={() => onSelect(value)} className={`size-7 cursor-pointer rounded-md ${active ? "bg-accent text-foreground" : "text-muted-foreground hover:text-foreground"}`}>
          <Icon aria-hidden="true" className="size-4" />
        </Button>
      </Hint>;
    })}
  </div></TitleBarSlot>;
}

export function Inspector({ library, files, section, collapsed, projectTools, onSelect, artifactSlotRef }: InspectorNavigationProps & {
  library: LibrarySnapshot | null;
  files?: ProjectFilesController;
  artifactSlotRef: Ref<HTMLDivElement>;
}) {
  const [explorerVisited, setExplorerVisited] = useState(section === "explorer");
  const [githubVisited, setGithubVisited] = useState(section === "github");
  const projectId = projectTools ? library?.selection.projectId : null;
  const project = library?.projects.find(project => project.id === projectId);
  const conversationId = library?.selection.conversationId;
  const selectSection = (value: InspectorSection) => {
    if (value === "github") setGithubVisited(true);
    if (value === "explorer") setExplorerVisited(true);
    onSelect(value);
  };
  return <aside aria-label="Painel da conversa" className="flex h-full min-h-0 flex-col bg-sidebar">
    <InspectorNavigation section={section} collapsed={collapsed} projectTools={projectTools} onSelect={selectSection} />
    {section === "artifacts" && !collapsed && <div ref={artifactSlotRef} className="min-h-0 flex-1" />}
    {projectId && (githubVisited || section === "github") && <div hidden={section !== "github"} className="min-h-0 flex-1">
      <GithubRepositoriesPanel key={projectId} projectId={projectId} active={section === "github"} />
    </div>}
    {projectId && files && (explorerVisited || section === "explorer") && <div hidden={section !== "explorer"} className="min-h-0 flex-1">
      <div className="flex h-full min-h-0 flex-col">
        <div className="min-h-0 flex-1">
          <ProjectExplorer key={projectId} projectId={projectId} projectName={project?.name ?? "Projeto"} selected={files.tabs.activePath} onOpen={files.open} />
        </div>
        {conversationId && <ProjectChanges conversationId={conversationId} projectPath={project?.path} />}
      </div>
    </div>}
  </aside>;
}

function ProjectChanges({ conversationId, projectPath }: { conversationId: string; projectPath?: string }) {
  const { files, error } = useSessionFiles(conversationId);
  if (error) return <p role="alert" className="border-t border-border p-2 text-xs text-destructive">{error}</p>;
  if (!files.length) return null;
  return <Collapsible className="shrink-0 border-t border-border p-1">
    <CollapsibleTrigger render={<Button variant="ghost" />} className="group w-full cursor-pointer justify-start text-xs">
      Arquivos alterados <span className="text-muted-foreground">{files.length}</span>
      <ChevronRight aria-hidden="true" className="ml-auto size-3 text-muted-foreground group-aria-expanded:rotate-90" />
    </CollapsibleTrigger>
    <CollapsibleContent className="max-h-44 overflow-y-auto px-1.5">
      <ChangedFiles files={files} conversationId={conversationId} projectPath={projectPath} />
    </CollapsibleContent>
  </Collapsible>;
}
