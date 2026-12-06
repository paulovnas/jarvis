import { useEffect, useRef, useState, type RefObject } from "react";
import { invoke } from "@tauri-apps/api/core";
import { toast } from "sonner";
import { z } from "zod";
import {
  AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription,
  AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";
import { libraryError } from "@/core/library";

const statusSchema = z.enum(["available", "pending_follow_up", "unavailable"]);
const importResultSchema = z.object({
  imported: z.number().int().nonnegative(),
  alreadyImported: z.number().int().nonnegative(),
  followUpQueued: z.boolean(),
});
type Availability = { status: z.infer<typeof statusSchema>; error?: never } | { status?: never; error: string };

const formatCount = new Intl.NumberFormat("pt-BR");

function beadsError(cause: unknown, fallback: string) {
  return libraryError(typeof cause === "string" ? { message: cause } : cause, fallback);
}

async function getAvailability(projectId: string): Promise<Availability> {
  const fallback = "Não foi possível verificar a disponibilidade da importação do Beads.";
  try {
    const result = statusSchema.safeParse(await invoke("get_project_beads_import_status", { projectId }));
    return result.success ? { status: result.data } : { error: fallback };
  } catch (cause) {
    return { error: beadsError(cause, fallback) };
  }
}

export function ProjectBeadsImport({ projectId, refreshVersion, fallbackFocus }: { projectId: string; refreshVersion: number; fallbackFocus: RefObject<HTMLButtonElement | null> }) {
  const [availability, setAvailability] = useState<Availability | null>(null);
  const [open, setOpen] = useState(false);
  const [pending, setPending] = useState<"check" | "import" | null>(null);
  const [importError, setImportError] = useState<string | null>(null);
  const inFlight = useRef(false);
  const request = useRef(0);
  const actionButton = useRef<HTMLButtonElement>(null);

  useEffect(() => () => { request.current += 1; }, []);
  useEffect(() => {
    if (inFlight.current) return;
    const id = ++request.current;
    void getAvailability(projectId).then(next => { if (id === request.current) setAvailability(next); });
  }, [projectId, refreshVersion]);

  const available = availability?.status === "available";
  const followUpPending = availability?.status === "pending_follow_up";
  const error = availability?.error ?? importError;

  const perform = async (action: "check" | "import") => {
    if (inFlight.current) return;
    const id = ++request.current;
    inFlight.current = true;
    setPending(action);
    if (action === "import") {
      setImportError(null);
      try {
        const result = importResultSchema.safeParse(await invoke("import_project_beads", { projectId }));
        if (id !== request.current) return;
        if (!result.success) throw new Error("Não foi possível confirmar o resultado. Verifique o estado da importação.");
        const { imported, alreadyImported, followUpQueued } = result.data;
        const counts = `${formatCount.format(imported)} ${imported === 1 ? "tarefa importada" : "tarefas importadas"}, ${formatCount.format(alreadyImported)} ${alreadyImported === 1 ? "já importada" : "já importadas"}.`;
        if (followUpQueued) {
          toast.success("Solicitação de revisão na fila do grupo", { description: counts });
        } else {
          toast.warning("Solicitação de revisão pendente", { description: counts });
        }
      } catch (cause) {
        if (id !== request.current) return;
        const title = followUpPending ? "Não foi possível enfileirar a solicitação de revisão" : "Não foi possível concluir a importação do Beads";
        const message = beadsError(cause, `${title}. Tente novamente.`);
        setImportError(message);
        toast.error(title, { description: message });
      }
    }
    const next = await getAvailability(projectId);
    if (id !== request.current) return;
    if (action === "check" && next.status) setImportError(null);
    setAvailability(next);
    setOpen(false);
    setPending(null);
    inFlight.current = false;
  };

  return <AlertDialog open={open} onOpenChange={next => { if (!inFlight.current) setOpen(next); }}>
    {(available || followUpPending || error) && <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-3 border-b border-border pb-4">
      <div className="flex min-w-0 flex-[1_1_13rem] flex-col gap-1">
        <p className="text-sm font-medium">Tarefas do Beads</p>
        {available && <p className="text-xs text-muted-foreground">Adicione as tarefas da pasta do grupo ao quadro do Mutira.</p>}
        {followUpPending && <p className="text-xs text-muted-foreground">A solicitação de revisão ainda precisa entrar na fila do grupo.</p>}
        {error && <p role="alert" className="wrap-anywhere text-xs text-destructive">{error}</p>}
      </div>
      {available ? <AlertDialogTrigger disabled={pending !== null} render={<Button ref={actionButton} variant="outline" size="sm" className="cursor-pointer" />}>
        Importar tarefas do Beads
      </AlertDialogTrigger> : <Button ref={actionButton} variant="outline" size="sm" className="cursor-pointer" disabled={pending !== null} onClick={() => { void perform(followUpPending ? "import" : "check"); }}>
        {pending && <Spinner aria-hidden="true" className="motion-reduce:animate-none" />}
        {followUpPending ? (pending ? "Enfileirando…" : "Tentar enviar novamente") : (pending ? "Verificando…" : "Verificar novamente")}
      </Button>}
    </div>}
    <AlertDialogContent finalFocus={() => actionButton.current ?? fallbackFocus.current ?? true}>
      <AlertDialogHeader>
        <AlertDialogTitle>Importar tarefas do Beads?</AlertDialogTitle>
        <AlertDialogDescription>
          As tarefas do Beads serão preservadas e adicionadas ao quadro deste grupo.
          A pasta <code className="font-mono">.beads</code> será arquivada em <code className="font-mono">.old-beads</code>, junto com uma cópia do <code className="font-mono">AGENTS.md</code> da raiz do projeto, se houver.
          O Mutira colocará na fila do grupo uma solicitação para revisar o <code className="font-mono">AGENTS.md</code> e as regras em Conhecimento.
        </AlertDialogDescription>
      </AlertDialogHeader>
      <AlertDialogFooter>
        <AlertDialogCancel className="cursor-pointer" disabled={pending === "import"}>Cancelar</AlertDialogCancel>
        <AlertDialogAction className="cursor-pointer" disabled={!open || !available || pending !== null} onClick={() => { void perform("import"); }}>
          {pending === "import" && <Spinner aria-hidden="true" className="motion-reduce:animate-none" />}
          {pending === "import" ? "Importando…" : "Confirmar importação"}
        </AlertDialogAction>
      </AlertDialogFooter>
    </AlertDialogContent>
  </AlertDialog>;
}
