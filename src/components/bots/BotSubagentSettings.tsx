import { useId } from "react";
import { X } from "lucide-react";
import { toast } from "sonner";
import { ExecutorModelPicker } from "@/components/chat/ExecutorModelPicker";
import type { ProviderModelGroup } from "@/components/chat/ModelPicker";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { MAX_PARALLEL_SUBAGENTS, type SubagentSettings } from "@/core/bots";
import { executionChoice, executionSelection, sameExecutionTarget, type ExecutionSelection } from "@/core/executors";

export function BotSubagentSettings({ settings, modelGroups, disabled, error, onChange }: { settings: SubagentSettings; modelGroups: ProviderModelGroup[]; disabled?: boolean; error?: string; onChange: (settings: SubagentSettings) => void }) {
  const id = useId();
  const setModel = (selection: ExecutionSelection, index = settings.models.length) => {
    const choice = executionChoice(selection);
    if (settings.models.some((model, other) => other !== index && sameExecutionTarget(model, choice) && model.reasoning === choice.reasoning)) {
      toast.error("Este modelo já está disponível com esse nível de raciocínio.");
      return;
    }
    const models = [...settings.models];
    models[index] = choice;
    onChange({ ...settings, models });
  };
  const pickerStyle = "h-8 min-w-0 flex-1 justify-between border border-border bg-background px-2.5 text-xs";

  return <section aria-label="Subagentes" className="space-y-3 rounded-xl border border-border bg-card p-3">
    <div className="flex items-center justify-between gap-4">
      <div className="space-y-1">
        <Label htmlFor={`${id}-enabled`} className="cursor-pointer">Subagentes</Label>
        <p id={`${id}-help`} className="text-xs leading-5 text-muted-foreground">O bot pode delegar tarefas a sessões temporárias e revisar os resultados.</p>
      </div>
      <Switch id={`${id}-enabled`} aria-describedby={`${id}-help`} className="shrink-0 cursor-pointer" checked={settings.enabled} onCheckedChange={enabled => onChange({ ...settings, enabled })} disabled={disabled} />
    </div>
    {settings.enabled && <div className="space-y-2 border-t border-border pt-3">
      <div className="flex items-center justify-between gap-3">
        <Label htmlFor={`${id}-limit`}>Limite simultâneo</Label>
        <Select value={String(settings.maxParallel)} onValueChange={value => { if (value) onChange({ ...settings, maxParallel: Number(value) }); }} disabled={disabled}>
          <SelectTrigger id={`${id}-limit`} className="w-16 cursor-pointer"><SelectValue /></SelectTrigger>
          <SelectContent className="dark">
            {Array.from({ length: MAX_PARALLEL_SUBAGENTS }, (_, index) => String(index + 1)).map(limit => <SelectItem key={limit} value={limit} className="cursor-pointer">{limit}</SelectItem>)}
          </SelectContent>
        </Select>
      </div>
      <Label>Modelos disponíveis</Label>
      {settings.models.map((model, index) => <div key={JSON.stringify(model)} className="flex min-w-0 items-center gap-1">
        <ExecutorModelPicker modelGroups={modelGroups} selection={executionSelection(model)} disabled={disabled} showProviderIdentity side="bottom" allowModelDefault ariaLabel={`Selecionar modelo de subagente ${index + 1}`} triggerClassName={pickerStyle} onSelect={next => setModel(next, index)} />
        <Button type="button" aria-label={`Remover modelo de subagente ${index + 1}`} variant="ghost" size="icon-sm" className="shrink-0 cursor-pointer text-muted-foreground" disabled={disabled} onClick={() => onChange({ ...settings, models: settings.models.filter((_, other) => other !== index) })}><X aria-hidden="true" /></Button>
      </div>)}
      <ExecutorModelPicker modelGroups={modelGroups} selection={null} disabled={disabled} showProviderIdentity side="bottom" allowModelDefault ariaLabel="Adicionar modelo de subagente" triggerClassName={pickerStyle} onSelect={setModel} />
      {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
    </div>}
  </section>;
}
