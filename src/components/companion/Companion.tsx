import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { ArrowUp, AtSign, Check, CircleHelp, ExternalLink, GripHorizontal, MessageCircle, Plus, Square, Users, X } from "lucide-react";
import { toast } from "sonner";
import { z } from "zod";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import { Textarea } from "@/components/ui/textarea";
import { Toaster } from "@/components/ui/sonner";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { BotAvatar, type BotMotion } from "@/components/bots/BotAvatar";
import { BotPresence } from "@/components/bots/BotPresence";
import type { BotIdentity } from "@/components/bots/types";
import { Transcript } from "@/components/chat/Transcript";
import { botMentionToken, botTargetSchema, companionRosterSchema, type BotTarget, type GroupWelcome } from "@/core/bots";
import { companionConversationReadEvent, companionGeometrySchema, companionReadReceiptSchema, companionReplyEvent, companionReplyNoticeSchema, companionSnapshotSchema, type CompanionGeometry, type CompanionItem, type CompanionReplyNotice } from "@/core/companion";
import { libraryError } from "@/core/library";
import type { QuestionDraft } from "@/core/questions";
import { useAgentActivity } from "@/hooks/use-agent-activity";
import { useBotMotions, type BotMotions } from "@/hooks/use-bot-motions";
import { useChat } from "@/hooks/use-chat";
import { useWorkflow } from "@/hooks/use-workflow";
import { cn } from "@/lib/utils";

const positionMax = 10_000;
const preferencesSchema = z.object({ side: z.enum(["left", "right"]), targets: z.array(botTargetSchema), verticalPosition: z.number().int().min(0).max(positionMax).default(positionMax / 2) });
const speakerNotice = z.object({ id: z.string(), name: z.string() });
const reactionNotice = z.object({ conversationId: z.string(), emoji: z.string(), actor: speakerNotice.optional() });
type ReactionNotice = z.infer<typeof reactionNotice>;
type Preferences = z.infer<typeof preferencesSchema>;
type Roster = z.infer<typeof companionRosterSchema>;
type Entry = { target: BotTarget; name: string; conversationId: string | null; bots: BotIdentity[]; speaker: BotIdentity | undefined; welcome?: GroupWelcome | null };
type Pane = { kind: "roster" } | { kind: "opening"; target: BotTarget } | { kind: "chat"; target: BotTarget; conversationId: string };
const emptyRoster: Roster = { bots: [], groups: [] };
const key = ({ kind, id }: BotTarget) => `${kind}:${id}`;
const sameTarget = (a: BotTarget, b: BotTarget) => key(a) === key(b);

function entriesFor({ bots, groups }: Roster): Entry[] {
  const byId = new Map(bots.map(bot => [bot.id, bot]));
  return [
    ...bots.filter(bot => !bot.scopeProjectId).map(bot => ({ target: { kind: "bot" as const, id: bot.id }, name: bot.name, conversationId: bot.conversationId, bots: [bot], speaker: bot })),
    ...groups.map(group => ({
      target: { kind: "group" as const, id: group.id }, name: group.name, conversationId: group.conversationId,
      bots: group.memberBotIds.flatMap(id => byId.get(id) ?? []), speaker: byId.get(group.adminBotId),
      welcome: group.welcome,
    })),
  ];
}

function EntryAvatar({ entry, motions }: { entry: Entry; motions?: BotMotions }) {
  return <span aria-hidden="true" className="flex shrink-0 items-center -space-x-2">
    {entry.bots.length > 0 ? entry.bots.slice(0, 3).map(bot => <BotAvatar key={bot.id} appearance={bot.appearance} size={entry.target.kind === "group" ? "small" : "normal"} motion={motions?.get(bot.id)?.motion ?? "idle"} />)
      : <Users className="size-5 text-muted-foreground" />}
  </span>;
}

function DockHeader({ title, entry, motions, onClose, actions }: { title: string; entry?: Entry; motions?: BotMotions; onClose: () => void; actions?: ReactNode }) {
  return <header className="flex min-w-0 shrink-0 items-center gap-2 border-b border-border/80 px-3 py-2">
    {entry && <EntryAvatar entry={entry} motions={motions} />}
    <h2 className="min-w-0 flex-1 truncate text-sm font-semibold" title={title}>{title}</h2>
    {actions}
    <Button type="button" variant="ghost" size="icon-sm" aria-label="Recolher painel do dock" onClick={onClose} className="cursor-pointer"><X aria-hidden="true" /></Button>
  </header>;
}

function DockRoster({ entries, prefs, replies, onChange, onClose }: { entries: Entry[]; prefs: Preferences; replies: ReadonlyMap<string, CompanionReplyNotice>; onChange: (prefs: Preferences) => Promise<void>; onClose: () => void }) {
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
          const reply = entry.conversationId ? replies.get(entry.conversationId) : undefined;
          return <li key={key(entry.target)}><Button type="button" variant="ghost" disabled={saving} aria-label={`${entry.name}, ${entry.target.kind === "bot" ? "bot" : "grupo"}`} aria-pressed={added}
            className="h-11 w-full min-w-0 cursor-pointer justify-start gap-2 rounded-lg px-2 aria-pressed:bg-sidebar-accent"
            onClick={() => void toggle({ ...prefs, targets: added ? prefs.targets.filter(target => !sameTarget(target, entry.target)) : [...prefs.targets, entry.target] })}>
            <EntryAvatar entry={entry} />
            <span className="min-w-0 flex-1 text-left text-xs">
              <span className="block truncate">{entry.name}</span>
              {reply?.preview && <span className="block truncate text-muted-foreground">{reply.sender?.name ? `${reply.sender.name} · ` : ""}{reply.preview}</span>}
            </span>
            {added ? <Check aria-hidden="true" className="text-onedark-green" /> : <Plus aria-hidden="true" className="text-muted-foreground" />}
          </Button></li>;
        })}
      </ul>
      {!filtered.length && <p className="px-3 pb-3 text-xs text-muted-foreground">{entries.length ? "Nenhum bot ou grupo encontrado." : "Seus bots e grupos aparecerão aqui."}</p>}
    </ScrollArea>
  </>;
}

function DockChatSkeleton() {
  return <div role="status" aria-label="Carregando conversa" className="min-h-0 flex-1 space-y-3 p-3"><Skeleton className="h-9 w-3/4" /><Skeleton className="ml-auto h-9 w-2/3" /></div>;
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
  const revision = !chat.error && chat.snapshot?.conversationId === conversationId ? chat.snapshot.revision : undefined;
  const onLatestVisibility = useCallback((id: string, visible: boolean) => {
    if (id === conversationId) setLatestVisible(visible);
  }, [conversationId]);
  useEffect(() => {
    if (latestVisible && revision !== undefined && document.visibilityState === "visible") onRead(conversationId, revision);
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
    catch (cause) { setError(libraryError(cause, "Não foi possível abrir a conversa no Mutira.")); }
  };

  return <>
    <DockHeader title={entry.name} entry={entry} motions={motions} onClose={onClose} actions={
      <Button type="button" variant="ghost" size="icon-sm" aria-label="Abrir conversa no Mutira" className="cursor-pointer" onClick={() => void openMain()}><ExternalLink aria-hidden="true" /></Button>
    } />
    {error && <p role="alert" className="px-3 pt-2 text-xs text-destructive">{error}</p>}
    {chat.snapshot && entry.speaker ? (
      chat.snapshot.turns.length || chat.pendingTurn || entry.welcome ? <Transcript snapshot={chat.snapshot} chat={chat} bots={roster.bots} botMotions={motions} questionDrafts={questionDrafts} onLatestVisibility={onLatestVisibility}
        compact={{ presentation: "dock", fallback: entry.speaker, group: entry.target.kind === "group", welcome: entry.welcome, workers: workflow.data?.agents, awaitingUser: Boolean(chat.snapshot.pendingQuestion || chat.snapshot.pendingApproval || chat.snapshot.pendingAuthoring) }} />
        : <div className="grid min-h-0 flex-1 place-items-center px-6 text-center text-xs text-muted-foreground">Envie uma mensagem a {entry.name}.</div>
    ) : chat.error ? <div className="min-h-0 flex-1 space-y-2 p-3"><p role="alert" className="text-xs text-destructive">{chat.error}</p><Button size="sm" variant="outline" onClick={chat.retry} className="cursor-pointer">Tentar novamente</Button></div>
      : <DockChatSkeleton />}
    {needsReview && <p role="status" className="px-3 pb-2 text-xs text-muted-foreground">Revisão pendente no Mutira</p>}
    <form className="flex min-w-0 shrink-0 items-end gap-1.5 border-t border-border/80 p-2"
      onSubmit={event => { event.preventDefault(); void send(); }}>
      {entry.target.kind === "group" && entry.bots.length > 1 && <DropdownMenu>
        <DropdownMenuTrigger render={<Button type="button" variant="ghost" size="icon-sm" />} aria-label="Mencionar bot" className="mb-0.5 shrink-0 cursor-pointer"><AtSign aria-hidden="true" /></DropdownMenuTrigger>
        <DropdownMenuContent align="start" side="top">
          {entry.bots.map(bot => <DropdownMenuItem key={bot.id} className="cursor-pointer" onClick={() => {
            const text = draft.trimStart();
            const previous = entry.bots.map(member => botMentionToken(member, entry.bots)).find(token => text.startsWith(`${token} `));
            const body = previous ? text.slice(previous.length + 1) : text === "@" ? "" : text;
            update(`${botMentionToken(bot, entry.bots)} ${body}`);
            requestAnimationFrame(() => input.current?.focus());
          }}><BotAvatar appearance={bot.appearance} size="small" />{bot.name}</DropdownMenuItem>)}
        </DropdownMenuContent>
      </DropdownMenu>}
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
  const [badges, setBadges] = useState<Record<string, ReactionNotice[]>>({});
  const [replies, setReplies] = useState(() => new Map<string, CompanionReplyNotice>());
  const readRevisions = useRef(new Map<string, number>());
  const [drafts] = useState(() => new Map<string, string>());
  const [questionDrafts] = useState(() => new Map<string, QuestionDraft>());
  const running = useAgentActivity();
  const route = useRef(0);
  const desiredExpanded = useRef(false);
  const appliedExpanded = useRef<boolean | null>(null);
  const layoutRequest = useRef<Promise<void>>(Promise.resolve());
  const dragRequest = useRef<Promise<void>>(Promise.resolve());
  const drag = useRef<{ pointerId: number; screenY: number; started: Promise<void> } | null>(null);
  const finishDrag = (pointerId: number, screenY?: number) => {
    const start = drag.current;
    if (start?.pointerId !== pointerId) return;
    drag.current = null;
    const args = screenY === undefined ? undefined : { deltaY: screenY - start.screenY };
    dragRequest.current = start.started.then(() => invoke<void>("companion_finish_drag", args)).catch(() => {});
  };

  const resize = useCallback((expanded: boolean) => {
    desiredExpanded.current = expanded;
    const request = layoutRequest.current.then(async () => {
      if (desiredExpanded.current !== expanded || appliedExpanded.current === expanded) return;
      const screen = companionGeometrySchema.parse(await invoke("set_companion_expanded", { expanded }));
      appliedExpanded.current = screen.expanded;
      if (screen.expanded === desiredExpanded.current) setGeometry(screen);
    });
    layoutRequest.current = request.catch(() => {});
    return request;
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
      if (!notice || notice.revision > revision) return current;
      const next = new Map(current);
      next.delete(id);
      return next;
    });
  }, []);

  useEffect(() => {
    let mounted = true;
    let rosterRevision = 0;
    let refreshingActivity = false;
    let refreshActivityAgain = false;
    const timers = new Map<string, ReturnType<typeof setTimeout>>();
    const getRoster = async () => {
      const serial = ++rosterRevision;
      try {
        const next = companionRosterSchema.parse(await invoke("get_companion_roster"));
        if (mounted && serial === rosterRevision) setRoster(next);
      } catch { if (mounted && serial === rosterRevision) setError("Não foi possível carregar os atalhos."); }
    };
    const getActivity = async () => {
      if (!mounted) return;
      if (refreshingActivity) { refreshActivityAgain = true; return; }
      refreshingActivity = true;
      try {
        const next = companionSnapshotSchema.parse(await invoke("get_companion_snapshot"));
        if (mounted) setItems(next.items);
      } catch { /* Live chat events still provide the running state. */ }
      finally {
        refreshingActivity = false;
        if (mounted && refreshActivityAgain) { refreshActivityAgain = false; void getActivity(); }
      }
    };
    const listeners = [
      listen<unknown>("companion:geometry", ({ payload }) => {
        const screen = companionGeometrySchema.safeParse(payload);
        if (mounted && screen.success && screen.data.expanded === desiredExpanded.current) setGeometry(screen.data);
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
      listen<unknown>(companionConversationReadEvent, ({ payload }) => {
        const receipt = companionReadReceiptSchema.safeParse(payload);
        if (mounted && receipt.success) readReply(receipt.data.conversationId, receipt.data.revision);
      }),
      listen<unknown>(companionReplyEvent, ({ payload }) => {
        const notice = companionReplyNoticeSchema.safeParse(payload);
        if (!mounted || !notice.success) return;
        const { conversationId, revision } = notice.data;
        if (revision <= (readRevisions.current.get(conversationId) ?? -1)) return;
        setReplies(current => revision <= (current.get(conversationId)?.revision ?? -1) ? current : new Map(current).set(conversationId, notice.data));
      }),
      listen<unknown>("companion:bot-reaction", ({ payload }) => {
        const notice = reactionNotice.safeParse(payload);
        if (!mounted || !notice.success) return;
        const { conversationId, emoji, actor } = notice.data;
        const previous = timers.get(conversationId);
        if (previous) clearTimeout(previous);
        setBadges(current => ({
          ...current,
          [conversationId]: [notice.data, ...(current[conversationId] ?? []).filter(item => item.emoji !== emoji || item.actor?.id !== actor?.id)].slice(0, 3),
        }));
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
  }, [close, readReply, resize]);

  const entries = entriesFor(roster);
  const pinned = prefs?.targets.flatMap(target => entries.find(entry => sameTarget(entry.target, target)) ?? []) ?? [];
  const selected = pane && pane.kind !== "roster" ? entries.find(entry => sameTarget(entry.target, pane.target)) : undefined;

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
    if (pane && pane.kind !== "roster" && sameTarget(pane.target, entry.target)) { close(); return; }
    const ticket = ++route.current;
    setPane({ kind: "opening", target: entry.target });
    setError("");
    try {
      const [opened] = await Promise.all([
        invoke("open_companion_dock_chat", { target: entry.target }),
        resize(true),
      ]);
      if (route.current !== ticket) return;
      const conversationId = z.string().parse(opened);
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
  };

  if (!prefs || !geometry) return null;
  const onRight = geometry.robotSide === "right";
  const panelWidth = Math.max(0, geometry.width - geometry.compactWidth - 8);
  return <main aria-label="Dock do Mutira" className="relative h-dvh w-full overflow-hidden bg-transparent text-foreground"
    onKeyDown={event => { if (event.key === "Escape" && !event.defaultPrevented) close(); }}>
    <aside aria-label="Atalhos para bots e grupos" style={{ left: geometry.compactX, top: geometry.compactY, width: geometry.compactWidth, height: geometry.compactHeight }}
      className="absolute flex min-h-0 flex-col items-center rounded-2xl border border-border bg-card/98 p-1 shadow-md">
      {geometry.dragAxis === "vertical" && <Button type="button" variant="ghost" role="slider" aria-label="Posição vertical do dock"
        aria-orientation="vertical" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(prefs.verticalPosition / 100)}
        aria-valuetext={`${Math.round(prefs.verticalPosition / 100)}% a partir do topo`}
        title="Arraste para mover o dock"
        className="h-[18px] w-full min-w-0 shrink-0 touch-none cursor-grab rounded-md p-0 text-muted-foreground active:cursor-grabbing"
        onPointerDown={event => {
          if (event.button !== 0 || drag.current) return;
          const { clientY, pointerId, screenY } = event;
          event.currentTarget.setPointerCapture?.(pointerId);
          const started = dragRequest.current.then(() => invoke<void>("companion_start_drag", { pointerY: clientY }));
          drag.current = { pointerId, screenY, started };
          void started.catch(cause => toast.error(libraryError(cause, "Não foi possível mover o dock.")));
        }}
        onPointerUp={event => finishDrag(event.pointerId, event.screenY)}
        onPointerCancel={event => finishDrag(event.pointerId)}
        onLostPointerCapture={event => finishDrag(event.pointerId)}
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
      {pinned.length > 0 && <ScrollArea className="min-h-0 w-full flex-1 [&_[data-slot=scroll-area-scrollbar]]:w-1! [&_[data-slot=scroll-area-scrollbar]]:p-0! [&_[data-slot=scroll-area-scrollbar]:not([data-hovering]):not([data-scrolling])]:opacity-0"><div className="flex flex-col items-center">
        {pinned.map(entry => {
          const id = entry.conversationId;
          const activity = id ? items.filter(item => item.conversationId === id) : [];
          const waiting = activity.some(item => item.pendingQuestion);
          const live = Boolean(id && running.has(id) || activity.some(item => item.status === "running" || item.status === "reconnecting"));
          const reactions = id ? badges[id] ?? [] : [];
          const reply = id ? replies.get(id) : undefined;
          const opened = pane && pane.kind !== "roster" && sameTarget(pane.target, entry.target);
          const motion = new Map<string, { motion: BotMotion }>();
          for (const item of activity) {
            if (!item.botId) continue;
            if (item.status === "running" || item.status === "reconnecting") motion.set(item.botId, { motion: item.botReplying ? "replying" : "thinking" });
            if (item.pendingQuestion) motion.set(item.botId, { motion: "waiting" });
          }
          if (!motion.size && entry.target.kind === "bot" && entry.speaker && (live || waiting)) {
            motion.set(entry.speaker.id, { motion: waiting ? "waiting" : "thinking" });
          }
          const reactionLabels = reactions.map(item => `${item.actor ? `${item.actor.name} ` : ""}reagiu com ${item.emoji}`);
          const summary = [reply?.preview, ...reactionLabels].filter(Boolean).join(" · ");
          const replyLabel = reply ? `${reply.delivery ? "entrega concluída" : "nova resposta"}${reply.sender ? ` de ${reply.sender.name}` : ""}` : "";
          return <Button key={key(entry.target)} type="button" variant="ghost" size="icon" aria-pressed={Boolean(opened)}
            aria-label={[entry.name, waiting ? "aguardando sua resposta" : live ? "em execução" : "", replyLabel, ...reactionLabels].filter(Boolean).join(", ")}
            aria-description={reply?.preview} title={summary || entry.name}
            className="relative size-11 shrink-0 cursor-pointer rounded-xl aria-pressed:bg-primary/12 aria-pressed:ring-1 aria-pressed:ring-inset aria-pressed:ring-primary/55" onClick={() => void openChat(entry)}>
            <EntryAvatar entry={entry} motions={motion} />
            {waiting ? <span aria-hidden="true" className="absolute bottom-1 right-0.5 grid size-4 place-items-center rounded-full bg-onedark-yellow text-background shadow-sm"><CircleHelp className="size-3" /></span>
              : live && <BotPresence placement="sidebar" className="!bottom-0.5 !right-0.5" />}
            {reply && <span aria-hidden="true" className={cn("absolute right-0.5 top-0.5 grid size-3.5 place-items-center rounded-full ring-1 ring-card motion-safe:animate-in motion-safe:zoom-in-75", reply.delivery ? "bg-onedark-green text-background" : "bg-primary text-primary-foreground")}>
              {reply.delivery ? <Check className="size-2.5" /> : <MessageCircle className="size-2.5" />}
            </span>}
            {reactions.length > 0 && <span aria-hidden="true" className="absolute bottom-0 left-0 flex h-4 min-w-4 items-center justify-center gap-0.5 rounded-full border border-border bg-background px-0.5 text-[10px] leading-none shadow-sm motion-safe:animate-in motion-safe:zoom-in-75">
              <span>{reactions[0].emoji}</span>{reactions.length > 1 && <span className="text-[8px] font-medium text-muted-foreground">+{reactions.length - 1}</span>}
            </span>}
          </Button>;
        })}
      </div></ScrollArea>}
      <Button type="button" variant="ghost" size="icon" aria-label="Organizar atalhos do dock" aria-expanded={pane?.kind === "roster"}
        className="size-11 shrink-0 cursor-pointer rounded-xl text-muted-foreground aria-expanded:bg-accent aria-expanded:text-foreground" onClick={() => void openRoster()}><Plus aria-hidden="true" /></Button>
    </aside>
    {pane && geometry.expanded && panelWidth > 0 && <Card role="region" aria-label={pane.kind === "roster" ? "Configuração do dock" : "Conversa no dock"}
      className={cn("absolute inset-y-0 z-20 flex min-h-0 flex-col gap-0 overflow-hidden rounded-2xl border border-border bg-background p-0 shadow-xl motion-safe:animate-in motion-safe:fade-in-0 motion-safe:duration-200 motion-safe:ease-out", onRight ? "left-0 origin-right motion-safe:slide-in-from-right-1" : "right-0 origin-left motion-safe:slide-in-from-left-1")}
      style={{ width: panelWidth }}>
      {error && <p role="alert" className="shrink-0 px-3 pt-2 text-xs text-destructive">{error}</p>}
      {pane.kind === "roster" ? <DockRoster entries={entries} prefs={prefs} replies={replies} onChange={savePreferences} onClose={close} />
        : pane.kind === "opening" ? <><DockHeader title={selected?.name ?? "Conversa"} entry={selected} onClose={close} /><DockChatSkeleton /></>
        : selected ? <DockConversation key={pane.conversationId} entry={selected} conversationId={pane.conversationId} roster={roster} drafts={drafts} questionDrafts={questionDrafts} onRead={readReply} onClose={close} />
        : <DockHeader title="Conversa indisponível" onClose={close} />}
    </Card>}
    <Toaster position="top-center" richColors />
  </main>;
}
