import { act, renderHook, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import type { BotsSnapshot } from "@/core/bots";
import { useBotWorkspace } from "./use-bot-workspace";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

it("selects the most recent conversation when sidebar clicks overlap", async () => {
  const snapshot: BotsSnapshot = { migration: "completed", bots: [], groups: [], sections: [] };
  const library = { snapshot: null, pending: false, select: vi.fn().mockResolvedValue(true), deleteItem: vi.fn().mockResolvedValue(true) };
  let finishOpening!: (id: string) => void;
  const first = new Promise<string>(resolve => { finishOpening = resolve; });
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === "get_bots_snapshot") return snapshot;
    if (command !== "open_bot_conversation") return undefined;
    const id = (args as { target: { id: string } }).target.id;
    return id === "first" ? first : `${id}-chat`;
  });
  const { result } = renderHook(() => useBotWorkspace(snapshot, library));
  let opened!: Promise<void>;
  act(() => { opened = result.current.open({ kind: "bot", id: "first" }); });
  act(() => { void result.current.open({ kind: "group", id: "latest" }); });
  expect(result.current.opening).toEqual({ kind: "group", id: "latest" });
  await act(async () => { finishOpening("first-chat"); await opened; });
  await waitFor(() => expect(result.current.opening).toBeNull());
  expect(library.select).toHaveBeenCalledExactlyOnceWith({ kind: "conversation", id: "latest-chat" });
});
