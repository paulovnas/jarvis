import { useId, useState, type FormEvent, type ReactNode } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { toast } from "sonner";
import { Check } from "lucide-react";
import { executionChoice, executionSelection, selectModelChoice } from "@/core/executors";
import { ExecutorModelPicker } from "@/components/chat/ExecutorModelPicker";
import type { ProviderModelGroup } from "@/components/chat/ModelPicker";
import { SecondaryModelPicker } from "@/components/settings/SecondaryModelPicker";
import { Button } from "@/components/ui/button";
import { AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle } from "@/components/ui/alert-dialog";
import { Checkbox } from "@/components/ui/checkbox";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/TextInput";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Textarea } from "@/components/ui/textarea";
import { BotAvatar, type BotMotion } from "./BotAvatar";
import { defaultAppearance, type BotAppearance, type BotDraft, type BotItem, type GroupDraft, type GroupItem, type SectionItem } from "./types";

type DialogProps = { pending?: boolean; error?: string | null; onClose: () => void; onDelete?: () => void };
function EditorDialog({ title, description, children, pending, error, onClose, onSubmit, onDelete }: DialogProps & { title: string; description: string; children: ReactNode; onSubmit: () => void }) {
  function submit(event: FormEvent) { event.preventDefault(); onSubmit(); }
  return <Dialog open onOpenChange={open => { if (!open && !pending) onClose(); }}><DialogContent showCloseButton={false} className="dark scheme-dark flex max-h-[90vh] flex-col overflow-hidden p-0 sm:max-w-xl"><form onSubmit={submit} className="flex min-h-0 flex-col">
    <DialogHeader className="shrink-0 px-5 pt-5 pb-3"><DialogTitle>{title}</DialogTitle><DialogDescription>{description}</DialogDescription></DialogHeader>
    <div className="min-h-0 space-y-4 overflow-y-auto px-5 pt-1 pb-4">{children}{error && <p role="alert" className="text-sm text-destructive">{error}</p>}</div>
    <DialogFooter className="m-0 shrink-0 border-t border-border px-5 py-3">{onDelete && <DeleteConfirmation onDelete={onDelete} pending={pending} />}<Button type="button" variant="outline" disabled={pending} className="cursor-pointer" onClick={onClose}>Cancelar</Button><Button type="submit" disabled={pending} className="cursor-pointer">{pending ? "Salvando…" : "Salvar"}</Button></DialogFooter>
  </form></DialogContent></Dialog>;
}
function DeleteConfirmation({ onDelete, pending }: { onDelete: () => void; pending?: boolean }) {
  const [open, setOpen] = useState(false);
  return <AlertDialog open={open} onOpenChange={setOpen}><Button type="button" variant="destructive" disabled={pending} className="cursor-pointer mr-auto" onClick={() => setOpen(true)}>Excluir</Button><AlertDialogContent className="dark"><AlertDialogHeader><AlertDialogTitle>Confirmar exclusão?</AlertDialogTitle><AlertDialogDescription>Esta ação não pode ser desfeita.</AlertDialogDescription></AlertDialogHeader><AlertDialogFooter><AlertDialogCancel className="cursor-pointer">Cancelar</AlertDialogCancel><AlertDialogAction className="cursor-pointer" onClick={onDelete}>Excluir</AlertDialogAction></AlertDialogFooter></AlertDialogContent></AlertDialog>;
}
function Choice({ label, value, options, onChange }: { label: string; value: string; options: { value: string; label: string }[]; onChange: (value: string) => void }) {
  return <div className="space-y-1.5"><Label>{label}</Label><Select value={value} items={options} onValueChange={value => { if (value !== null) onChange(value); }}><SelectTrigger aria-label={label} className="w-full cursor-pointer"><SelectValue /></SelectTrigger><SelectContent className="dark">{options.map(option => <SelectItem key={option.value} value={option.value} className="cursor-pointer">{option.label}</SelectItem>)}</SelectContent></Select></div>;
}
const shapeOptions: { value: BotAppearance["shape"]; label: string }[] = [
  { value: "round", label: "Redonda" }, { value: "square", label: "Quadrada" }, { value: "diamond", label: "Losango" },
  { value: "triangle", label: "Triângulo" }, { value: "hexagon", label: "Hexágono" }, { value: "star", label: "Estrela" },
  { value: "moon", label: "Lua crescente" }, { value: "cloud", label: "Nuvem" }, { value: "drop", label: "Gota" },
  { value: "flame", label: "Chama" }, { value: "pebble", label: "Seixo" }, { value: "seed", label: "Semente" },
  { value: "petal", label: "Flor" }, { value: "comet", label: "Cometa" },
];
const colorOptions = [{ value: "blue", label: "Azul" }, { value: "green", label: "Verde" }, { value: "cyan", label: "Ciano" }, { value: "yellow", label: "Amarelo" }, { value: "purple", label: "Roxo" }, { value: "red", label: "Vermelho" }, { value: "neutral", label: "Neutro" }] as const;
const eyeOptions: { value: BotAppearance["eyes"]; label: string }[] = [
  { value: "round", label: "Redondos" }, { value: "wide", label: "Ovais" }, { value: "sleepy", label: "Suaves" },
  { value: "smiling", label: "Sorridentes" }, { value: "focused", label: "Atentos" },
];
const motions: { value: BotMotion; label: string }[] = [{ value: "idle", label: "Em repouso" }, { value: "thinking", label: "Pensando" }, { value: "replying", label: "Respondendo" }, { value: "celebrating", label: "Celebrando" }];
function BotAppearancePicker({ id, draft, change, customColor, setCustomColor, validation, setValidation, changeCustomColor }: { id: string; draft: BotDraft; change: (patch: Partial<BotDraft>) => void; customColor: string; setCustomColor: (value: string) => void; validation: string; setValidation: (value: string) => void; changeCustomColor: (value: string) => void }) {
  return <>
    <fieldset className="space-y-2">
      <legend className="mb-2 text-sm font-medium">Forma</legend>
      <div className="grid grid-cols-[repeat(auto-fit,minmax(46px,1fr))] gap-1">{shapeOptions.map(option => {
        const selected = draft.appearance.shape === option.value;
        return <Button key={option.value} type="button" variant="outline" aria-label={option.label} aria-pressed={selected}
          className={`relative aspect-square h-auto w-full max-w-16 min-w-0 cursor-pointer justify-self-center rounded-full border-2 p-2 transition-transform hover:scale-105 motion-reduce:transition-none motion-reduce:hover:scale-100 ${selected ? "border-ring bg-accent dark:border-ring dark:bg-accent" : "border-transparent bg-transparent shadow-none hover:bg-accent dark:border-transparent dark:bg-transparent dark:hover:bg-accent"}`}
          onClick={() => change({ appearance: { ...draft.appearance, shape: option.value } })}>
          <BotAvatar appearance={{ ...draft.appearance, shape: option.value }} />
        </Button>;
      })}</div>
    </fieldset>
    <fieldset className="space-y-2"><legend className="mb-2 text-sm font-medium">Cor</legend><div className="flex flex-wrap gap-2">{colorOptions.map(option => <Button key={option.value} type="button" variant="outline" size="icon" title={option.label} aria-label={option.label} aria-pressed={draft.appearance.color === option.value} className="size-9 cursor-pointer rounded-full border-border p-1 aria-pressed:border-primary" onClick={() => { setCustomColor(""); setValidation(""); change({ appearance: { ...draft.appearance, color: option.value } }); }}><span className="flex size-full items-center justify-center rounded-full text-background" style={{ backgroundColor: `var(--bot-color-${option.value})` }}>{draft.appearance.color === option.value && <Check className="size-4" />}</span></Button>)}</div></fieldset>
    <fieldset className="space-y-2">
      <legend className="mb-2 text-sm font-medium">Olhos</legend>
      <div className="grid grid-cols-[repeat(auto-fit,minmax(96px,1fr))] gap-1.5">{eyeOptions.map(option => {
        const selected = draft.appearance.eyes === option.value;
        return <Button key={option.value} type="button" variant="outline" aria-pressed={selected}
          className={`h-11 min-w-0 cursor-pointer gap-2 rounded-full ${selected ? "border-ring bg-accent dark:border-ring dark:bg-accent" : "border-transparent bg-transparent shadow-none hover:bg-accent dark:border-transparent dark:bg-transparent dark:hover:bg-accent"}`}
          onClick={() => change({ appearance: { ...draft.appearance, eyes: option.value } })}>
          <BotAvatar size="small" appearance={{ ...draft.appearance, eyes: option.value }} />
          <span className="truncate text-xs">{option.label}</span>
        </Button>;
      })}</div>
    </fieldset>
    <div className="space-y-1.5">
      <Label htmlFor={`${id}-color`}>Cor personalizada</Label>
      <div className="flex items-center gap-2">
        <Input type="color" aria-label="Seletor de cor personalizada" className="w-11 shrink-0 cursor-pointer px-1.5" value={/^#[\da-f]{6}$/i.test(draft.appearance.color) ? draft.appearance.color : "#69b0ff"} onChange={event => changeCustomColor(event.target.value)} />
        <Input id={`${id}-color`} value={customColor} placeholder="#69b0ff" maxLength={7} aria-invalid={validation.startsWith("Informe uma cor")} onChange={event => changeCustomColor(event.target.value)} />
      </div>
      {validation.startsWith("Informe uma cor") && <p role="alert" className="text-sm text-destructive">{validation}</p>}
    </div>
  </>;
}
type BotProfileProps = DialogProps & { bot?: BotItem; modelGroups: ProviderModelGroup[]; initialSectionId?: string | null; onSave: (draft: BotDraft) => void };
export function BotDialog(props: BotProfileProps) {
  return <Dialog open onOpenChange={open => { if (!open && !props.pending) props.onClose(); }}><DialogContent showCloseButton={false} className="dark scheme-dark flex max-h-[90vh] flex-col overflow-hidden p-0 sm:max-w-xl"><DialogHeader className="shrink-0 px-5 pt-5 pb-3"><DialogTitle>{props.bot ? "Editar bot" : "Novo bot"}</DialogTitle><DialogDescription>Defina a identidade e as instruções deste bot.</DialogDescription></DialogHeader><BotProfileForm {...props} /></DialogContent></Dialog>;
}
export function BotProfileForm({ bot, modelGroups, initialSectionId = null, onSave, pending, error, onClose, onDelete }: BotProfileProps) {
  const id = useId();
  const [draft, setDraft] = useState<BotDraft & { soul: string; memory: string }>(() => bot ? { name: bot.name, description: bot.description, instructions: bot.instructions, soul: bot.soul, memory: bot.memory, model: bot.model, appearance: bot.appearance, sectionId: bot.sectionId } : { name: "", description: "", instructions: "", soul: "", memory: "", model: null, appearance: defaultAppearance, sectionId: initialSectionId });
  const [originalDocuments] = useState(() => ({ soul: draft.soul, memory: draft.memory }));
  const [modelEdited, setModelEdited] = useState(false);
  const [validation, setValidation] = useState("");
  const [customColor, setCustomColor] = useState(() => /^#[\da-f]{6}$/i.test(draft.appearance.color) ? draft.appearance.color : "");
  const [preview, setPreview] = useState<{ motion: BotMotion; serial: number }>({ motion: "idle", serial: 0 });
  const change = (patch: Partial<BotDraft>) => setDraft(current => ({ ...current, ...patch }));
  const changeCustomColor = (color: string) => {
    setCustomColor(color);
    if (/^#[\da-f]{6}$/i.test(color)) {
      change({ appearance: { ...draft.appearance, color } });
      setValidation("");
    }
  };
  const model = modelEdited ? draft.model : bot?.model ?? null;
  const changeModel = (model: BotDraft["model"]) => { setModelEdited(true); change({ model }); };
  const selection = executionSelection(model);
  return <form className="flex min-h-0 flex-col" onSubmit={event => { event.preventDefault(); if (!draft.name.trim()) { setValidation("Informe o nome do bot."); return; } if (customColor && !/^#[\da-f]{6}$/i.test(customColor)) { setValidation("Informe uma cor hexadecimal válida, como #69b0ff."); return; } setValidation(""); const { soul, memory, ...rest } = draft; onSave({ ...rest, model, name: draft.name.trim(), ...(soul !== originalDocuments.soul ? { soul } : {}), ...(memory !== originalDocuments.memory ? { memory } : {}) }); }}>
    <div className="min-h-0 space-y-4 overflow-y-auto px-5 pt-1 pb-4"><div className="space-y-2 rounded-xl bg-secondary p-3">
      <div className="flex items-center gap-3 [&_.bot-avatar]:size-16"><BotAvatar key={preview.serial} appearance={draft.appearance} size="large" motion={preview.motion} /><div className="min-w-0"><p className="break-words font-medium">{draft.name || "Novo bot"}</p><p className="text-xs text-muted-foreground">Prévia da aparência</p></div></div>
      <div role="group" aria-label="Testar movimento" className="flex flex-wrap gap-1">{motions.map(item => <Button key={item.value} type="button" variant={preview.motion === item.value ? "secondary" : "ghost"} size="sm" aria-pressed={preview.motion === item.value} className="h-7 cursor-pointer px-2 text-xs" onClick={() => setPreview(current => ({ motion: item.value, serial: current.serial + 1 }))}>{item.label}</Button>)}</div>
    </div>
    <div className="space-y-1.5"><Label htmlFor={`${id}-name`}>Nome</Label><Input id={`${id}-name`} value={draft.name} maxLength={120} onChange={event => change({ name: event.target.value })} />{validation.startsWith("Informe o nome") && <p role="alert" className="text-sm text-destructive">{validation}</p>}</div>
    <BotAppearancePicker id={id} draft={draft} change={change} customColor={customColor} setCustomColor={setCustomColor} validation={validation} setValidation={setValidation} changeCustomColor={changeCustomColor} />
    <div className="space-y-1.5">
      <Label>Modelo e raciocínio</Label>
      <div className="flex min-w-0 items-center gap-1">
        <ExecutorModelPicker modelGroups={modelGroups} selection={selection} ariaLabel="Selecionar modelo do bot" side="bottom" showProviderIdentity allowModelDefault allowFastMode disabled={pending}
          triggerClassName="h-9 min-w-0 flex-1 justify-between gap-2 border border-border bg-card px-3 text-xs"
          clearLabel="Padrão do Jarvis" onClear={() => changeModel(null)} onSelect={next => changeModel(selectModelChoice(model, executionChoice(next), "primary"))} />
      </div>
      <SecondaryModelPicker choice={model} modelGroups={modelGroups} disabled={!!pending} ariaLabel="Selecionar modelo reserva do bot"
        label="Modelo reserva" description="Assume se o principal ficar indisponível. Na próxima execução, o bot tenta o principal de novo." onChange={changeModel} />
    </div>
    {([{ key: "description", label: "Descrição" }, { key: "instructions", label: "Instruções do proprietário" }, { key: "soul", label: "Alma" }, { key: "memory", label: "Memória" }] as const).map(({ key, label }) => <div key={key} className="space-y-1.5"><Label htmlFor={`${id}-${key}`}>{label}</Label><Textarea id={`${id}-${key}`} value={draft[key]} onChange={event => change({ [key]: event.target.value })} rows={key === "description" ? 2 : 3} /></div>)}
    {error && <p role="alert" className="text-sm text-destructive">{error}</p>}</div>
    <div className="flex shrink-0 items-center justify-end gap-2 border-t border-border px-5 py-3">{onDelete && <DeleteConfirmation onDelete={onDelete} pending={pending} />}<Button type="button" variant="outline" disabled={pending} className="cursor-pointer" onClick={onClose}>Cancelar</Button><Button type="submit" disabled={pending} className="cursor-pointer">{pending ? "Salvando…" : "Salvar"}</Button></div>
  </form>;
}
export function GroupDialog({ group, bots, onSave, ...dialog }: DialogProps & { group?: GroupItem; bots: BotItem[]; onSave: (draft: GroupDraft) => void }) {
  const id = useId();
  const [draft, setDraft] = useState<GroupDraft>(() => { const main = bots.find(bot => bot.isDefault); return group ? { name: group.name, adminBotId: group.adminBotId, memberBotIds: group.memberBotIds } : { name: "", adminBotId: main?.id ?? "", memberBotIds: main ? [main.id] : [] }; });
  const [validation, setValidation] = useState("");
  const [selectingFolder, setSelectingFolder] = useState(false);
  const members = bots.filter(bot => draft.memberBotIds.includes(bot.id));
  const chooseFolder = async () => {
    setSelectingFolder(true);
    try {
      const path = await open({ directory: true, multiple: false, defaultPath: draft.path, title: "Selecionar pasta do grupo" });
      if (typeof path === "string") setDraft(current => ({ ...current, path }));
    } catch {
      toast.error("Não foi possível selecionar a pasta.");
    } finally {
      setSelectingFolder(false);
    }
  };
  return <EditorDialog {...dialog} title={group ? "Editar grupo" : "Novo grupo"} description="Escolha os bots que participam da conversa e quem coordena o grupo." onSubmit={() => { if (!draft.name.trim() || !draft.memberBotIds.length || !draft.memberBotIds.includes(draft.adminBotId)) { setValidation("Informe um nome, selecione participantes e escolha um administrador entre eles."); return; } const { path, ...rest } = draft; setValidation(""); onSave({ ...rest, name: draft.name.trim(), ...(path?.trim() ? { path: path.trim() } : {}) }); }}>
    <div className="space-y-1.5"><Label htmlFor={`${id}-name`}>Nome</Label><Input id={`${id}-name`} value={draft.name} maxLength={120} onChange={event => setDraft(current => ({ ...current, name: event.target.value }))} /></div>
    {!group && <div className="space-y-1.5">
      <Label htmlFor={`${id}-path`}>Pasta do grupo (opcional)</Label>
      <div className="flex items-center gap-2">
        <Input id={`${id}-path`} value={draft.path ?? ""} placeholder="Criar uma pasta gerenciada pelo Jarvis" onChange={event => setDraft(current => ({ ...current, path: event.target.value }))} />
        <Button type="button" variant="outline" aria-label="Selecionar pasta do grupo" className="shrink-0 cursor-pointer" disabled={selectingFolder || dialog.pending} onClick={() => void chooseFolder()}>Selecionar…</Button>
      </div>
    </div>}
    <fieldset className="space-y-2"><legend className="mb-2 text-sm font-medium">Participantes</legend>{bots.map(bot => <label key={bot.id} className="flex cursor-pointer items-center gap-2 rounded-lg bg-secondary p-2"><Checkbox className="cursor-pointer" disabled={!group && bot.isDefault} checked={draft.memberBotIds.includes(bot.id)} onCheckedChange={checked => setDraft(current => { const memberBotIds = checked ? [...current.memberBotIds, bot.id] : current.memberBotIds.filter(member => member !== bot.id); return { ...current, memberBotIds, adminBotId: memberBotIds.includes(current.adminBotId) ? current.adminBotId : memberBotIds[0] ?? "" }; })} /><BotAvatar appearance={bot.appearance} /><span className="text-sm">{bot.name}</span></label>)}</fieldset>
    {members.length > 0 && <Choice label="Administrador" value={draft.adminBotId} options={members.map(bot => ({ value: bot.id, label: bot.name }))} onChange={adminBotId => setDraft(current => ({ ...current, adminBotId }))} />}
    {validation && <p role="alert" className="text-sm text-destructive">{validation}</p>}
  </EditorDialog>;
}
export function SectionDialog({ section, onSave, ...dialog }: DialogProps & { section?: SectionItem; onSave: (name: string) => void }) {
  const id = useId(); const [name, setName] = useState(section?.name ?? ""); const [validation, setValidation] = useState("");
  return <EditorDialog {...dialog} title={section ? "Editar seção" : "Nova seção"} description="Organize bots e grupos na barra lateral." onSubmit={() => { if (!name.trim()) { setValidation("Informe o nome da seção."); return; } onSave(name.trim()); }}><div className="space-y-1.5"><Label htmlFor={id}>Nome</Label><Input id={id} value={name} maxLength={120} onChange={event => setName(event.target.value)} />{validation && <p role="alert" className="text-sm text-destructive">{validation}</p>}</div></EditorDialog>;
}
