import { finalTurnResponse, type AgentTurn, type ChatSnapshot, type CompactionEvent, type HistoryExcerpt, type HistoryPage } from "./chat";

const MAX_TURNS = 60;
const MAX_BYTES = 4 * 1024 * 1024;
const turnSizes = new WeakMap<AgentTurn, number>();
function turnSize(turn: AgentTurn) {
  let size = turnSizes.get(turn);
  if (size === undefined) { size = JSON.stringify(turn).length; turnSizes.set(turn, size); }
  return size;
}
export type HistoryDirection = "older" | "newer" | "latest" | number;
export function historyWindow(snapshot: ChatSnapshot) { return snapshot.history ?? { start: 0, total: snapshot.turns.length }; }

export function hasValidHistoryWindow(snapshot: ChatSnapshot): boolean {
  const { start, total } = historyWindow(snapshot);
  return start + snapshot.turns.length <= total
    && new Set(snapshot.turns.map(turn => turn.id)).size === snapshot.turns.length;
}

export function replacesChatHistory(current: ChatSnapshot | null, next: ChatSnapshot | null): boolean {
  return !!current && !!next?.history && current.conversationId === next.conversationId
    && next.revision >= current.revision && next.history.total < historyWindow(current).total;
}

function bound(turns: AgentTurn[], start: number, keep: "start" | "end") {
  let result = turns.slice();
  if (result.length > MAX_TURNS) {
    if (keep === "end") { start += result.length - MAX_TURNS; result = result.slice(-MAX_TURNS); }
    else result = result.slice(0, MAX_TURNS);
  }
  const sizes = result.map(turnSize);
  let bytes = sizes.reduce((sum, size) => sum + size, 0);
  while (result.length > 1 && bytes > MAX_BYTES) {
    if (keep === "end") { bytes -= sizes.shift() ?? 0; result.shift(); start += 1; }
    else { bytes -= sizes.pop() ?? 0; result.pop(); }
  }
  return { turns: result, start };
}
function markers(turns: AgentTurn[], events: CompactionEvent[]) {
  const ids = new Set(turns.map(turn => turn.id));
  return [...new Map(events.filter(event => ids.has(event.turnId)).map(event => [event.id, event])).values()];
}
function navigation(current: HistoryExcerpt[] | undefined, next: ChatSnapshot) {
  const result = [...(next.navigation ?? current ?? [])];
  const last = next.turns[next.turns.length - 1];
  if (last && historyWindow(next).start + next.turns.length === historyWindow(next).total) {
    const item = { id: last.id, index: historyWindow(next).total - 1, createdAt: last.createdAt, user: last.user.slice(0, 160), assistant: finalTurnResponse(last).text.slice(0, 160) };
    const index = result.findIndex(entry => entry.id === last.id);
    if (index >= 0) result[index] = item;
    else result.push(item);
  }
  while (result.length > 48) result.splice(1, 1);
  return result;
}

export function mergeChat(current: ChatSnapshot | null, next: ChatSnapshot): ChatSnapshot {
  if (!current || current.conversationId !== next.conversationId || !hasValidHistoryWindow(current)) return { ...next, latestOptions: next.turns[next.turns.length - 1]?.options };
  if (replacesChatHistory(current, next)) return { ...next, latestOptions: next.turns[next.turns.length - 1]?.options };
  const newer = next.revision > current.revision || (next.revision === current.revision && current.turns.length === 0);
  if (!next.history) return !newer ? current : next;
  if (next.revision < current.revision && (!next.navigation || next.history.total > historyWindow(current).total)) return current;
  // Only a new revision may replace known state. Reopened pages can add history
  // at the same revision, but cannot undo a completion or current user intent.
  const known = new Map(current.turns.map(turn => [turn.id, turn]));
  if (!newer) next = { ...next, turns: next.turns.map(turn => known.get(turn.id) ?? turn), navigation: current.navigation ?? next.navigation };
  const window = historyWindow(current); const incoming = historyWindow(next);
  let turns = current.turns; let start = window.start;
  const end = start + turns.length;
  if (incoming.start <= end && incoming.start + next.turns.length >= start) {
    const indexed = new Map<number, AgentTurn>();
    const first = newer ? current : next; const last = newer ? next : current;
    first.turns.forEach((turn, index) => indexed.set(historyWindow(first).start + index, turn));
    last.turns.forEach((turn, index) => indexed.set(historyWindow(last).start + index, turn));
    const ordered = [...indexed].sort(([a], [b]) => a - b);
    const bounded = bound(ordered.map(([, turn]) => turn), ordered[0]?.[0] ?? 0, "end");
    turns = bounded.turns; start = bounded.start;
  }
  return { ...(newer ? next : current), turns, history: { start, total: Math.max(window.total, incoming.total) },
    latestOptions: newer ? next.turns[next.turns.length - 1]?.options ?? current.latestOptions : current.latestOptions,
    compactions: markers(turns, newer ? [...(current.compactions ?? []), ...(next.compactions ?? [])] : [...(next.compactions ?? []), ...(current.compactions ?? [])]),
    navigation: navigation(current.navigation, next),
  };
}

export function mergeHistory(current: ChatSnapshot, page: HistoryPage, direction: HistoryDirection): ChatSnapshot {
  if (current.conversationId !== page.conversationId) return current;
  const window = historyWindow(current);
  const known = new Map(current.turns.filter(turn => turn.status !== "running" || turn.id === current.activeTurnId).map(turn => [turn.id, turn]));
  let start = page.history.start; let turns = page.turns.map(turn => known.get(turn.id) ?? turn);
  const end = start + turns.length;
  if ((direction === "older" || direction === "newer") && start <= window.start + current.turns.length && end >= window.start) {
    const indexed = new Map<number, AgentTurn>();
    turns.forEach((turn, index) => indexed.set(start + index, turn));
    current.turns.forEach((turn, index) => indexed.set(window.start + index, turn));
    const ordered = [...indexed].sort(([a], [b]) => a - b);
    start = ordered[0]?.[0] ?? 0; turns = ordered.map(([, turn]) => turn);
  }
  const bounded = bound(turns, start, direction === "older" ? "start" : "end");
  return { ...current, turns: bounded.turns, history: { start: bounded.start, total: Math.max(window.total, page.history.total) }, navigation: page.navigation,
    compactions: markers(bounded.turns, [...page.compactions, ...(current.compactions ?? [])]) };
}
