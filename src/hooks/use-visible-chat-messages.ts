import { useLayoutEffect } from "react";
import { chatMessageReceiptAnchor, chatMessageReceiptBatchSize, chatMessageTargetSchema, type MarkChatMessagesSeen } from "@/core/chat-message-receipts";
import type { ReactionTarget } from "@/core/chat-reactions";

const dwellMs = 350;
const anchorSelector = `[${chatMessageReceiptAnchor}]`;
const overlaySelector = '[aria-modal="true"], [data-slot="dialog-content"], [data-slot="sheet-content"], [role="alertdialog"]';
const popoverSelector = '[data-slot="popover-content"]';
type Exposure = { target: ReactionTarget; key: string; intersecting: boolean; timer?: ReturnType<typeof setTimeout> };

function popoverChanged(record: MutationRecord) {
  if (record.type === "attributes") return record.target instanceof Element && record.target.matches(popoverSelector);
  return [...record.addedNodes, ...record.removedNodes].some(node => node instanceof Element
    && (node.matches(popoverSelector) || node.querySelector(popoverSelector) !== null));
}

function exposed(footer: HTMLElement, viewport: HTMLElement) {
  const rect = footer.getBoundingClientRect();
  const bounds = viewport.getBoundingClientRect();
  if (!rect.width || !rect.height || rect.left < bounds.left || rect.right > bounds.right || rect.top < bounds.top || rect.bottom > bounds.bottom) return false;
  if (!document.elementFromPoint) return true;
  const x = rect.left + rect.width / 2;
  const y = rect.top + rect.height / 2;
  const points = [[x, y], [x - rect.width / 4, y], [x + rect.width / 4, y], [x, y - rect.height / 4], [x, y + rect.height / 4]];
  return points.every(([x, y]) => footer.contains(document.elementFromPoint(x, y)));
}

/** Observe only rendered receipt buttons with canonical, delivered human entries. */
export function useVisibleChatMessages({ conversationId, scope, getViewport, markSeen, focused }: {
  conversationId: string | null;
  scope: string;
  getViewport: () => HTMLElement | null | undefined;
  markSeen: MarkChatMessagesSeen;
  focused?: boolean;
}) {
  useLayoutEffect(() => {
    const viewport = getViewport();
    if (!conversationId || !viewport || typeof IntersectionObserver === "undefined") return;
    const id = conversationId;
    const entries = new Map<HTMLElement, Exposure>();
    const attempted = new Set<string>();
    const ready = new Map<HTMLElement, Exposure>();
    let flushTimer: ReturnType<typeof setTimeout> | undefined;
    let blurred = false;
    let active = true;
    const foreground = () => !blurred && (focused ?? document.hasFocus()) && document.visibilityState === "visible"
      && !document.querySelector(overlaySelector) && !viewport.closest('[inert], [hidden], [aria-hidden="true"]');
    let previousForeground = foreground();
    const visible = (element: HTMLElement, entry: Exposure) => entry.intersecting && viewport.contains(element)
      && element.getAttribute(chatMessageReceiptAnchor) === entry.key && exposed(element, viewport);
    const flush = () => {
      flushTimer = undefined;
      const batch: Exposure[] = [];
      if (foreground()) {
        for (const [element, entry] of ready) {
          if (!visible(element, entry) || attempted.has(entry.key)) continue;
          attempted.add(entry.key);
          batch.push(entry);
        }
      }
      ready.clear();
      for (let start = 0; start < batch.length; start += chatMessageReceiptBatchSize) {
        const slice = batch.slice(start, start + chatMessageReceiptBatchSize);
        void markSeen(id, slice.map(entry => entry.target)).catch(() => {
          if (active) slice.forEach(entry => attempted.delete(entry.key));
        });
      }
    };
    const cancel = (element: HTMLElement, entry: Exposure) => {
      clearTimeout(entry.timer);
      entry.timer = undefined;
      ready.delete(element);
    };
    const schedule = (element: HTMLElement, entry: Exposure, inForeground: boolean) => {
      if (!inForeground || !visible(element, entry)) { cancel(element, entry); return; }
      if (attempted.has(entry.key) || ready.has(element) || entry.timer !== undefined) return;
      entry.timer = setTimeout(() => {
        entry.timer = undefined;
        if (!foreground() || !visible(element, entry)) return;
        ready.set(element, entry);
        flushTimer ??= setTimeout(flush, 0);
      }, dwellMs);
    };
    const reconcile = () => {
      const inForeground = foreground();
      previousForeground = inForeground;
      entries.forEach((entry, element) => schedule(element, entry, inForeground));
    };
    const intersection = new IntersectionObserver(records => {
      const inForeground = foreground();
      for (const record of records) {
        if (!(record.target instanceof HTMLElement)) continue;
        const entry = entries.get(record.target);
        if (!entry) continue;
        entry.intersecting = record.isIntersecting && record.intersectionRatio >= 1;
        schedule(record.target, entry, inForeground);
      }
    }, { root: viewport, threshold: 1 });
    const refreshAnchors = () => {
      for (const [element, entry] of entries) {
        if (viewport.contains(element) && element.getAttribute(chatMessageReceiptAnchor) === entry.key) continue;
        cancel(element, entry);
        intersection.unobserve(element);
        entries.delete(element);
      }
      for (const element of viewport.querySelectorAll<HTMLElement>(anchorSelector)) {
        if (entries.has(element)) continue;
        const key = element.getAttribute(chatMessageReceiptAnchor);
        if (!key) continue;
        try {
          const target = chatMessageTargetSchema.parse(JSON.parse(key));
          entries.set(element, { target, key, intersecting: false });
          intersection.observe(element);
        } catch { /* Ignore malformed anchors. */ }
      }
    };
    const anchors = new MutationObserver(refreshAnchors);
    anchors.observe(viewport, { childList: true, subtree: true, attributes: true, attributeFilter: [chatMessageReceiptAnchor] });
    const overlays = new MutationObserver(records => {
      if (foreground() !== previousForeground || records.some(popoverChanged)) reconcile();
    });
    overlays.observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ["aria-modal", "aria-hidden", "inert", "hidden", "data-open", "data-closed"] });
    const onFocus = () => { blurred = false; reconcile(); };
    const onBlur = () => { blurred = true; reconcile(); };
    window.addEventListener("focus", onFocus);
    window.addEventListener("blur", onBlur);
    document.addEventListener("visibilitychange", reconcile);
    viewport.addEventListener("scroll", reconcile, { capture: true, passive: true });
    refreshAnchors();
    return () => {
      active = false;
      clearTimeout(flushTimer);
      entries.forEach((entry, element) => cancel(element, entry));
      intersection.disconnect();
      anchors.disconnect();
      overlays.disconnect();
      window.removeEventListener("focus", onFocus);
      window.removeEventListener("blur", onBlur);
      document.removeEventListener("visibilitychange", reconcile);
      viewport.removeEventListener("scroll", reconcile, true);
    };
  }, [conversationId, scope, getViewport, markSeen, focused]);
}
