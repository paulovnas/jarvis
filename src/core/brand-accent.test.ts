import { afterEach, expect, it, vi } from "vitest";
import { applyBrandAccent, DEFAULT_BRAND_ACCENT, getBrandAccent, startBrandAccentSync } from "./brand-accent";

const native = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: native.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: native.listen }));

afterEach(() => {
  applyBrandAccent(DEFAULT_BRAND_ACCENT);
  vi.resetAllMocks();
});

it("loads the persisted accent and adapts new windows to changes", async () => {
  let deliver: ((event: { payload: string }) => void) | undefined;
  const stop = vi.fn();
  native.listen.mockImplementation(async (_channel, callback) => { deliver = callback; return stop; });
  native.invoke.mockResolvedValue("#79B5FA");
  const unsubscribe = await startBrandAccentSync();
  expect(native.invoke).toHaveBeenCalledWith("get_accent_color");
  expect(getBrandAccent()).toBe("#79b5fa");
  expect(native.listen).toHaveBeenCalledWith("app:accent-color", expect.any(Function));
  deliver?.({ payload: "#f6a392" });
  expect(document.documentElement.style.getPropertyValue("--mutira-dark-accent")).toBe("#f6a392");
  unsubscribe?.();
  expect(stop).toHaveBeenCalledOnce();
});

it("does not replace a newer accent received while the initial read is pending", async () => {
  let deliver: ((event: { payload: string }) => void) | undefined;
  native.listen.mockImplementation(async (_channel, callback) => { deliver = callback; });
  native.invoke.mockImplementation(async () => {
    deliver?.({ payload: "#6dd6c6" });
    return DEFAULT_BRAND_ACCENT;
  });
  await startBrandAccentSync();
  expect(getBrandAccent()).toBe("#6dd6c6");
});
