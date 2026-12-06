import { useId, useLayoutEffect, useRef, useState, type ComponentProps, type KeyboardEvent, type ReactNode } from "react";
import { DndContext, DragOverlay, PointerSensor, pointerWithin, useDraggable, useDroppable, useSensor, useSensors, type CollisionDetection } from "@dnd-kit/core";
import { ChevronDown, ChevronRight, FolderPlus, Pencil, Plus, Users } from "lucide-react";
import { Button } from "@/components/ui/button";
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger } from "@/components/ui/context-menu";
import { cn } from "@/lib/utils";
import type { BotMove, BotTarget } from "@/core/bots";
import type { BotMotions } from "@/hooks/use-bot-motions";
import { BotAvatar } from "./BotAvatar";
import { BotPresence } from "./BotPresence";
import type { BotItem, GroupItem, SectionItem } from "./types";

type Entry = { target: BotTarget; item: BotItem | GroupItem };
type Kind = BotTarget["kind"] | "section";
type Placement = ({ kind: "entry" } & Omit<BotMove, "target">) | { kind: "section"; beforeSectionId: string | null };
type Drag = { id: string; mode: "keyboard" | "pointer"; placement: Placement | null };

const targetKey = (target: BotTarget) => `${target.kind}:${target.id}`;
const destinationKey = (id: string | null) => `section:${id ?? ""}`;
const sectionKey = (id: string) => `section-item:${id}`;
const rowZone = (id: string, side: "before" | "after") => `${side}:${id}`;
const sectionEnd = "after:sections";
const entryPlacement = (sectionId: string | null, before: BotTarget | null): Placement => ({ kind: "entry", sectionId, before });
const samePlacement = (a: Placement | null, b: Placement | null) => {
  if (a?.kind === "section" && b?.kind === "section") return a.beforeSectionId === b.beforeSectionId;
  return a?.kind === "entry" && b?.kind === "entry" && a.sectionId === b.sectionId &&
    a.before?.kind === b.before?.kind && a.before?.id === b.before?.id;
};

function DropArea({ id, className, children }: { id: string; className?: string; children?: ReactNode }) {
  const { setNodeRef } = useDroppable({ id });
  return <div ref={setNodeRef} data-bot-drop-area={id} className={className} aria-hidden={children ? undefined : true}>{children}</div>;
}

function SidebarDragRow({ id, movable, dragging, before, after, instructions, onKeyDown, button, onRename }: {
  id: string; movable: boolean; dragging: boolean; before: boolean; after: boolean; instructions: string;
  onKeyDown: (event: KeyboardEvent<HTMLButtonElement>, id: string) => void;
  button: ComponentProps<typeof Button>; onRename?: () => void;
}) {
  const { listeners, setNodeRef, setActivatorNodeRef } = useDraggable({ id, disabled: !movable });
  const activation = movable ? {
    ...listeners,
    ref: setActivatorNodeRef,
    onKeyDown: (event: KeyboardEvent<HTMLButtonElement>) => onKeyDown(event, id),
    "aria-describedby": instructions,
    "aria-keyshortcuts": "Alt+Space",
    "data-bot-drag-row": id,
  } : {};
  const trigger = <Button {...button} {...activation} className={cn(button.className, dragging && "cursor-grabbing")} />;
  return <div ref={setNodeRef} className={cn("relative flex w-full items-center gap-0.5", dragging && "opacity-50")}>
    {onRename ? <ContextMenu>
      <ContextMenuTrigger render={trigger} className="cursor-pointer" />
      <ContextMenuContent><ContextMenuItem className="cursor-pointer" onClick={onRename}><Pencil aria-hidden="true" />Renomear seção</ContextMenuItem></ContextMenuContent>
    </ContextMenu> : trigger}
    <DropArea id={rowZone(id, "before")} className={cn("pointer-events-none absolute inset-x-0 top-0 h-1/2", before && "border-t-2 border-ring")} />
    <DropArea id={rowZone(id, "after")} className={cn("pointer-events-none absolute inset-x-0 bottom-0 h-1/2", after && "border-b-2 border-ring")} />
  </div>;
}

function SidebarAvatar({ running, children, featured }: { running: boolean; children: ReactNode; featured?: boolean }) {
  return <span className={cn("relative grid shrink-0 place-items-center", featured ? "size-14 [&_.bot-avatar]:size-14" : "size-8")}>
    {children}
    {running && <BotPresence placement="sidebar" />}
  </span>;
}

export function BotsSidebar({ bots, groups, sections, order, selected, onSelect, onCreate, onEdit, onMove, onMoveSection, onCollapse, unreadConversationIds, runningConversationIds, botMotions }: {
  bots: BotItem[]; groups: GroupItem[]; sections: SectionItem[];
  order?: BotTarget[];
  selected: BotTarget | null;
  onSelect: (kind: BotTarget["kind"], id: string) => void;
  onCreate: (kind: Kind, sectionId?: string) => void;
  onEdit: (kind: Kind, id: string) => void;
  onMove?: (placement: BotMove) => Promise<boolean>;
  onMoveSection?: (sectionId: string, beforeSectionId: string | null) => Promise<boolean>;
  onCollapse?: (sectionId: string, collapsed: boolean) => Promise<boolean>;
  unreadConversationIds?: ReadonlySet<string>; runningConversationIds?: ReadonlySet<string>;
  botMotions?: BotMotions;
}) {
  const [localCollapsed, setLocalCollapsed] = useState<string[]>([]);
  const [drag, setDrag] = useState<Drag | null>(null);
  const [announcement, setAnnouncement] = useState("");
  const [restoreFocus, setRestoreFocus] = useState<{ id: string } | null>(null);
  const nav = useRef<HTMLElement>(null);
  const scrollArea = useRef<HTMLDivElement>(null);
  const instructions = useId();
  const sensors = useSensors(useSensor(PointerSensor, { activationConstraint: { distance: 5 } }));
  const main = bots.find(bot => bot.isDefault);
  const collapsed = onCollapse ? sections.filter(section => section.collapsed).map(section => section.id) : localCollapsed;
  const setSectionCollapsed = (id: string, folded: boolean) => {
    if (onCollapse) void onCollapse(id, folded);
    else setLocalCollapsed(previous => folded ? [...previous, id] : previous.filter(section => section !== id));
  };
  const botsById = new Map(bots.map(bot => [bot.id, bot]));
  const entries = new Map<string, Entry>();
  for (const bot of bots) {
    if (!bot.isDefault && !bot.scopeProjectId) entries.set(targetKey({ kind: "bot", id: bot.id }), { target: { kind: "bot", id: bot.id }, item: bot });
  }
  for (const group of groups) {
    entries.set(targetKey({ kind: "group", id: group.id }), { target: { kind: "group", id: group.id }, item: group });
  }
  const ordered = new Map<string, Entry>();
  for (const target of order ?? []) {
    const key = targetKey(target);
    const entry = entries.get(key);
    if (entry) ordered.set(key, entry);
  }
  for (const [key, entry] of entries) ordered.set(key, entry);

  const bucketEntries = new Map<string | null, Entry[]>([[null, []]]);
  for (const section of sections) bucketEntries.set(section.id, []);
  for (const entry of ordered.values()) {
    (bucketEntries.get(entry.item.sectionId) ?? bucketEntries.get(null))?.push(entry);
  }
  const sectionByKey = new Map(sections.map(section => [sectionKey(section.id), section]));
  const nameFor = (key: string) => sectionByKey.get(key)?.name ?? entries.get(key)?.item.name;

  useLayoutEffect(() => {
    if (!restoreFocus) return;
    const buttons = nav.current?.querySelectorAll<HTMLButtonElement>("[data-bot-drag-row]");
    Array.from(buttons ?? []).find(button => button.dataset.botDragRow === restoreFocus.id)?.focus();
  }, [restoreFocus]);

  const sourcePlacement = (id: string): Placement | null => {
    const sectionIndex = sections.findIndex(section => sectionKey(section.id) === id);
    if (sectionIndex >= 0) return { kind: "section", beforeSectionId: sections[sectionIndex + 1]?.id ?? null };
    for (const [sectionId, bucket] of bucketEntries) {
      const index = bucket.findIndex(entry => targetKey(entry.target) === id);
      if (index >= 0) return entryPlacement(sectionId, bucket[index + 1]?.target ?? null);
    }
    return null;
  };

  const pointerPlacement = (id: string, over: string | number | undefined): Placement | null => {
    if (sectionByKey.has(id)) {
      if (over === sectionEnd) return { kind: "section", beforeSectionId: null };
      const index = sections.findIndex(section => over === rowZone(sectionKey(section.id), "before") || over === rowZone(sectionKey(section.id), "after"));
      if (index < 0) return null;
      const start = index + Number(over === rowZone(sectionKey(sections[index].id), "after"));
      return { kind: "section", beforeSectionId: sections.slice(start).find(section => sectionKey(section.id) !== id)?.id ?? null };
    }
    for (const [sectionId, bucket] of bucketEntries) {
      if (over === destinationKey(sectionId)) return entryPlacement(sectionId, null);
      const index = bucket.findIndex(entry => over === rowZone(targetKey(entry.target), "before") || over === rowZone(targetKey(entry.target), "after"));
      if (index < 0) continue;
      const start = index + Number(over === rowZone(targetKey(bucket[index].target), "after"));
      return entryPlacement(sectionId, bucket.slice(start).find(entry => targetKey(entry.target) !== id)?.target ?? null);
    }
    return null;
  };

  const detectDrop: CollisionDetection = args => {
    const viewport = scrollArea.current?.getBoundingClientRect();
    const y = args.pointerCoordinates?.y;
    const inList = viewport && y !== undefined && y >= viewport.top && y <= viewport.bottom;
    const movingSection = sectionByKey.has(String(args.active.id));
    return pointerWithin({ ...args, droppableContainers: args.droppableContainers.filter(zone => {
      const sectionZone = zone.id === sectionEnd || String(zone.id).includes(":section-item:");
      return movingSection === sectionZone && (inList || zone.id === destinationKey(null));
    }) });
  };

  const placementText = (placement: Placement) => {
    if (placement.kind === "section") {
      const before = sections.find(section => section.id === placement.beforeSectionId);
      return before ? `Antes da seção ${before.name}.` : "Depois das demais seções.";
    }
    const { sectionId, before } = placement;
    const destination = sectionId === null ? "Sem seção" : sections.find(section => section.id === sectionId)?.name;
    return before ? `${destination}, antes de ${nameFor(targetKey(before))}.` : `${destination}, no final.`;
  };

  const finish = async (id: string, placement: Placement | null, keyboard: boolean) => {
    setDrag(null);
    if (!placement || samePlacement(placement, sourcePlacement(id))) {
      if (keyboard) setAnnouncement("Posição mantida.");
      return;
    }
    const section = sectionByKey.get(id);
    const entry = entries.get(id);
    const moved = placement.kind === "section"
      ? section && await onMoveSection?.(section.id, placement.beforeSectionId)
      : entry && await onMove?.({ target: entry.target, sectionId: placement.sectionId, before: placement.before });
    if (moved && placement.kind === "entry" && placement.sectionId && collapsed.includes(placement.sectionId)) setSectionCollapsed(placement.sectionId, false);
    if (keyboard) setRestoreFocus({ id });
    setAnnouncement(moved ? `${nameFor(id)} movido. ${placementText(placement)}` : "Não foi possível mover o item.");
  };

  const handleMoveKey = (event: KeyboardEvent<HTMLButtonElement>, id: string) => {
    const space = event.code === "Space" || event.key === " ";
    const toggle = space || event.key === "Enter";
    if (!drag) {
      if (!event.altKey || !space) return;
      event.preventDefault();
      const placement = sourcePlacement(id);
      if (!placement) return;
      setDrag({ id, mode: "keyboard", placement });
      setAnnouncement(`Movendo ${nameFor(id)}. ${placementText(placement)}`);
      return;
    }
    if (drag.id !== id || drag.mode !== "keyboard" || !drag.placement) return;
    if (!toggle && !["Escape", "Tab", "ArrowUp", "ArrowDown"].includes(event.key)) return;
    if (event.key !== "Tab") { event.preventDefault(); event.stopPropagation(); }

    if (toggle) {
      void finish(id, drag.placement, true);
    } else if (event.key === "Escape" || event.key === "Tab") {
      setDrag(null);
      setAnnouncement("Movimentação cancelada.");
    } else {
      const placements: Placement[] = [];
      if (drag.placement.kind === "section") {
        for (const section of sections) {
          if (sectionKey(section.id) !== id) placements.push({ kind: "section", beforeSectionId: section.id });
        }
        placements.push({ kind: "section", beforeSectionId: null });
      } else {
        for (const [sectionId, bucket] of bucketEntries) {
          if (sectionId === null || !collapsed.includes(sectionId)) {
            for (const entry of bucket) {
              if (targetKey(entry.target) !== id) placements.push(entryPlacement(sectionId, entry.target));
            }
          }
          placements.push(entryPlacement(sectionId, null));
        }
      }
      const index = placements.findIndex(placement => samePlacement(placement, drag.placement));
      const placement = placements[index + (event.key === "ArrowDown" ? 1 : -1)];
      if (!placement) return;
      setDrag({ ...drag, placement });
      setAnnouncement(placementText(placement));
      const targetZone = placement.kind === "section"
        ? placement.beforeSectionId ? rowZone(sectionKey(placement.beforeSectionId), "before") : sectionEnd
        : placement.before ? rowZone(targetKey(placement.before), "before") : destinationKey(placement.sectionId);
      const zones = nav.current?.querySelectorAll<HTMLElement>("[data-bot-drop-area]");
      Array.from(zones ?? []).find(element => element.dataset.botDropArea === targetZone)?.scrollIntoView?.({ block: "nearest" });
    }
  };

  const running = (id: string | null) => Boolean(id && runningConversationIds?.has(id));
  const motionFor = (bot: BotItem) => botMotions?.get(bot.id)?.motion ?? (running(bot.conversationId) ? "thinking" : "idle");
  const liveBot = (bot: BotItem) => motionFor(bot) === "thinking" || motionFor(bot) === "replying";
  const rowLabel = (name: string, live: boolean, conversationId: string | null) =>
    [name, live && "em execução", conversationId && unreadConversationIds?.has(conversationId) && "não lida"].filter(Boolean).join(", ");
  const unread = (id: string | null) => id && unreadConversationIds?.has(id) && <span role="status" aria-label="Não lida" title="Não lida" className="size-2 shrink-0 rounded-full bg-foreground" />;
  const endActive = (sectionId: string | null) => samePlacement(drag?.placement ?? null, entryPlacement(sectionId, null));
  const avatar = (bot: BotItem) => <SidebarAvatar running={liveBot(bot)}><BotAvatar appearance={bot.appearance} motion={motionFor(bot)} /></SidebarAvatar>;
  const mainSelected = selected?.kind === "bot" && selected.id === main?.id;

  const renderEntry = (entry: Entry, sectionId: string | null, last: boolean) => {
    const { target, item } = entry;
    const { kind, id } = target;
    const key = targetKey(target);
    const group = kind === "group" ? item as GroupItem : null;
    const members = group ? group.memberBotIds.map(id => botsById.get(id)).filter((bot): bot is BotItem => !!bot) : [];
    const admin = group && botsById.get(group.adminBotId);
    const active = selected?.kind === kind && selected.id === id;
    const live = group ? running(group.conversationId) : liveBot(item as BotItem);
    const visuals = group
      ? <SidebarAvatar running={live}>{members.length ? <span className="flex -space-x-2">{members.slice(0, 2).map(member => <span key={member.id} className="rounded-full ring-2 ring-sidebar"><BotAvatar appearance={member.appearance} size="small" motion={active ? botMotions?.get(member.id)?.motion : undefined} /></span>)}</span> : <Users className="size-4 text-muted-foreground" />}</SidebarAvatar>
      : avatar(item as BotItem);
    return <SidebarDragRow key={key} id={key} movable={!!onMove} dragging={drag?.id === key}
      before={samePlacement(drag?.placement ?? null, entryPlacement(sectionId, target))}
      after={last && endActive(sectionId)} instructions={instructions} onKeyDown={handleMoveKey}
      button={{
        type: "button", variant: "ghost", onClick: () => onSelect(kind, id), "aria-current": active ? "page" : undefined,
        "aria-label": rowLabel(item.name, live, item.conversationId),
        className: cn("h-auto min-h-11 min-w-0 flex-1 cursor-pointer justify-start gap-2 px-2 py-1.5", active && "bg-primary/12 hover:bg-primary/16"),
        children: <>{visuals}<span className="min-w-0 flex-1 text-left"><span className="block truncate">{item.name}</span>{group && <span className="block truncate text-[10px] font-normal text-muted-foreground">{group.memberBotIds.length} {group.memberBotIds.length === 1 ? "participante" : "participantes"}{admin ? ` · Admin ${admin.name}` : ""}</span>}</span>{unread(item.conversationId)}</>,
      }} />;
  };

  return <DndContext sensors={sensors} collisionDetection={detectDrop}
    accessibility={{ screenReaderInstructions: { draggable: "Arraste para organizar conversas e seções." }, announcements: {
      onDragStart: () => "Movimentação iniciada.", onDragOver: () => undefined, onDragEnd: () => undefined, onDragCancel: () => "Movimentação cancelada.",
    } }}
    onDragStart={({ active }) => setDrag({ id: String(active.id), mode: "pointer", placement: null })}
    onDragOver={({ active, over }) => setDrag({ id: String(active.id), mode: "pointer", placement: pointerPlacement(String(active.id), over?.id) })}
    onDragCancel={() => setDrag(null)}
    onDragEnd={({ active, over }) => void finish(String(active.id), pointerPlacement(String(active.id), over?.id), false)}>
    <nav ref={nav} aria-label="Bots e grupos" className="flex h-full min-h-0 flex-1 flex-col gap-2 p-2">
      <span id={instructions} className="sr-only">Pressione Option e Espaço para pegar. Use as setas para escolher a posição. Pressione Espaço ou Enter para soltar, ou Escape para cancelar.</span>
      <span aria-live="polite" className="sr-only">{announcement}</span>
      {main && <Button type="button" variant="ghost" onClick={() => onSelect("bot", main.id)}
        aria-label={rowLabel(main.name, liveBot(main), main.conversationId)} aria-current={mainSelected ? "page" : undefined}
        className={cn("relative h-[4.75rem] min-w-0 shrink-0 cursor-pointer justify-start gap-3 overflow-hidden rounded-xl border border-border bg-card px-3",
          mainSelected && "border-primary/25 bg-primary/14 hover:bg-primary/18 before:absolute before:inset-y-0 before:start-0 before:w-0.5 before:bg-primary")}>
        <SidebarAvatar featured running={liveBot(main)}><BotAvatar appearance={main.appearance} size="large" motion={motionFor(main)} /></SidebarAvatar>
        <span className="min-w-0 flex-1 text-left"><span className="block truncate text-base font-semibold">{main.name}</span><span className="block text-xs font-normal text-muted-foreground">Bot principal</span></span>
        {unread(main.conversationId)}
      </Button>}
      <DropArea id={destinationKey(null)} className={cn("flex shrink-0 items-center justify-between rounded-md px-2", endActive(null) && "ring-1 ring-ring")}>
        <span className="text-xs font-medium text-muted-foreground">Conversas</span><div className="flex">
          <Button type="button" variant="ghost" size="icon-sm" className="cursor-pointer" aria-label="Criar bot" onClick={() => onCreate("bot")}><Plus /></Button>
          <Button type="button" variant="ghost" size="icon-sm" className="cursor-pointer" aria-label="Criar grupo" onClick={() => onCreate("group")}><Users /></Button>
          <Button type="button" variant="ghost" size="icon-sm" className="cursor-pointer" aria-label="Criar seção" onClick={() => onCreate("section")}><FolderPlus /></Button>
        </div>
      </DropArea>
      <div ref={scrollArea} className="min-h-0 flex-1 overflow-y-auto">
        {Array.from(bucketEntries, ([sectionId, bucket]) => {
          const section = sectionId && sectionByKey.get(sectionKey(sectionId));
          const folded = sectionId !== null && collapsed.includes(sectionId);
          return <div key={destinationKey(sectionId)}>
            {section && <DropArea id={destinationKey(section.id)} className={cn("rounded-md", endActive(sectionId) && "ring-1 ring-ring ring-inset")}>
              <SidebarDragRow id={sectionKey(section.id)} movable={!!onMoveSection} dragging={drag?.id === sectionKey(section.id)}
                before={samePlacement(drag?.placement ?? null, { kind: "section", beforeSectionId: section.id })}
                after={false} instructions={instructions} onKeyDown={handleMoveKey}
                onRename={() => onEdit("section", section.id)}
                button={{ type: "button", variant: "ghost", className: "h-8 min-w-0 flex-1 cursor-pointer justify-start gap-1 px-1 text-xs text-muted-foreground",
                  "aria-expanded": !folded, onClick: () => setSectionCollapsed(section.id, !folded),
                  children: <>{folded ? <ChevronRight /> : <ChevronDown />}<span className="truncate">{section.name}</span></>,
                }} />
            </DropArea>}
            {!folded && bucket.map((entry, index) => renderEntry(entry, sectionId, index === bucket.length - 1))}
          </div>;
        })}
        {!!sections.length && <DropArea id={sectionEnd} className={cn("h-4", samePlacement(drag?.placement ?? null, { kind: "section", beforeSectionId: null }) && "border-t-2 border-ring")} />}
      </div>
    </nav>
    <DragOverlay dropAnimation={null}>
      {drag?.mode === "pointer" && <div className="pointer-events-none truncate rounded-md border border-border bg-sidebar-accent px-3 py-2 text-sm shadow-sm">{nameFor(drag.id)}</div>}
    </DragOverlay>
  </DndContext>;
}
