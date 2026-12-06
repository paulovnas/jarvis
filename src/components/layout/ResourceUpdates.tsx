import { useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ArrowUpCircle, BookOpen, Boxes, Check, CircleAlert, Cpu, Sparkles } from "lucide-react";
import { toast } from "sonner";
import type { BootstrapResourcesController } from "@/core/bootstrap-context";
import { useBootstrapResources } from "@/hooks/use-bootstrap-resources";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger } from "@/components/ui/dialog";
import { Progress } from "@/components/ui/progress";
import { skillUpdateSchema, skillError } from "@/core/skills";
import { useCore } from "@/hooks/use-core";
import { CoreInstallProgress } from "@/components/core/CoreInstallProgress";
import { activeCoreItem } from "@/core/core-components";
import { ModelPicker, type ModelSelection } from "@/components/chat/ModelPicker";
import { accountGroups } from "@/components/settings/workflow/workflow-models";
import { executionChoice } from "@/core/executors";
import { resourceUpdateReviewSchema, type ResourceUpdateReview } from "@/core/resource-update-review";

type Operation = {
  completed: number;
  total: number;
  label: string;
};

const checkStatus = {
  compatible: "Verificado",
  attention: "Requer atenção",
  not_updated: "Atualização pendente",
  unverified: "Verificação inconclusiva",
};

const analysisVerdict = {
  compatible: "Nenhuma incompatibilidade detectada",
  possible_jarvis_change: "Pode exigir ajuste no Mutira",
  inconclusive: "São necessárias mais evidências",
};

export function ResourceUpdates() {
  const bootstrap = useBootstrapResources();
  if (!bootstrap) return null;
  return <ResourceUpdatesContent bootstrap={bootstrap} />;
}

function ResourceUpdatesContent({ bootstrap }: { bootstrap: BootstrapResourcesController }) {
  const updateBootstrapSkills = bootstrap.updateSkills;
  const core = useCore();
  const installing = useRef(false);
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [operation, setOperation] = useState<Operation | null>(null);
  const [errors, setErrors] = useState<string[]>([]);
  const [completed, setCompleted] = useState(false);
  const [model, setModel] = useState<ModelSelection | null>(null);
  const [review, setReview] = useState<{ report: ResourceUpdateReview; names: Map<string, string> } | null>(null);
  const [reviewFailed, setReviewFailed] = useState(false);

  const coreUpdates = useMemo(
    () => core.snapshot?.items.filter(activeCoreItem).filter((item) => item.updateAvailable) ?? [],
    [core.snapshot],
  );
  const skillUpdates = useMemo(
    () => bootstrap.resources.skills?.skills.filter((skill) => skill.updateAvailable) ?? [],
    [bootstrap.resources.skills],
  );
  const updateCount = coreUpdates.length + skillUpdates.length;
  const overallPercent = operation?.total
    ? Math.round(operation.completed / operation.total * 100)
    : 0;

  if (updateCount === 0 && !open && !review && !reviewFailed) return null;

  async function installAll() {
    if (installing.current || core.busy || updateCount === 0) return;
    installing.current = true;
    const selectedCore = coreUpdates.map((item) => ({
      id: item.id, previousVersion: item.installedVersion, expectedVersion: item.latestVersion,
    }));
    const selectedSkills = skillUpdates.map((skill) => skill.id);
    const names = new Map([...coreUpdates, ...skillUpdates].map(item => [item.id, item.name]));
    const total = selectedCore.length + selectedSkills.length;
    let done = 0;
    const failures: string[] = [];
    let updatedSkills: string[] = [];
    setBusy(true);
    setCompleted(false);
    setErrors([]);
    setReview(null);
    setReviewFailed(false);
    setOperation({ completed: 0, total, label: "Preparando atualizações" });
    try {
      if (selectedCore.length > 0) {
        setOperation({ completed: done, total, label: "Atualizando ferramentas do Core" });
        const result = await core.install(selectedCore.map(item => item.id), { silent: true });
        done += result.updated;
        failures.push(...result.errors);
        setOperation({ completed: done, total, label: selectedSkills.length ? "Preparando skills" : "Finalizando" });
      }

      if (selectedSkills.length > 0) {
        setOperation({ completed: done, total, label: "Atualizando skills do Marketplace" });
        try {
          const result = skillUpdateSchema.parse(await invoke("update_skills", { ids: selectedSkills }));
          updateBootstrapSkills(result.snapshot, true);
          done += result.updated;
          updatedSkills = result.updatedIds;
          failures.push(...result.errors);
        } catch (cause) {
          failures.push(skillError(cause));
        }
      }

      setErrors(failures);
      setCompleted(failures.length === 0 && done === total);
      setOperation({ completed: done, total, label: model ? "Verificando recursos para a análise de IA" : "Verificando recursos atualizados" });
      try {
        const report = resourceUpdateReviewSchema.parse(await invoke("review_resource_updates", {
          request: {
            core: selectedCore,
            skills: selectedSkills.map(id => ({ id, updated: updatedSkills.includes(id) })),
            model: model ? executionChoice(model) : null,
          },
        }));
        setReview({ report, names });
      } catch {
        setReviewFailed(true);
      }
      setOperation({ completed: done, total, label: failures.length ? "Atualização concluída com ressalvas" : "Instalação concluída" });
      if (failures.length === 0 && done === total) toast.success("Recursos atualizados");
    } catch {
      setErrors(["A atualização foi interrompida."]);
      setOperation({ completed: done, total, label: "Atualização interrompida" });
    } finally {
      installing.current = false;
      setBusy(false);
    }
  }

  return <Dialog open={open} onOpenChange={(next) => { if (!installing.current) setOpen(next); }}>
    <DialogTrigger render={<Button variant="ghost" size="sm" />} className="h-6 shrink-0 cursor-pointer gap-1.5 rounded-sm px-1.5 font-mono text-[10px] text-onedark-yellow" aria-label={updateCount ? `${updateCount} ${updateCount === 1 ? "atualização de recurso disponível" : "atualizações de recursos disponíveis"}` : "Resultado da última atualização de recursos"}>
      <Boxes className="size-3" />
      <span>{updateCount ? "Atualizações de recursos" : "Última atualização de recursos"}</span>
      {updateCount > 0 && <Badge variant="outline" className="border-onedark-yellow/25 bg-onedark-yellow/5 text-onedark-yellow">{updateCount}</Badge>}
    </DialogTrigger>
    <DialogContent className="dark flex max-h-[82vh] flex-col overflow-hidden sm:max-w-xl" showCloseButton={!busy}>
      <DialogHeader className="shrink-0">
        <DialogTitle className="flex items-center gap-2 text-base"><Sparkles className="size-4 text-onedark-yellow" />Atualizações de recursos</DialogTitle>
        <DialogDescription>Atualize as ferramentas do Core e as skills instaladas pelo Marketplace.</DialogDescription>
      </DialogHeader>

      <div className="min-h-0 space-y-5 overflow-y-auto pr-1">
        {updateCount > 0 && <Card className="flex-row flex-wrap items-center justify-between gap-2 p-3">
          <div className="min-w-0">
            <p className="text-xs font-medium">Análise de compatibilidade</p>
            <p className="mt-1 text-xs text-muted-foreground">O modelo interpreta as verificações de instalação e de execução do Mutira.</p>
          </div>
          <ModelPicker modelGroups={accountGroups(bootstrap.resources.accounts)} selection={model} onSelect={setModel} onClear={() => setModel(null)} clearLabel="Somente diagnóstico" ariaLabel="Modelo para analisar as atualizações" showProviderIdentity disabled={busy} />
        </Card>}
        {coreUpdates.length > 0 && <section aria-labelledby="resource-core-title" className="space-y-2">
          <div className="flex items-center gap-2"><Cpu className="size-3.5 text-onedark-cyan" /><h3 id="resource-core-title" className="micro-label text-muted-foreground">Core</h3><Badge variant="secondary">{coreUpdates.length}</Badge></div>
          {coreUpdates.map((item) => <Card key={item.id} className="gap-0 p-3">
            <div className="flex min-w-0 items-center gap-3">
              <span className="flex size-8 shrink-0 items-center justify-center rounded-md border border-onedark-cyan/25 bg-onedark-cyan/5 text-onedark-cyan"><Cpu className="size-4" /></span>
              <span className="min-w-0 flex-1"><span className="block truncate text-xs font-medium">{item.name}</span><span className="mt-1 block truncate font-mono text-[10px] text-muted-foreground">{item.installedVersion ?? "versão local"} → {item.latestVersion ?? "nova versão"}</span></span>
              {busy && item.stage && <Badge variant="outline" className="border-onedark-cyan/25 text-onedark-cyan">Em andamento</Badge>}
            </div>
            {busy && item.stage && <CoreInstallProgress item={item} operation="Atualização" onCancel={() => void core.cancel(item.id)} cancelling={core.cancellingId === item.id} />}
          </Card>)}
        </section>}

        {skillUpdates.length > 0 && <section aria-labelledby="resource-skills-title" className="space-y-2">
          <div className="flex items-center gap-2"><BookOpen className="size-3.5 text-onedark-purple" /><h3 id="resource-skills-title" className="micro-label text-muted-foreground">Skills do Marketplace</h3><Badge variant="secondary">{skillUpdates.length}</Badge></div>
          {skillUpdates.map((skill) => <Card key={skill.id} className="gap-0 p-3"><div className="flex min-w-0 items-center gap-3"><span className="flex size-8 shrink-0 items-center justify-center rounded-md border border-onedark-purple/25 bg-onedark-purple/5 text-onedark-purple"><BookOpen className="size-4" /></span><span className="min-w-0 flex-1"><span className="block truncate text-xs font-medium">{skill.name}</span><span className="mt-1 block truncate font-mono text-[10px] text-muted-foreground">{skill.source ?? "Marketplace"} · nova revisão disponível</span></span></div></Card>)}
        </section>}

        {updateCount === 0 && completed && <Alert className="border-onedark-green/25 bg-onedark-green/5 text-onedark-green"><Check /><AlertDescription className="text-onedark-green">Todas as atualizações foram instaladas.</AlertDescription></Alert>}
        {errors.length > 0 && <Alert variant="destructive"><CircleAlert /><AlertDescription><ul className="space-y-1">{errors.map((error, index) => <li key={`${error}/${index}`}>{error}</li>)}</ul></AlertDescription></Alert>}

        {operation && <div role="status" aria-live="polite" className="space-y-2 rounded-md border border-border bg-secondary/25 p-3">
          <div className="flex items-center justify-between gap-3 text-xs"><span>{operation.label}</span><span className="font-mono tabular-nums text-onedark-yellow">{overallPercent}%</span></div>
          <Progress value={overallPercent} aria-label={operation.label} className="[&_[data-slot=progress-track]]:h-1.5 [&_[data-slot=progress-indicator]]:bg-onedark-yellow" />
          <p className="font-mono text-[9px] text-muted-foreground">{operation.completed}/{operation.total} recursos concluídos</p>
        </div>}
        {reviewFailed && <Alert variant="destructive"><CircleAlert /><AlertDescription>As verificações de compatibilidade ficaram indisponíveis.</AlertDescription></Alert>}
        {review && <section aria-labelledby="resource-checks-title" className="space-y-2">
          <h3 id="resource-checks-title" className="text-xs font-medium">Verificações do Mutira</h3>
          <Card className="divide-y divide-border gap-0 py-0">
            {review.report.resources.map(item => <div className="space-y-1 px-3 py-2" key={`${item.kind}/${item.id}`}>
              <div className="flex flex-wrap items-center justify-between gap-1">
                <p className="text-xs font-medium">{review.names.get(item.id) ?? item.id}</p>
                <Badge variant="outline" className={item.status === "compatible" ? "text-onedark-green" : "text-onedark-yellow"}>{checkStatus[item.status]}</Badge>
              </div>
              {item.kind === "core" && (item.previousVersion || item.installedVersion) && <p className="font-mono text-[10px] text-muted-foreground">{item.previousVersion ?? "Sem instalação anterior"} → {item.installedVersion ?? "Versão não verificada"}</p>}
              {item.checks.length > 0 && <ul className="flex flex-wrap gap-x-3 gap-y-1 text-[10px] text-muted-foreground">
                {item.checks.map(check => <li key={check.label} className="inline-flex items-center gap-1">{check.passed ? <Check className="size-3 text-onedark-green" aria-label="Passou" /> : <CircleAlert className="size-3 text-onedark-yellow" aria-label="Falhou" />}{check.label}</li>)}
              </ul>}
            </div>)}
          </Card>
          {review.report.analysis && <Alert>
            <Sparkles />
            <AlertDescription><strong>{analysisVerdict[review.report.analysis.verdict]}</strong><p className="whitespace-pre-wrap break-words">{review.report.analysis.summary}</p></AlertDescription>
          </Alert>}
          {review.report.analysisUnavailable && <Alert><CircleAlert /><AlertDescription>O modelo não retornou um parecer válido. Os resultados acima são das verificações do Mutira.</AlertDescription></Alert>}
        </section>}
      </div>

      <DialogFooter className="shrink-0">
        {updateCount > 0 && <Button disabled={busy || core.busy} onClick={() => void installAll()} className="cursor-pointer"><ArrowUpCircle data-icon="inline-start" />{busy ? "Atualização em andamento…" : `Instalar ${updateCount === 1 ? "atualização" : `${updateCount} atualizações`}`}</Button>}
      </DialogFooter>
    </DialogContent>
  </Dialog>;
}
