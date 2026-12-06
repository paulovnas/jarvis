import { useCallback, useEffect, useState } from "react";
import { Download, FileText, MessageSquare } from "lucide-react";
import { toast } from "sonner";
import { artifactSize, exportArtifact, readArtifact, type Artifact, type ArtifactDetails } from "@/core/artifacts";
import { libraryError } from "@/core/library";
import { LazyChatMarkdown } from "@/components/chat/LazyChatMarkdown";
import { FileIcon } from "@/components/files/FileIcon";
import { DocumentSkeleton } from "@/components/layout/LoadingSkeletons";
import { Button } from "@/components/ui/button";
import { Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import type { ArtifactTab } from "@/hooks/use-artifact-workspace";

const HTML_POLICY = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; media-src data: blob:; base-uri 'none'; form-action 'none'";

function HtmlPreview({ title, content }: { title: string; content: string }) {
  const attachPreview = useCallback((frame: HTMLIFrameElement | null) => {
    if (!frame) return;
    // The application page allows only blob frames. The generated document has
    // an opaque sandbox origin and its own resource policy before any user HTML.
    const html = `<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${HTML_POLICY}"><style>:root{color-scheme:light dark;background:Canvas;color:CanvasText}</style>${content}`;
    const url = URL.createObjectURL(new Blob([html], { type: "text/html;charset=utf-8" }));
    frame.src = url;
    return () => URL.revokeObjectURL(url);
  }, [content]);
  return <iframe ref={attachPreview} title={`Prévia de ${title}`} sandbox="allow-scripts" referrerPolicy="no-referrer" className="absolute inset-0 size-full border-0 bg-background" />;
}

function FilePreview({ artifact, preview, source }: ArtifactDetails & { source: boolean }) {
  if (preview.kind === "image") {
    return <div className="flex h-full items-center justify-center overflow-auto p-5"><img alt={artifact.title} src={`data:${artifact.mime};base64,${preview.value}`} className="max-h-full max-w-full object-contain" /></div>;
  }
  if (preview.kind === "html" && !source) return <HtmlPreview title={artifact.title} content={preview.value.rendered} />;
  if (preview.kind === "text" && artifact.mime === "text/html" && !source) return <HtmlPreview title={artifact.title} content={preview.value} />;
  if (preview.kind === "text" && artifact.mime === "text/markdown" && !source) {
    return <article className="assistant-prose mx-auto min-w-0 max-w-3xl overflow-x-auto px-6 py-5 text-sm leading-7 [&_blockquote]:border-l-2 [&_blockquote]:pl-3 [&_h1]:text-xl [&_h2]:text-lg [&_h3]:font-semibold [&_h1]:font-semibold [&_h2]:font-semibold [&_ol]:list-decimal [&_ol]:pl-5 [&_p]:my-3 [&_pre]:my-3 [&_pre]:overflow-x-auto [&_pre]:rounded-md [&_pre]:border [&_pre]:border-border [&_pre]:bg-card [&_pre]:p-3 [&_pre]:text-xs [&_table]:block [&_table]:overflow-x-auto [&_td]:border [&_td]:p-2 [&_th]:border [&_th]:p-2 [&_ul]:list-disc [&_ul]:pl-5"><LazyChatMarkdown content={preview.value} /></article>;
  }
  if (preview.kind === "text" || preview.kind === "pdfText" || preview.kind === "html") {
    const code = preview.kind === "html" ? preview.value.source : preview.value;
    return <div className="p-4">{preview.kind === "pdfText" && <p className="mb-3 text-xs text-muted-foreground">Texto extraído do PDF</p>}<pre aria-label="Conteúdo do artefato" className="overflow-auto whitespace-pre-wrap break-words rounded-lg border border-border bg-card p-4 font-mono text-xs leading-6">{code}</pre></div>;
  }
  return <Empty className="h-full"><EmptyHeader><EmptyMedia variant="icon"><FileText /></EmptyMedia><EmptyTitle>Prévia indisponível</EmptyTitle><EmptyDescription>Use Salvar para abrir o arquivo original em um aplicativo compatível.</EmptyDescription></EmptyHeader></Empty>;
}

type Loaded = { key: string; data: ArtifactDetails } | { key: string; error: string };

export function ArtifactPanel({ conversationId, tab, onRevise }: { conversationId: string; tab: ArtifactTab; onRevise?: (artifact: Artifact) => void }) {
  const artifactId = tab.artifact.id;
  const [selected, setSelected] = useState(tab.revision);
  const [loaded, setLoaded] = useState<Loaded>();
  const [attempt, setAttempt] = useState(0);
  const [source, setSource] = useState(false);
  const [saving, setSaving] = useState(false);
  const requestKey = JSON.stringify([conversationId, artifactId, selected, tab.artifact.revision, attempt]);

  useEffect(() => {
    let current = true;
    void readArtifact(conversationId, artifactId, selected).then(data => {
      if (current) setLoaded({ key: requestKey, data });
    }).catch((cause: unknown) => {
      if (current) setLoaded({ key: requestKey, error: libraryError(cause, "Não foi possível abrir o artefato.") });
    });
    return () => { current = false; };
  }, [conversationId, artifactId, selected, requestKey]);

  const result = loaded?.key === requestKey ? loaded : undefined;
  const data = result && "data" in result ? result.data : undefined;
  const artifact = data?.artifact ?? tab.artifact;
  const versions = data?.versions ?? [];
  const latest = versions[0]?.revision;
  const canViewSource = data?.preview.kind === "html" || (data?.preview.kind === "text" && (artifact.mime === "text/html" || artifact.mime === "text/markdown"));
  const save = async () => {
    setSaving(true);
    try {
      if (await exportArtifact(conversationId, artifact)) toast.success("Artefato salvo");
    } catch (cause) {
      toast.error(libraryError(cause, "Não foi possível salvar o artefato."));
    } finally {
      setSaving(false);
    }
  };

  return <section aria-label={artifact.title} className="flex min-h-0 min-w-0 flex-1 flex-col border-t border-border bg-background">
    <header className="flex shrink-0 flex-wrap items-center gap-2 border-b border-border px-3 py-2">
      <div className="flex min-w-32 flex-1 items-center gap-2"><FileIcon path={artifact.filename} /><div className="min-w-0"><h2 className="truncate text-sm font-medium" title={artifact.title}>{artifact.title}</h2><p className="truncate font-mono text-[10px] text-muted-foreground" title={artifact.filename}>{artifact.filename} · {artifactSize(artifact.size)}</p></div></div>
      {versions.length > 1 ? <Select value={String(artifact.revision)} items={versions.map(version => ({ value: String(version.revision), label: `Versão ${version.revision}${version.revision === latest ? " · atual" : ""}` }))} onValueChange={value => { if (value) setSelected(Number(value) === latest ? undefined : Number(value)); }}>
        <SelectTrigger size="sm" aria-label="Versão do artefato" className="cursor-pointer text-xs"><SelectValue /></SelectTrigger>
        <SelectContent>{versions.map(version => <SelectItem key={version.revision} value={String(version.revision)} className="cursor-pointer">Versão {version.revision}{version.revision === latest ? " · atual" : ""}</SelectItem>)}</SelectContent>
      </Select> : <span className="font-mono text-[11px] text-muted-foreground">v{artifact.revision}</span>}
      {canViewSource && <Button variant="ghost" size="sm" className="cursor-pointer" onClick={() => setSource(current => !current)}>{source ? "Prévia" : "Código-fonte"}</Button>}
      {onRevise && <Button variant="ghost" size="sm" className="cursor-pointer" disabled={!data} onClick={() => onRevise(artifact)}><MessageSquare aria-hidden="true" />Pedir ajustes</Button>}
      <Button variant="outline" size="sm" className="cursor-pointer" disabled={saving || !data} onClick={() => void save()}><Download aria-hidden="true" />Salvar</Button>
    </header>
    <div className="relative min-h-0 flex-1 overflow-auto overscroll-contain">
      {!result ? <div className="px-5"><DocumentSkeleton label="Carregando artefato" /></div> : "error" in result ? <div className="space-y-3 p-5"><p role="alert" className="text-sm text-destructive">{result.error}</p><Button size="sm" variant="outline" className="cursor-pointer" onClick={() => setAttempt(previous => previous + 1)}>Tentar novamente</Button></div> : <FilePreview {...result.data} source={source} />}
    </div>
  </section>;
}
