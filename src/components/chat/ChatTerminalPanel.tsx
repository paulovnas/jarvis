import { lazy, Suspense, useId, useLayoutEffect, useRef, type ReactNode } from "react";
import { PanelBottomClose, Terminal } from "lucide-react";
import { useGroupRef } from "react-resizable-panels";
import { Button } from "@/components/ui/button";
import { Hint } from "@/components/ui/hint";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "@/components/ui/resizable";
import { DocumentSkeleton } from "@/components/layout/LoadingSkeletons";
import { DEFAULT_TERMINAL_PANEL, rememberTerminalPanel } from "@/core/desktop-layout";
import { useDesktopLayout } from "@/hooks/use-desktop-layout";

const TerminalWorkspace = lazy(() => import("./TerminalWorkspace").then(module => ({ default: module.TerminalWorkspace })));

export function ChatTerminalPanel({ projectId, children }: { projectId: string; children: (launcher: ReactNode) => ReactNode }) {
  const id = useId();
  const groupRef = useGroupRef();
  const launcherRef = useRef<HTMLButtonElement>(null);
  const { layout, updateLayout } = useDesktopLayout();
  const key = `project:${projectId}`;
  const { open, size } = layout.terminalPanels[key] ?? DEFAULT_TERMINAL_PANEL;
  const defaultLayout = { conversation: open ? 100 - size : 100, terminals: open ? size : 0 };

  useLayoutEffect(() => {
    groupRef.current?.setLayout({ conversation: open ? 100 - size : 100, terminals: open ? size : 0 });
  }, [groupRef, open, size]);

  const setOpen = (next: boolean) => updateLayout(current => rememberTerminalPanel(current, key, { open: next }));
  const label = open ? "Recolher terminais" : "Abrir terminais";
  const launcher = <Hint content={label}><Button ref={launcherRef} type="button" variant="ghost" size="icon-sm"
    aria-label={label} aria-expanded={open} aria-controls={id} onClick={() => setOpen(!open)}
    className="shrink-0 cursor-pointer text-muted-foreground aria-expanded:bg-accent aria-expanded:text-foreground"
  ><Terminal aria-hidden="true" /></Button></Hint>;

  return <ResizablePanelGroup groupRef={groupRef} orientation="vertical" defaultLayout={defaultLayout} className="min-h-0 min-w-0 flex-1" onLayoutChanged={(panels, meta) => {
    if (!meta.isUserInteraction) return;
    if (panels.terminals === 0) setOpen(false);
    else if (panels.terminals !== size) updateLayout(current => rememberTerminalPanel(current, key, { size: Math.min(65, Math.max(20, panels.terminals)) }));
  }}>
    <ResizablePanel id="conversation" minSize="35%" className="flex min-h-0 min-w-0 flex-col">
      {children(launcher)}
    </ResizablePanel>
    <ResizableHandle aria-label="Redimensionar painel de terminais" disabled={!open} aria-hidden={!open} inert={!open}
      className={`cursor-row-resize bg-border hover:bg-primary/50 ${open ? "aria-[orientation=horizontal]:h-1" : "pointer-events-none invisible aria-[orientation=horizontal]:h-0"}`} />
    <ResizablePanel id="terminals" collapsible minSize="20%" maxSize="65%" className="min-h-0 min-w-0">
      <aside id={id} aria-label="Painel de terminais" hidden={!open} className="flex h-full min-h-0 flex-col overflow-hidden rounded-t-xl border-x border-t border-border bg-sidebar">
        {open && <>
          <header className="flex h-9 shrink-0 items-center justify-between border-b border-border px-3">
            <h2 className="flex items-center gap-2 text-xs font-medium"><Terminal aria-hidden="true" className="size-3.5 text-muted-foreground" />Terminais</h2>
            <Hint content="Fechar painel de terminais"><Button type="button" variant="ghost" size="icon-sm" aria-label="Fechar painel de terminais" onClick={() => {
              setOpen(false);
              launcherRef.current?.focus();
            }} className="cursor-pointer"><PanelBottomClose aria-hidden="true" /></Button></Hint>
          </header>
          <div className="min-h-0 flex-1 overflow-hidden">
            <Suspense fallback={<DocumentSkeleton label="Carregando terminais do grupo" />}><TerminalWorkspace projectId={projectId} /></Suspense>
          </div>
        </>}
      </aside>
    </ResizablePanel>
  </ResizablePanelGroup>;
}
