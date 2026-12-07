import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Bell, Bot, Languages, MessageSquareText, Monitor, Moon, Send, Sparkles, TimerReset } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import { Input } from "@/components/TextInput";
import { ModelPicker } from "@/components/chat/ModelPicker";
import { accountGroups } from "./workflow/workflow-models";
import { executionChoice, executionSelection } from "@/core/executors";
import type { ProviderAccount } from "@/core/provider-accounts";
import { modelProblem, type ModelChoice, type ReferenceKind } from "@/core/provider-references";
import { libraryError } from "@/core/library";
import { chatSendModes, closeBehaviors, operationModes, responseLanguages, sleepModes, systemSnapshotSchema, type SystemPreferences, type SystemSnapshot } from "@/core/system-preferences";

const systemError = (cause: unknown, fallback: string) => typeof cause === "string" ? cause : libraryError(cause, fallback);

export function SystemSettings({ accounts = [], accountsReady = true }: { accounts?: ProviderAccount[]; accountsReady?: boolean }) {
  const [snapshot, setSnapshot] = useState<SystemSnapshot | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [timeoutDraft, setTimeoutDraft] = useState("30");
  const [nameDraft, setNameDraft] = useState("");
  const lock = useRef(false);
  const applySnapshot = useCallback((next: SystemSnapshot) => {
    setSnapshot(next);
    setTimeoutDraft(String(next.preferences.askUserTimeoutSeconds));
    setNameDraft(next.preferences.userDisplayName ?? "");
  }, []);
  useEffect(() => {
    let alive = true; let changed = false; let unlisten: (() => void) | undefined;
    const start = async () => {
      try {
        const stop = await listen("system:changed", event => {
          const data = systemSnapshotSchema.safeParse(event.payload);
          if (alive && data.success) { changed = true; applySnapshot(data.data); }
        });
        if (!alive) { stop(); return; } unlisten = stop;
        const initial = systemSnapshotSchema.parse(await invoke("get_system_preferences"));
        if (alive && !changed) applySnapshot(initial);
      } catch (cause) { if (alive) setError(systemError(cause, "Não foi possível carregar as preferências.")); }
    };
    void start();
    return () => { alive = false; unlisten?.(); };
  }, [applySnapshot, attempt]);

  const save = async (patch: Partial<SystemPreferences>) => {
    if (!snapshot || lock.current) return;
    lock.current = true; setBusy(true); setError(null);
    try { applySnapshot(systemSnapshotSchema.parse(await invoke("save_system_preferences", { preferences: { ...snapshot.preferences, ...patch } }))); }
    catch (cause) { setError(systemError(cause, "Não foi possível salvar as preferências.")); }
    finally { lock.current = false; setBusy(false); }
  };
  const test = async () => {
    if (lock.current) return;
    lock.current = true; setBusy(true); setError(null);
    try { await invoke("test_system_notification"); toast.success("Notificação enviada ao sistema", { description: "Se o aviso não aparecer, confira as notificações do Mutira e o modo Não incomodar nos ajustes do sistema." }); }
    catch (cause) { setError(systemError(cause, "Não foi possível enviar a notificação.")); }
    finally { lock.current = false; setBusy(false); }
  };
  const commitQuestionTimeout = () => {
    if (!snapshot) return;
    const value = Number(timeoutDraft);
    if (!Number.isInteger(value) || value < 1 || value > 3600) {
      setError("O tempo das perguntas deve ficar entre 1 e 3.600 segundos.");
      setTimeoutDraft(String(snapshot.preferences.askUserTimeoutSeconds));
      return;
    }
    if (value !== snapshot.preferences.askUserTimeoutSeconds) void save({ askUserTimeoutSeconds: value });
  };
  const problem = error ?? snapshot?.sleepError ?? snapshot?.notificationError ?? snapshot?.companionError;
  const operationMode = snapshot?.preferences.operationMode ?? "yolo";
  const configuredModelProblem = (choice: ModelChoice | null | undefined, kind: ReferenceKind) =>
    accountsReady && choice ? modelProblem(choice, accounts, kind) : null;
  const refinementProblem = configuredModelProblem(snapshot?.preferences.promptRefinementModel, "prompt_refinement");
  const predictionProblem = configuredModelProblem(snapshot?.preferences.messagePredictionModel, "message_prediction");
  return <section aria-labelledby="system-settings-title" className="space-y-3">
    <h2 id="system-settings-title" className="settings-section-title"><Monitor aria-hidden="true" className="size-4" />Aplicativo</h2>
    {!snapshot ? error ? <div className="space-y-2"><p role="alert" className="text-xs text-destructive">{error}</p><Button size="sm" variant="outline" className="cursor-pointer" onClick={() => { setError(null); setAttempt(n => n + 1); }}>Tentar novamente</Button></div> : <Card role="status" aria-label="Carregando preferências do sistema" size="sm" className="settings-group">{[0, 1, 2, 3, 4, 5, 6, 7].map((key) => <div key={key} className="settings-row"><div className="settings-row-copy space-y-2"><Skeleton className="h-4 w-36" /><Skeleton className="h-3 w-3/4" /></div><Skeleton className="h-8 w-56 max-w-full" /></div>)}</Card> : <>
      <Card role="region" aria-label="Preferências do aplicativo" size="sm" className="settings-group">
        <div id="user-display-name" className="settings-row">
          <div className="settings-row-copy">
            <Label htmlFor="preferred-name" className="text-sm font-medium">Seu nome</Label>
            <p id="preferred-name-help" className="mt-1 text-xs leading-5 text-muted-foreground">Os bots usam este nome ao falar com você e ao marcar você nos grupos.</p>
          </div>
          <div className="settings-row-control flex w-full items-center gap-2 sm:w-64">
            <Input id="preferred-name" aria-describedby="preferred-name-help" placeholder="Como quer ser chamado?" maxLength={60} className="h-8 min-w-0" value={nameDraft} disabled={busy} onChange={event => setNameDraft(event.target.value)}
              onKeyDown={event => { if (event.key === "Enter" && nameDraft.trim() && nameDraft.trim() !== snapshot.preferences.userDisplayName) void save({ userDisplayName: nameDraft.trim() }); }} />
            <Button type="button" size="sm" variant="outline" className="cursor-pointer" disabled={busy || !nameDraft.trim() || nameDraft.trim() === snapshot.preferences.userDisplayName} onClick={() => void save({ userDisplayName: nameDraft.trim() })}>Salvar nome</Button>
          </div>
        </div>
        <div className="settings-row">
          <div className="settings-row-copy">
            <Label htmlFor="operation-mode" className="cursor-pointer text-sm font-medium">Modo de operação</Label>
            <p id="operation-mode-description" className="mt-1 text-xs leading-5 text-muted-foreground">
              {operationMode === "yolo"
                ? "Os agentes podem executar comandos no computador e concluir tarefas de Git sem aprovações do Mutira. Vale para tarefas novas ou retomadas."
                : "O Mutira pede aprovação nas ações previstas pelo fluxo. O modo YOLO dá autonomia aos agentes em tarefas novas ou retomadas."}
            </p>
          </div>
          <div className="settings-row-control w-full sm:w-64">
            <Select value={operationMode} disabled={busy} onValueChange={value => {
              if (value === "supervised" || value === "yolo") void save({ operationMode: value });
            }}>
              <SelectTrigger id="operation-mode" aria-describedby="operation-mode-description" size="sm" className="w-full cursor-pointer text-sm"><SelectValue>{operationModes[operationMode]}</SelectValue></SelectTrigger>
              <SelectContent>{Object.entries(operationModes).map(([value, label]) => <SelectItem key={value} value={value} className="cursor-pointer text-xs">{label}</SelectItem>)}</SelectContent>
            </Select>
          </div>
        </div>
        {snapshot.traySupported && <div className="settings-row">
          <div className="settings-row-copy">
            <Label htmlFor="close-behavior" className="cursor-pointer text-sm font-medium">Ao fechar o Mutira</Label>
            <p className="mt-1 text-xs leading-5 text-muted-foreground">Na bandeja, as tarefas continuam. Use Encerrar no menu da bandeja para sair.</p>
          </div>
          <div className="settings-row-control w-full sm:w-64">
            <Select value={snapshot.preferences.closeBehavior} disabled={busy} onValueChange={value => { if (value === "tray" || value === "exit") void save({ closeBehavior: value }); }}>
              <SelectTrigger id="close-behavior" size="sm" className="w-full cursor-pointer text-sm"><SelectValue>{closeBehaviors[snapshot.preferences.closeBehavior]}</SelectValue></SelectTrigger>
              <SelectContent>{Object.entries(closeBehaviors).map(([value, label]) => <SelectItem key={value} value={value} className="cursor-pointer text-xs">{label}</SelectItem>)}</SelectContent>
            </Select>
          </div>
        </div>}
        <div className="settings-row">
          <div className="settings-row-copy">
            <Label htmlFor="prevent-sleep" className="flex cursor-pointer items-center gap-2 text-sm font-medium"><Moon aria-hidden="true" className="size-4 text-muted-foreground" />Impedir repouso</Label>
            <p className="mt-1 text-xs leading-5 text-muted-foreground">Evita o repouso durante tarefas ou enquanto o Mutira estiver aberto.</p>
          </div>
          <div className="settings-row-control w-full sm:w-80">
            <Select value={snapshot.preferences.preventSleep} disabled={busy} onValueChange={value => { if (value && value in sleepModes) void save({ preventSleep: value as SystemPreferences["preventSleep"] }); }}>
              <SelectTrigger id="prevent-sleep" size="sm" className="w-full cursor-pointer text-sm"><SelectValue>{sleepModes[snapshot.preferences.preventSleep]}</SelectValue></SelectTrigger>
              <SelectContent>{Object.entries(sleepModes).map(([value, label]) => <SelectItem key={value} value={value} className="cursor-pointer text-xs">{label}</SelectItem>)}</SelectContent>
            </Select>
          </div>
        </div>
        <div className="settings-row">
          <div className="settings-row-copy">
            <Label htmlFor="system-notifications" className="flex cursor-pointer items-center gap-2 text-sm font-medium"><Bell aria-hidden="true" className="size-4 text-muted-foreground" />Notificações do sistema</Label>
            <p className="mt-1 text-xs leading-5 text-muted-foreground">Avisos sobre conclusões, perguntas pendentes e erros.</p>
          </div>
          <div className="settings-row-control gap-2">
            <Switch id="system-notifications" size="sm" checked={snapshot.preferences.notifications} disabled={busy} onCheckedChange={notifications => void save({ notifications })} className="shrink-0 cursor-pointer" />
            <Button size="sm" variant="ghost" disabled={busy || !snapshot.preferences.notifications} onClick={() => void test()} className="cursor-pointer gap-1.5 text-xs"><Send className="size-3" />Testar</Button>
          </div>
        </div>
        {snapshot.companionSupported && <div className="settings-row">
          <div className="settings-row-copy">
            <Label htmlFor="desktop-companion" className="flex cursor-pointer items-center gap-2 text-sm font-medium"><Bot aria-hidden="true" className="size-4 text-muted-foreground" />Dock na área de trabalho</Label>
            <p className="mt-1 text-xs leading-5 text-muted-foreground">Fixe bots e grupos na lateral da tela para abrir conversas, responder perguntas e acompanhar atividades com o Mutira minimizado.</p>
          </div>
          <div className="settings-row-control"><Switch id="desktop-companion" size="sm" checked={snapshot.preferences.companionEnabled} disabled={busy} onCheckedChange={companionEnabled => void save({ companionEnabled })} className="shrink-0 cursor-pointer" /></div>
        </div>}
      </Card>
      <h2 className="settings-section-title pt-3"><Languages aria-hidden="true" className="size-4" />Conversas</h2>
      <Card role="region" aria-label="Preferências das conversas" size="sm" className="settings-group">
        <div className="settings-row">
          <div className="settings-row-copy">
            <Label htmlFor="chat-send-mode" className="cursor-pointer text-sm font-medium">Envio de mensagens aos bots</Label>
            <p id="chat-send-mode-help" className="mt-1 text-xs leading-5 text-muted-foreground">
              Em fila, as mensagens aguardam a vez. No modo instantâneo, um bot ocupado recebe a mensagem no próximo ponto seguro.
            </p>
          </div>
          <div className="settings-row-control w-full sm:w-64">
            <Select value={snapshot.preferences.chatSendMode} disabled={busy} onValueChange={value => {
              if (value === "queued" || value === "instant") void save({ chatSendMode: value });
            }}>
              <SelectTrigger id="chat-send-mode" aria-describedby="chat-send-mode-help" size="sm" className="w-full cursor-pointer text-sm"><SelectValue>{chatSendModes[snapshot.preferences.chatSendMode]}</SelectValue></SelectTrigger>
              <SelectContent>{Object.entries(chatSendModes).map(([value, label]) => <SelectItem key={value} value={value} className="cursor-pointer text-xs">{label}</SelectItem>)}</SelectContent>
            </Select>
          </div>
        </div>
        <div className="settings-row">
          <div className="settings-row-copy">
            <Label htmlFor="response-language" className="cursor-pointer text-sm font-medium">Idioma das respostas</Label>
            <p className="mt-1 text-xs leading-5 text-muted-foreground">Define o idioma das respostas. A interface permanece em pt-BR.</p>
          </div>
          <div className="settings-row-control w-full sm:w-64">
            <Select value={snapshot.preferences.responseLanguage} disabled={busy} onValueChange={value => { if (value && value in responseLanguages) void save({ responseLanguage: value as SystemPreferences["responseLanguage"] }); }}>
              <SelectTrigger id="response-language" size="sm" className="w-full cursor-pointer text-sm"><SelectValue>{responseLanguages[snapshot.preferences.responseLanguage]}</SelectValue></SelectTrigger>
              <SelectContent>{Object.entries(responseLanguages).map(([value, label]) => <SelectItem key={value} value={value} className="cursor-pointer text-xs">{label}</SelectItem>)}</SelectContent>
            </Select>
          </div>
        </div>
        <div className="settings-row">
          <div className="settings-row-copy">
            <Label htmlFor="ask-user-timeout" className="flex cursor-pointer items-center gap-2 text-sm font-medium"><TimerReset aria-hidden="true" className="size-4 text-muted-foreground" />Resposta automática</Label>
            <p className="mt-1 text-xs leading-5 text-muted-foreground">Aplica a opção recomendada quando uma pergunta ficar sem resposta.</p>
          </div>
          <div className="settings-row-control relative w-36">
            <Input id="ask-user-timeout" aria-label="Tempo para resposta recomendada" type="number" min={1} max={3600} step={1} inputMode="numeric" value={timeoutDraft} disabled={busy} onChange={event => setTimeoutDraft(event.target.value)} onBlur={commitQuestionTimeout} onKeyDown={event => { if (event.key === "Enter") event.currentTarget.blur(); }} className="h-7 pr-16 font-mono text-xs tabular-nums" />
            <span aria-hidden="true" className="pointer-events-none absolute inset-y-0 right-3 flex items-center text-[10px] text-muted-foreground">segundos</span>
          </div>
        </div>
      </Card>
      <h2 className="settings-section-title pt-3"><MessageSquareText aria-hidden="true" className="size-4" />Editor</h2>
      <Card role="region" aria-label="Preferências do editor" size="sm" className="settings-group">
        <div id="settings-prompt-refinement" tabIndex={-1} className="settings-row">
          <div className="settings-row-copy">
            <p className="flex items-center gap-2 text-sm font-medium"><Sparkles aria-hidden="true" className="size-4 text-muted-foreground" />Refinar prompt</p>
            <p className="mt-1 text-xs leading-5 text-muted-foreground">Escolha o modelo e o nível de raciocínio usados para refinar seus rascunhos com CO-STAR, sem alterar o modelo do chat.</p>
            {refinementProblem && <p role="alert" className="mt-1 text-xs text-destructive">{refinementProblem}</p>}
          </div>
          <div className="settings-row-control min-w-0 flex-wrap gap-2">
            <ModelPicker modelGroups={accountGroups(accounts)} selection={executionSelection(snapshot.preferences.promptRefinementModel)} disabled={busy} invalid={Boolean(refinementProblem)} ariaLabel="Modelo para refinar prompts" showProviderIdentity clearLabel="Não configurado" onClear={() => void save({ promptRefinementModel: null })} onSelect={selection => void save({ promptRefinementModel: executionChoice(selection) })} />
          </div>
        </div>
        <div className="settings-row">
          <div className="settings-row-copy"><Label htmlFor="message-predictions" className="cursor-pointer text-sm font-medium">Mostrar previsões</Label><p className="mt-1 text-xs leading-5 text-muted-foreground">Prever sua próxima mensagem com base na conversa.</p></div>
          <div className="settings-row-control"><Switch id="message-predictions" size="sm" checked={snapshot.preferences.messagePredictionsEnabled} disabled={busy} onCheckedChange={messagePredictionsEnabled => void save({ messagePredictionsEnabled })} className="cursor-pointer" /></div>
        </div>
        {snapshot.preferences.messagePredictionsEnabled && <div className="settings-row">
          <div className="settings-row-copy"><p className="text-sm font-medium">Modelo para previsões</p><p className="mt-1 text-xs leading-5 text-muted-foreground">Automático segue o modelo da conversa. Para Claude Code, selecione um provedor conectado.</p>{predictionProblem && <p role="alert" className="mt-1 text-xs text-destructive">{predictionProblem}</p>}</div>
          <div className="settings-row-control min-w-0 flex-wrap gap-2"><ModelPicker modelGroups={accountGroups(accounts)} selection={executionSelection(snapshot.preferences.messagePredictionModel)} disabled={busy} invalid={Boolean(predictionProblem)} ariaLabel="Modelo para previsão de mensagens" showProviderIdentity clearLabel="Automático" onClear={() => void save({ messagePredictionModel: null })} onSelect={selection => void save({ messagePredictionModel: executionChoice(selection) })} /></div>
        </div>}
      </Card>
      {problem && <p role="alert" className="text-xs text-destructive">{problem}</p>}
    </>}
  </section>;
}
