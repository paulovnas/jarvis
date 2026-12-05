import { useEffect, useState } from "react";
import { Archive, ChevronLeft, ChevronRight, Search, Upload } from "lucide-react";
import { toast } from "sonner";
import { artifactSize, importArtifact, listArtifacts, type ArtifactPage } from "@/core/artifacts";
import { libraryError } from "@/core/library";
import { FileIcon } from "@/components/files/FileIcon";
import { RowsSkeleton } from "@/components/layout/LoadingSkeletons";
import { Button } from "@/components/ui/button";
import { Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Input } from "@/components/ui/input";
import { Hint } from "@/components/ui/hint";
import type { ArtifactWorkspaceController } from "@/hooks/use-artifact-workspace";

type Loaded = { key: string; data: ArtifactPage } | { key: string; error: string };

export function ArtifactLibrary({ workspace }: { workspace: ArtifactWorkspaceController }) {
  const { conversationId, libraryRevision, open } = workspace;
  const [query, setQuery] = useState("");
  const [page, setPage] = useState(0);
  const [attempt, retry] = useState(0);
  const [loadingFile, setLoadingFile] = useState(false);
  const [loaded, setLoaded] = useState<Loaded>();
  const requestKey = JSON.stringify([conversationId, query, page, libraryRevision, attempt]);

  useEffect(() => {
    let current = true;
    void listArtifacts(conversationId, query, page).then(data => {
      if (current) setLoaded({ key: requestKey, data });
    }).catch((cause: unknown) => {
      if (current) setLoaded({ key: requestKey, error: libraryError(cause, "Não foi possível carregar os artefatos.") });
    });
    return () => { current = false; };
  }, [conversationId, query, page, requestKey]);

  const addFile = async () => {
    setLoadingFile(true);
    try {
      const artifact = await importArtifact(conversationId);
      if (artifact) {
        retry(previous => previous + 1);
        open(artifact);
        toast.success("Arquivo adicionado à biblioteca");
      }
    } catch (cause) {
      toast.error(libraryError(cause, "Não foi possível adicionar o arquivo."));
    } finally {
      setLoadingFile(false);
    }
  };

  const result = loaded?.key === requestKey ? loaded : undefined;
  return <section aria-label="Biblioteca de artefatos" className="flex h-full min-h-0 min-w-0 flex-col overflow-hidden bg-sidebar">
    <header className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-border px-3 pb-3 pt-2">
      <h2 className="text-sm font-semibold">Biblioteca de artefatos</h2>
      <Hint content="Adicionar arquivo"><Button variant="ghost" size="icon-sm" aria-label="Adicionar arquivo" className="cursor-pointer" disabled={loadingFile} onClick={() => void addFile()}><Upload aria-hidden="true" /></Button></Hint>
      <div className="relative w-full"><Search aria-hidden="true" className="pointer-events-none absolute inset-y-0 left-2.5 my-auto size-4 text-muted-foreground" />
        <Input type="search" aria-label="Buscar artefatos" placeholder="Buscar por título ou arquivo" value={query} className="h-8 pl-8 text-xs" onChange={event => { setQuery(event.currentTarget.value); setPage(0); }} />
      </div>
    </header>
    <div className="min-h-0 flex-1 overflow-auto overscroll-contain">
      <div className="px-2 pb-3 pt-2">
        {!result ? <RowsSkeleton label="Carregando artefatos" count={4} /> : "error" in result ? <div className="space-y-3 rounded-lg border border-border p-4"><p role="alert" className="text-sm text-destructive">{result.error}</p><Button size="sm" variant="outline" className="cursor-pointer" onClick={() => retry(previous => previous + 1)}>Tentar novamente</Button></div>
        : result.data.items.length ? <ul className="overflow-hidden rounded-xl border border-border bg-card divide-y divide-border">
          {result.data.items.map(artifact => <li key={artifact.id}>
            <Button variant="ghost" onClick={() => open(artifact)} aria-current={workspace.activeId === artifact.id ? "true" : undefined} className="h-auto min-h-12 w-full cursor-pointer justify-start gap-2 rounded-none px-2 py-1.5 text-left aria-[current=true]:bg-accent">
              <span className="grid size-8 shrink-0 place-items-center rounded-md border border-border bg-background"><FileIcon path={artifact.filename} /></span>
              <span className="min-w-0 flex-1"><span className="block truncate text-xs">{artifact.title}</span><span className="block truncate font-mono text-[10px] text-muted-foreground">{artifact.filename}</span></span>
              <span className="shrink-0 font-mono text-[10px] text-muted-foreground">v{artifact.revision} · {artifactSize(artifact.size)}</span>
            </Button>
          </li>)}
        </ul> : <Empty className="min-h-56 border border-border bg-card"><EmptyHeader><EmptyMedia variant="icon"><Archive /></EmptyMedia><EmptyTitle>{query.trim() ? "Nenhum resultado" : "Nenhum artefato ainda"}</EmptyTitle><EmptyDescription>{query.trim() ? "Busque por outro título ou nome de arquivo." : "Peça a um bot para criar um artefato ou adicione um arquivo do Mac."}</EmptyDescription></EmptyHeader></Empty>}
        {result && "data" in result && (page > 0 || result.data.hasMore) && <div className="mt-3 flex items-center justify-end gap-2"><Button size="sm" variant="ghost" disabled={!page} className="cursor-pointer" onClick={() => setPage(previous => previous - 1)}><ChevronLeft aria-hidden="true" />Anterior</Button><Button size="sm" variant="ghost" disabled={!result.data.hasMore} className="cursor-pointer" onClick={() => setPage(previous => previous + 1)}>Próxima<ChevronRight aria-hidden="true" /></Button></div>}
      </div>
    </div>
  </section>;
}
