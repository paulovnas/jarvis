import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { ArrowUp, Check, CircleHelp, ExternalLink, GripHorizontal, MessageCircle, Plus, Square, Users, X } from "lucide-react";
import { toast } from "sonner";
import { z } from "zod";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import { Textarea } from "@/components/ui/textarea";
import { Toaster } from "@/components/ui/sonner";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { BotAvatar } from "@/components/bots/BotAvatar";
import { BotPresence } from "@/components/bots/BotPresence";
import type { BotIdentity } from "@/components/bots/types";
import { Transcript } from "@/components/chat/Transcript";
import { botTargetSchema, companionRosterSchema, type BotTarget } from "@/core/bots";
import { companionGeometrySchema, companionSnapshotSchema, type CompanionGeometry, type CompanionItem } from "@/core/companion";
import { libraryError } from "@/core/library";
import type { QuestionDraft } from "@/core/questions";
import { useAgentActivity } from "@/hooks/use-agent-activity";
import { useBotMotions } from "@/hooks/use-bot-motions";
import { useChat } from "@/hooks/use-chat";
import { useWorkflow } from "@/hooks/use-workflow";
import { cn } from "@/lib/utils";

const positionMax = 10_000;
const preferencesSchema = z.object({ side: z.enum(["left", "right"]), targets: z.array(botTargetSchema), verticalPosition: z.number().int().min(0).max(positionMax).default(positionMax / 2) });
const reactionNotice = z.object({ conversationId: z.string(), emoji: z.string() });
const replyNotice = z.object({ conversationId: z.string(), revision: z.number().int().nonnegative() });
type Preferences = z.infer<typeof preferencesSchema>;
type Roster = z.infer<typeof companionRosterSchema>;
type Entry = { target: BotTarget; name: string; conversationId: string | null; bots: BotIdentity[]; speaker: BotIdentity | undefined };
type Pane = { kind: "roster" } | { kind: "chat"; target: BotTarget; conversationId: string };
const emptyRoster: Roster = { bots: [], groups: [] };
const key = ({ kind, id }: BotTarget) => `${kind}:${id}`;
const sameTarget = (a: BotTarget, b: BotTarget) => key(a) === key(b);

function entriesFor({ bots, groups }: Roster): Entry[] {
  const byId = new Map(bots.map(bot => [bot.id, bot]));
  return [
    ...bots.map(bot => ({ target: { kind: "bot" as const, id: bot.id }, name: bot.name, conversationId: bot.conversationId, bots: [bot], speaker: bot })),
    ...groups.map(group => ({
      target: { kind: "group" as const, id: group.id }, name: group.name, conversationId: group.conversationId,
      bots: group.memberBotIds.flatMap(id => byId.get(id) ?? []), speaker: byId.get(group.adminBotId),
    })),
  ];
}

function EntryAvatar({ entry, active = false }: { entry: Entry; active?: boolean }) {
  return <span aria-hidden="true" className="flex shrink-0 items-center -space-x-2">
    {entry.bots.length > 0 ? entry.bots.slice(0, 3).map(bot => <BotAvatar key={bot.id} appearance={bot.appearance} size={entry.target.kind === "group" ? "small" : "normal"} motion={active ? "thinking" : "idle"} />)
      : <Users className="size-5 text-muted-foreground" />}
  </span>;
}

function DockHeader({ title, entry, onClose, actions }: { title: string; entry?: Entry; onClose: () => void; actions?: ReactNode }) {
  return <header className="flex min-w-0 shrink-0 items-center gap-2 border-b border-border/80 px-3 py-2">
    {entry && <EntryAvatar entry={entry} />}
    <h2 className="min-w-0 flex-1 truncate text-sm font-semibold" title={title}>{title}</h2>
    {actions}
    <Button type="button" variant="ghost" size="icon-sm" aria-label="Recolher painel do dock" onClick={onClose} className="cursor-pointer"><X aria-hidden="true" /></Button>
  </header>;
}

function DockRoster({ entries, prefs, onChange, onClose }: { entries: Entry[]; prefs: Preferences; onChange: (prefs: Preferences) => Promise<void>; onClose: () => void }) {
  const [search, setSearch] = useState("");
  const [saving, setSaving] = useState(false);
  const toggle = async (next: Preferences) => { setSaving(true); try { await onChange(next); } finally { setSaving(false); } };
  const filtered = entries.filter(entry => entry.name.toLocaleLowerCase().includes(search.trim().toLocaleLowerCase()));
  return <>
    <DockHeader title="Atalhos do dock" onClose={onClose} />
    <div className="shrink-0 space-y-3 border-b border-border/80 p-3">
      <div className="flex items-center justify-between gap-2 text-xs">
        <span className="text-muted-foreground">Lado da tela</span>
        <ToggleGroup aria-label="Lado da tela" value={[prefs.side]} onValueChange={values => {
          const side = values[0];
          if (side === "left" || side === "right") void toggle({ ...prefs, side });
        }} variant="outline" size="sm" disabled={saving}>
          <ToggleGroupItem value="left" className="cursor-pointer px-2 text-xs">Esquerda</ToggleGroupItem>
          <ToggleGroupItem value="right" className="cursor-pointer px-2 text-xs">Direita</ToggleGroupItem>
        </ToggleGroup>
      </div>
      <Input aria-label="Buscar bots e grupos" placeholder="Buscar bots e grupos" type="search" value={search} onChange={event => setSearch(event.currentTarget.value)} />
    </div>
    <ScrollArea className="min-h-0 flex-1">
      <ul aria-label="Atalhos disponíveis" className="space-y-1 p-2">
        {filtered.map(entry => {
          const added = prefs.targets.some(target => sameTarget(target, entry.target));
          return <li key={key(entry.target)}><Button type="button" variant="ghost" disabled={saving} aria-label={`${entry.name}, ${entry.target.kind === "bot" ? "bot" : "grupo"}`} aria-pressed={added}
            className="h-11 w-full min-w-0 cursor-pointer justify-start gap-2 rounded-lg px-2 aria-pressed:bg-sidebar-accent"
            onClick={() => void toggle({ ...prefs, targets: added ? prefs.targets.filter(target => !sameTarget(target, entry.target)) : [...prefs.targets, entry.target] })}>
            <EntryAvatar entry={entry} />
            <span className="min-w-0 flex-1 truncate text-left text-xs">{entry.name}</span>
            {added ? <Check aria-hidden="true" className="text-onedark-green" /> : <Plus aria-hidden="true" className="text-muted-foreground" />}
          </Button></li>;
        })}
      </ul>
      {!filtered.length && <p className="px-3 pb-3 text-xs text-muted-foreground">{entries.length ? "Nenhum bot ou grupo encontrado." : "Seus bots e grupos aparecerão aqui."}</p>}
    </ScrollArea>
  </>;
}

function DockConversation({ entry, conversationId, roster, onClose, drafts, questionDrafts, onRead }: { entry: Entry; conversationId: string; roster: Roster; onClose: () => void; drafts: Map<string, string>; questionDrafts: Map<string, QuestionDraft>; onRead: (conversationId: string, revision: number) => void }) {
  const chat = useChat(conversationId);
  const workflow = useWorkflow(conversationId);
  const motions = useBotMotions(conversationId, chat.snapshot, chat.pendingTurn, workflow.data);
  const [draft, setDraft] = useState(() => drafts.get(conversationId) ?? "");
  const [latestVisible, setLatestVisible] = useState(false);
  const input = useRef<HTMLTextAreaElement>(null);
  const [error, setError] = useState("");
  const busy = Boolean(chat.pending || chat.snapshot?.activeTurnId);
  const needsReview = Boolean(chat.snapshot?.pendingApproval || chat.snapshot?.pendingAuthoring || workflow.data?.agents.some(agent => agent.pendingApproval || agent.pendingAuthoring));
  const update = (next: string) => { drafts.set(conversationId, next); setDraft(next); };
  const revision = chat.snapshot?.revision;
  const onLatestVisibility = useCallback((id: string, visible: boolean) => {
    if (id === conversationId) setLatestVisible(visible);
  }, [conversationId]);
  useEffect(() => {
    if (latestVisible && revision !== undefined) onRead(conversationId, revision);
  }, [conversationId, latestVisible, onRead, revision]);
  useEffect(() => {
    let active = true;
    void invoke("companion_set_interacting", { active: true }).then(() => {
      if (active) input.current?.focus();
    }).catch(() => {});
    return () => { active = false; };
  }, []);
  const send = async () => {
    const content = draft.trim();
    if (!content || chat.pending || !chat.snapshot || !entry.speaker) return;
    const accepted = await chat.send(content, { account: "", model: "", reasoning: null, mode: "build", workflow: "standard", approvalMode: "yolo" });
    if (accepted && drafts.get(conversationId)?.trim() === content) update("");
  };
  const openMain = async () => {
    try { await invoke("companion_open_conversation", { conversationId }); onClose(); }
    catch (cause) { setError(libraryError(cause, "Não foi possível abrir a conversa no Jarvis.")); }
  };

  return <>
    <DockHeader title={entry.name} entry={entry} onClose={onClose} actions={
      <Button type="button" variant="ghost" size="icon-sm" aria-label="Abrir conversa no Jarvis" className="cursor-pointer" onClick={() => void openMain()}><ExternalLink aria-hidden="true" /></Button>
    } />
    {error && <p role="alert" className="px-3 pt-2 text-xs text-destructive">{error}</p>}
    {chat.snapshot && entry.speaker ? (
      chat.snapshot.turns.length || chat.pendingTurn ? <Transcript snapshot={chat.snapshot} chat={chat} bots={roster.bots} botMotions={motions} questionDrafts={questionDrafts} onLatestVisibility={onLatestVisibility}
        compact={{ fallback: entry.speaker, adminId: entry.target.kind === "group" ? entry.speaker.id : undefined, workers: workflow.data?.agents, awaitingUser: Boolean(chat.snapshot.pendingQuestion || chat.snapshot.pendingApproval || chat.snapshot.pendingAuthoring) }} />
        : <div className="grid min-h-0 flex-1 place-items-center px-6 text-center text-xs text-muted-foreground">Envie uma mensagem a {entry.name}.</div>
    ) : chat.error ? <div className="min-h-0 flex-1 space-y-2 p-3"><p role="alert" className="text-xs text-destructive">{chat.error}</p><Button size="sm" variant="outline" onClick={chat.retry} className="cursor-pointer">Tentar novamente</Button></div>
      : <div role="status" aria-label="Carregando conversa" className="min-h-0 flex-1 space-y-3 p-3"><Skeleton className="h-9 w-3/4" /><Skeleton className="ml-auto h-9 w-2/3" /></div>}
    {needsReview && <Button type="button" variant="outline" size="sm" onClick={() => void openMain()} className="mx-2 mb-2 h-7 cursor-pointer gap-1.5 text-xs"><ExternalLink aria-hidden="true" />Abrir revisão no Jarvis</Button>}
    <form className="flex min-w-0 shrink-0 items-end gap-1.5 border-t border-border/80 p-2"
      onSubmit={event => { event.preventDefault(); void send(); }}>
      <Textarea ref={input} rows={1} placeholder={`Mensagem para ${entry.name}`} aria-label={`Mensagem para ${entry.name}`}
        className="max-h-24 min-h-9 min-w-0 resize-none bg-background text-xs" value={draft} onChange={event => update(event.currentTarget.value)}
        onPointerDown={() => void invoke("companion_set_interacting", { active: true }).catch(() => {})}
        onKeyDown={event => { if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) { event.preventDefault(); void send(); } }} />
      {busy && <Button type="button" variant="ghost" size="icon-sm" aria-label="Parar execução" className="mb-0.5 shrink-0 cursor-pointer text-destructive" disabled={!chat.snapshot?.activeTurnId} onClick={() => void chat.stop()}><Square aria-hidden="true" /></Button>}
      <Button type="submit" size="icon-sm" aria-label="Enviar mensagem" disabled={!draft.trim() || chat.pending || !chat.snapshot || !entry.speaker} className="mb-0.5 shrink-0 cursor-pointer rounded-full"><ArrowUp aria-hidden="true" /></Button>
    </form>
  </>;
}

export function Companion() {
  const [geometry, setGeometry] = useState<CompanionGeometry>();
  const [prefs, setPrefs] = useState<Preferences>();
  const [roster, setRoster] = useState<Roster>(emptyRoster);
  const [items, setItems] = useState<CompanionItem[]>([]);
  const [pane, setPane] = useState<Pane | null>(null);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(false);
  const [badges, setBadges] = useState<Record<string, string>>({});
  const [replies, setReplies] = useState(() => new Map<string, number>());
  const readRevisions = useRef(new Map<string, number>());
  const [drafts] = useState(() => new Map<string, string>());
  const [questionDrafts] = useState(() => new Map<string, QuestionDraft>());
  const running = useAgentActivity();
  const route = useRef(0);
  const opening = useRef(false);

  const resize = useCallback(async (expanded: boolean) => {
    const screen = companionGeometrySchema.parse(await invoke("set_companion_expanded", { expanded }));
    setGeometry(screen);
    return screen;
  }, []);
  const close = useCallback(() => {
    route.current += 1;
    setPane(null);
    void resize(false).catch(() => {});
  }, [resize]);
  const readReply = useCallback((id: string, revision: number) => {
    readRevisions.current.set(id, Math.max(revision, readRevisions.current.get(id) ?? -1));
    setReplies(current => {
      const notice = current.get(id);
      if (notice === undefined || notice > revision) return current;
      const next = new Map(current);
      next.delete(id);
      return next;
    });
  }, []);

  useEffect(() => {
    let mounted = true;
    let rosterRevision = 0;
    let activityRevision = 0;
    const timers = new Map<string, ReturnType<typeof setTimeout>>();
    const getRoster = async () => {
      const serial = ++rosterRevision;
      try {
        const next = companionRosterSchema.parse(await invoke("get_companion_roster"));
        if (mounted && serial === rosterRevision) setRoster(next);
      } catch { if (mounted && serial === rosterRevision) setError("Não foi possível carregar os atalhos."); }
    };
    const getActivity = async () => {
      const serial = ++activityRevision;
      try {
        const next = companionSnapshotSchema.parse(await invoke("get_companion_snapshot"));
        if (mounted && serial === activityRevision) setItems(next.items);
      } catch { /* Live chat events still provide the running state. */ }
    };
    const listeners = [
      listen<unknown>("companion:geometry", ({ payload }) => {
        const screen = companionGeometrySchema.safeParse(payload);
        if (mounted && screen.success) setGeometry(screen.data);
      }),
      listen<unknown>("companion:dock-changed", ({ payload }) => {
        const saved = preferencesSchema.safeParse(payload);
        if (mounted && saved.success) setPrefs(saved.data);
      }),
      listen<unknown>("companion:dock-position-error", ({ payload }) => {
        if (mounted) toast.error(libraryError(payload, "Não foi possível salvar a posição do dock."));
      }),
      listen("companion:collapse-request", () => { if (mounted) close(); }),
      listen("companion:changed", () => { if (mounted) void getActivity(); }),
      listen("bots:changed", () => { if (mounted) void getRoster(); }),
      listen("library:changed", () => { if (mounted) void getRoster(); }),
      listen<unknown>("companion:bot-reply", ({ payload }) => {
        const notice = replyNotice.safeParse(payload);
        if (!mounted || !notice.success) return;
        const { conversationId, revision } = notice.data;
        if (revision <= (readRevisions.current.get(conversationId) ?? -1)) return;
        setReplies(current => revision <= (current.get(conversationId) ?? -1) ? current : new Map(current).set(conversationId, revision));
      }),
      listen<unknown>("companion:bot-reaction", ({ payload }) => {
        const notice = reactionNotice.safeParse(payload);
        if (!mounted || !notice.success) return;
        const { conversationId, emoji } = notice.data;
        const previous = timers.get(conversationId);
        if (previous) clearTimeout(previous);
        setBadges(current => ({ ...current, [conversationId]: emoji }));
        timers.set(conversationId, setTimeout(() => {
          if (mounted) setBadges(current => { const next = { ...current }; delete next[conversationId]; return next; });
          timers.delete(conversationId);
        }, 4800));
      }),
    ];
    void Promise.allSettled(listeners).then(async () => {
      if (!mounted) return;
      try {
        const saved = preferencesSchema.parse(await invoke("get_companion_dock"));
        if (!mounted) return;
        setPrefs(saved);
        await resize(false);
        if (mounted) await Promise.all([getRoster(), getActivity()]);
      } catch (cause) {
        if (mounted) setError(libraryError(cause, "Não foi possível abrir o dock."));
      }
    });
    return () => {
      mounted = false;
      for (const listener of listeners) void listener.then(unlisten => unlisten()).catch(() => {});
      for (const timer of timers.values()) clearTimeout(timer);
    };
  }, [close, resize]);

  const entries = entriesFor(roster);
  const pinned = prefs?.targets.flatMap(target => entries.find(entry => sameTarget(entry.target, target)) ?? []) ?? [];
  const selected = pane?.kind === "chat" ? entries.find(entry => sameTarget(entry.target, pane.target)) : undefined;

  const savePreferences = async (preferences: Preferences) => {
    try {
      setPrefs(preferencesSchema.parse(await invoke("save_companion_dock", { preferences })));
      setError("");
    } catch (cause) { setError(libraryError(cause, "Não foi possível salvar os atalhos.")); }
  };

  const saveVerticalPosition = async (position: number) => {
    if (!prefs) return;
    const verticalPosition = Math.max(0, Math.min(positionMax, position));
    if (prefs.verticalPosition === verticalPosition) return;
    try {
      const saved = await invoke("save_companion_dock", { preferences: { ...prefs, verticalPosition } });
      setPrefs(preferencesSchema.parse(saved));
    } catch (cause) {
      toast.error(libraryError(cause, "Não foi possível mover o dock."));
    }
  };

  const openRoster = async () => {
    if (pane?.kind === "roster") { close(); return; }
    route.current += 1;
    setPane({ kind: "roster" });
    try { await resize(true); await invoke("companion_set_interacting", { active: true }); }
    catch (cause) { setError(libraryError(cause, "Não foi possível abrir os atalhos.")); }
  };

  const openChat = async (entry: Entry) => {
    if (opening.current) return;
    if (pane?.kind === "chat" && sameTarget(pane.target, entry.target)) { close(); return; }
    const ticket = ++route.current;
    opening.current = true;
    setLoading(true);
    setError("");
    try {
      const conversationId = z.string().parse(await invoke("open_companion_dock_chat", { target: entry.target }));
      if (route.current !== ticket) return;
      await resize(true);
      if (route.current !== ticket) return;
      setRoster(current => ({
        bots: current.bots.map(bot => entry.target.kind === "bot" && bot.id === entry.target.id ? { ...bot, conversationId } : bot),
        groups: current.groups.map(group => entry.target.kind === "group" && group.id === entry.target.id ? { ...group, conversationId } : group),
      }));
      setPane({ kind: "chat", target: entry.target, conversationId });
    } catch (cause) {
      if (route.current === ticket) {
        setPane({ kind: "roster" });
        setError(libraryError(cause, "Não foi possível abrir a conversa no dock."));
        void resize(true).catch(() => {});
      }
    }
    finally { opening.current = false; setLoading(false); }
  };

  if (!prefs || !geometry) return null;
  const onRight = geometry.robotSide === "right";
  const panelWidth = Math.max(0, geometry.width - geometry.compactWidth - 8);
  return <main aria-label="Dock do Jarvis" className="relative h-dvh w-full overflow-hidden bg-transparent text-foreground"
    onKeyDown={event => { if (event.key === "Escape" && !event.defaultPrevented) close(); }}>
    <aside aria-label="Atalhos para bots e grupos" style={{ left: geometry.compactX, top: geometry.compactY, width: geometry.compactWidth, height: geometry.compactHeight }}
      className="absolute flex min-h-0 flex-col items-center rounded-2xl border border-border bg-card/98 p-1 shadow-md">
      {geometry.dragAxis === "vertical" && <Button type="button" variant="ghost" role="slider" aria-label="Posição vertical do dock"
        aria-orientation="vertical" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(prefs.verticalPosition / 100)}
        aria-valuetext={`${Math.round(prefs.verticalPosition / 100)}% a partir do topo`}
        title="Arraste para mover o dock"
        className="h-[18px] w-full min-w-0 shrink-0 touch-none cursor-grab rounded-md p-0 text-muted-foreground active:cursor-grabbing"
        onPointerDown={event => {
          if (event.button !== 0) return;
          void invoke("companion_start_drag").catch(cause => toast.error(libraryError(cause, "Não foi possível mover o dock.")));
        }}
        onPointerUp={() => void invoke("companion_finish_drag").catch(() => {})}
        onPointerCancel={() => void invoke("companion_finish_drag").catch(() => {})}
        onKeyDown={event => {
          const step = positionMax / 20;
          const next = event.key === "ArrowUp" ? prefs.verticalPosition - step
            : event.key === "ArrowDown" ? prefs.verticalPosition + step
            : event.key === "Home" ? 0 : event.key === "End" ? positionMax : null;
          if (next === null) return;
          event.preventDefault();
          void saveVerticalPosition(next);
        }}
      ><GripHorizontal aria-hidden="true" className="size-3.5" /></Button>}
      {pinned.length > 0 && <ScrollArea className="min-h-0 w-full flex-1"><div className="flex flex-col items-center">
        {pinned.map(entry => {
          const id = entry.conversationId;
          const activity = id ? items.filter(item => item.conversationId === id) : [];
          const waiting = activity.some(item => item.pendingQuestion);
          const live = Boolean(id && running.has(id) || activity.some(item => item.status === "running" || item.status === "reconnecting"));
          const emoji = id ? badges[id] : undefined;
          const reply = id !== null && replies.has(id);
          const opened = pane?.kind === "chat" && sameTarget(pane.target, entry.target);
          return <Button key={key(entry.target)} type="button" variant="ghost" size="icon" disabled={loading} aria-pressed={opened}
            aria-label={`${entry.name}${waiting ? ", aguardando sua resposta" : live ? ", em execução" : ""}${reply ? ", nova resposta" : ""}${emoji ? `, reagiu com ${emoji}` : ""}`}
            className="relative size-11 shrink-0 cursor-pointer rounded-xl aria-pressed:bg-accent" onClick={() => void openChat(entry)}>
            <EntryAvatar entry={entry} active={live && !waiting} />
            {waiting ? <span aria-hidden="true" className="absolute bottom-1 right-0.5 grid size-4 place-items-center rounded-full bg-onedark-yellow text-background shadow-sm"><CircleHelp className="size-3" /></span>
              : live && <BotPresence placement="sidebar" className="!bottom-0.5 !right-0.5" />}
            {reply && <span aria-hidden="true" className="absolute right-0 top-0 grid size-4 place-items-center rounded-full bg-primary text-primary-foreground shadow-sm motion-safe:animate-in motion-safe:zoom-in-75"><MessageCircle className="size-2.5" /></span>}
            {emoji && <span aria-hidden="true" className={cn("absolute top-0 grid size-5 place-items-center rounded-full border border-border bg-card text-xs shadow-sm motion-safe:animate-in motion-safe:zoom-in-75", reply ? "left-0" : "right-0")}>{emoji}</span>}
          </Button>;
        })}
      </div></ScrollArea>}
      <Button type="button" variant="ghost" size="icon" aria-label="Organizar atalhos do dock" aria-expanded={pane?.kind === "roster"}
        className="size-11 shrink-0 cursor-pointer rounded-xl text-muted-foreground aria-expanded:bg-accent aria-expanded:text-foreground" onClick={() => void openRoster()}><Plus aria-hidden="true" /></Button>
    </aside>
    {pane && geometry.expanded && panelWidth > 0 && <Card role="region" aria-label={pane.kind === "roster" ? "Configuração do dock" : "Conversa no dock"}
      className={cn("absolute inset-y-0 z-20 flex min-h-0 flex-col gap-0 overflow-hidden rounded-2xl border border-border bg-background p-0 shadow-xl motion-safe:animate-in motion-safe:fade-in-0 motion-safe:duration-200 motion-safe:ease-out", onRight ? "left-0 motion-safe:slide-in-from-right-1" : "right-0 motion-safe:slide-in-from-left-1")}
      style={{ width: panelWidth }}>
      {error && <p role="alert" className="shrink-0 px-3 pt-2 text-xs text-destructive">{error}</p>}
      {pane.kind === "roster" ? <DockRoster entries={entries} prefs={prefs} onChange={savePreferences} onClose={close} />
        : selected ? <DockConversation key={pane.conversationId} entry={selected} conversationId={pane.conversationId} roster={roster} drafts={drafts} questionDrafts={questionDrafts} onRead={readReply} onClose={close} />
        : <DockHeader title="Conversa indisponível" onClose={close} />}
    </Card>}
    <Toaster position="top-center" richColors />
  </main>;
}
