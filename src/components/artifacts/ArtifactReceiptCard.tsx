import { ArrowUpRight } from "lucide-react";
import { FileIcon } from "@/components/files/FileIcon";
import { Button } from "@/components/ui/button";
import type { Artifact } from "@/core/artifacts";

export function ArtifactReceiptCard({ artifact, onOpen }: { artifact: Artifact; onOpen: (artifact: Artifact) => void }) {
  return <Button variant="outline" className="h-auto max-w-md cursor-pointer justify-start gap-3 self-start px-3 py-2 text-left" onClick={() => onOpen(artifact)} aria-label={`Abrir artefato ${artifact.title}`}>
    <FileIcon path={artifact.filename} />
    <span className="min-w-0 flex-1"><span className="block truncate text-sm">{artifact.title}</span><span className="block truncate font-mono text-[10px] text-muted-foreground">{artifact.filename} · v{artifact.revision}</span></span>
    <ArrowUpRight aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />
  </Button>;
}
