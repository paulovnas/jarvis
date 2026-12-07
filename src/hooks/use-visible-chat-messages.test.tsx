import { useCallback, useRef } from "react";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { chatMessageReceiptAnchor, type MarkChatMessagesSeen } from "@/core/chat-message-receipts";
import type { ReactionTarget } from "@/core/chat-reactions";
import { useVisibleChatMessages } from "./use-visible-chat-messages";

const target = { turnId: "t1", kind: "group", messageId: "m1" } as const;
let emitIntersection: (element: Element, ratio: number) => void;
const observed = new Set<Element>();
let hidden = false;

beforeEach(() => {
  vi.useFakeTimers();
  hidden = false;
  vi.spyOn(document, "visibilityState", "get").mockImplementation(() => hidden ? "hidden" : "visible");
  vi.spyOn(document, "hasFocus").mockReturnValue(true);
  vi.stubGlobal("IntersectionObserver", class {
    constructor(callback: (entries: Pick<IntersectionObserverEntry, "target" | "intersectionRatio" | "isIntersecting">[]) => void) {
      emitIntersection = (element, ratio) => {
        if (observed.has(element)) callback([{ target: element, intersectionRatio: ratio, isIntersecting: ratio > 0 }]);
      };
    }
    observe(element: Element) { observed.add(element); }
    unobserve(element: Element) { observed.delete(element); }
    disconnect() { observed.clear(); }
  });
});

afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); vi.unstubAllGlobals(); observed.clear(); });

function Harness({ markSeen, id = "c1", message = target, obstructed = false }: {
  markSeen: MarkChatMessagesSeen; id?: string; message?: ReactionTarget; obstructed?: boolean;
}) {
  const viewport = useRef<HTMLDivElement>(null);
  const getViewport = useCallback(() => viewport.current, []);
  useVisibleChatMessages({ conversationId: id, scope: message.turnId, getViewport, markSeen });
  return <><div ref={viewport} aria-label="Histórico"><button {...{ [chatMessageReceiptAnchor]: JSON.stringify(message) }}>Recibo</button></div>
    {obstructed && <div role="dialog" aria-modal="true" aria-label="Configurações" />}</>;
}

function position() {
  const footer = screen.getByRole("button", { name: "Recibo" });
  const viewport = screen.getByLabelText("Histórico");
  vi.spyOn(viewport, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 300, 200));
  vi.spyOn(document, "elementFromPoint").mockReturnValue(footer);
  const rect = vi.spyOn(footer, "getBoundingClientRect").mockReturnValue(new DOMRect(100, 20, 24, 24));
  return { footer, viewport, rect };
}

const advance = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });

it("requires a fully exposed footer inside the actual transcript and acknowledges it once", async () => {
  const markSeen = vi.fn<MarkChatMessagesSeen>().mockResolvedValue(undefined);
  render(<Harness markSeen={markSeen} />);
  const { footer, viewport, rect } = position();
  await advance(500);
  expect(markSeen).not.toHaveBeenCalled();
  emitIntersection(footer, 0.9);
  await advance(400);
  expect(markSeen).not.toHaveBeenCalled();
  emitIntersection(footer, 1);
  await advance(200);
  rect.mockReturnValue(new DOMRect(100, 195, 24, 24));
  fireEvent.scroll(viewport);
  await advance(200);
  expect(markSeen).not.toHaveBeenCalled();
  rect.mockReturnValue(new DOMRect(100, 20, 24, 24));
  fireEvent.scroll(viewport);
  await advance(349);
  expect(markSeen).not.toHaveBeenCalled();
  await advance(10);
  emitIntersection(footer, 0);
  emitIntersection(footer, 1);
  await advance(400);
  expect(markSeen).toHaveBeenCalledExactlyOnceWith("c1", [target]);
});

it("cancels dwell on blur, hidden tabs, overlays and message scope changes", async () => {
  const markSeen = vi.fn<MarkChatMessagesSeen>().mockResolvedValue(undefined);
  const view = render(<Harness markSeen={markSeen} />);
  const { footer } = position();
  emitIntersection(footer, 1);
  await advance(200);
  fireEvent.blur(window);
  await advance(400);
  expect(markSeen).not.toHaveBeenCalled();
  fireEvent.focus(window);
  hidden = true; fireEvent(document, new Event("visibilitychange"));
  await advance(400);
  expect(markSeen).not.toHaveBeenCalled();
  hidden = false; fireEvent(document, new Event("visibilitychange"));
  await advance(200);
  await act(async () => view.rerender(<Harness markSeen={markSeen} obstructed />));
  await advance(400);
  expect(markSeen).not.toHaveBeenCalled();
  const next = { ...target, turnId: "t2", messageId: "m2" };
  view.rerender(<Harness markSeen={markSeen} id="c2" message={next} />);
  emitIntersection(footer, 1);
  await advance(360);
  expect(markSeen).toHaveBeenCalledExactlyOnceWith("c2", [next]);
});

it("waits when an overlapping element intercepts the footer despite full intersection", async () => {
  const markSeen = vi.fn<MarkChatMessagesSeen>().mockResolvedValue(undefined);
  render(<Harness markSeen={markSeen} />);
  const { footer, viewport } = position();
  const overlay = document.createElement("div");
  let covered = false;
  vi.mocked(document.elementFromPoint).mockImplementation(() => covered ? overlay : footer);
  emitIntersection(footer, 1);
  await advance(200);
  covered = true;
  await advance(200);
  expect(markSeen).not.toHaveBeenCalled();
  covered = false;
  fireEvent.scroll(viewport);
  await advance(360);
  expect(markSeen).toHaveBeenCalledExactlyOnceWith("c1", [target]);
});

it("starts a fresh dwell when an overlapping receipt popover closes", async () => {
  const markSeen = vi.fn<MarkChatMessagesSeen>().mockResolvedValue(undefined);
  render(<Harness markSeen={markSeen} />);
  const { footer } = position();
  const popover = document.createElement("div");
  popover.dataset.slot = "popover-content";
  vi.mocked(document.elementFromPoint).mockImplementation(() => popover.isConnected ? popover : footer);
  emitIntersection(footer, 1);
  await advance(250);
  await act(async () => { document.body.append(popover); });
  await advance(50);
  await act(async () => { popover.remove(); });
  await advance(349);
  expect(markSeen).not.toHaveBeenCalled();
  await advance(20);
  expect(markSeen).toHaveBeenCalledExactlyOnceWith("c1", [target]);
});
