import { Button } from "@/components/ui/button";
import { boardSchema, type Bead } from "@/core/dashboard";
import type { Project } from "@/core/library";
import { useDashboardQuery } from "@/hooks/use-dashboard-query";
import { BeadsBoard } from "./BeadsBoard";
import { DashboardSkeleton } from "./DashboardSkeleton";
import "./dashboard.css";

type ProjectIdentity = Pick<Project, "id" | "name">;
type BoardQuery = ReturnType<typeof useDashboardQuery<Bead[]>>;

export function ProjectKanban({ project }: { project: ProjectIdentity }) {
  const board = useDashboardQuery("get_project_beads", project.id, boardSchema);
  return <ProjectKanbanContent project={project} board={board} />;
}

export function ProjectKanbanContent({ project, board }: { project: ProjectIdentity; board: BoardQuery }) {
  return <>
    {board.error && <DashboardError message={board.error} retry={board.refresh} />}
    {board.data ? <BeadsBoard projectName={project.name} projectId={project.id} issues={board.data} onChanged={board.refresh} /> : !board.error && <DashboardSkeleton board />}
  </>;
}

export function DashboardError({ message, retry }: { message: string; retry: () => Promise<unknown> }) {
  return <div role="alert" className="m-4 flex items-center gap-3 rounded-md border border-destructive/25 bg-destructive/5 p-3 text-xs">
    <span className="min-w-0 flex-1 break-words text-destructive">{message}</span>
    <Button className="cursor-pointer" variant="outline" size="sm" onClick={() => { void retry(); }}>Tentar novamente</Button>
  </div>;
}
