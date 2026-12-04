import { expect, it } from "vitest";
import { coreFixture } from "@/test/core-fixtures";
import { ACTIVE_CORE_IDS, activeCoreItem, coreDownloadEventSchema, coreSnapshotSchema } from "./core-components";

it("preserves browser bundle diagnostics without adding it to separately installed Core packages", () => {
  const snapshot = coreFixture();
  expect(coreSnapshotSchema.parse(snapshot).browserRuntime).toBeUndefined();
  const browserRuntime = { version: "151.8.1", state: "included", diagnostics: [{ label: "Motor Chromium", passed: true, message: "Incluído no aplicativo" }] };
  const parsed = coreSnapshotSchema.parse({ ...snapshot, browserRuntime });
  expect(parsed.browserRuntime).toEqual(browserRuntime);
  expect(parsed.items).toHaveLength(snapshot.items.length);
  expect(coreSnapshotSchema.safeParse({ ...snapshot, browserRuntime: { ...browserRuntime, state: "installable" } }).success).toBe(false);
});

it("defaults older Core snapshots to unbundled components", () => {
  const snapshot = coreFixture();
  const legacy = { ...snapshot, items: snapshot.items.map(item => ({ ...item, bundled: undefined })) };
  expect(coreSnapshotSchema.parse(legacy).items.every(item => item.bundled === false)).toBe(true);
});

it("accepts historical Core snapshots with only Context7 optional", () => {
  const snapshot = coreFixture();
  const context7 = snapshot.items.find(item => item.id === "context7")!;
  context7.installed = false;
  context7.configured = false;
  context7.installedVersion = null;
  expect(coreSnapshotSchema.safeParse(snapshot).success).toBe(true);
  expect(snapshot.items).toHaveLength(7);
  expect(coreDownloadEventSchema.parse({ id: "openmontage", download: { receivedBytes: 4096, totalBytes: null } }).id).toBe("openmontage");
  expect(coreDownloadEventSchema.parse({ id: "audiovisual", download: { receivedBytes: 4096, totalBytes: null } }).id).toBe("audiovisual");
  expect(coreDownloadEventSchema.parse({ id: "comfyui", download: { receivedBytes: 4096, totalBytes: null } }).id).toBe("comfyui");
  expect(coreDownloadEventSchema.parse({ id: "graft", download: { receivedBytes: 4096, totalBytes: null } }).id).toBe("graft");
});

it.each(["comfyui", "graft"] as const)("requires %s for Core readiness", id => {
  const snapshot = coreFixture();
  const item = snapshot.items.find(item => item.id === id)!;
  item.installed = false;
  item.configured = false;
  item.installedVersion = null;
  expect(coreSnapshotSchema.safeParse(snapshot).success).toBe(false);
  snapshot.ready = false;
  expect(coreSnapshotSchema.safeParse(snapshot).success).toBe(true);
});

it("requires a healthy Graft runtime even when its package is installed", () => {
  const snapshot = coreFixture();
  snapshot.items.find(item => item.id === "graft")!.healthError = "O parser estrutural não está disponível.";
  expect(coreSnapshotSchema.safeParse(snapshot).success).toBe(false);
  snapshot.ready = false;
  expect(coreSnapshotSchema.safeParse(snapshot).success).toBe(true);
});

it("rejects incomplete or duplicate component snapshots instead of releasing onboarding", () => {
  const snapshot = coreFixture();
  expect(coreSnapshotSchema.safeParse({ ...snapshot, items: snapshot.items.filter(item => item.id !== "comfyui") }).success).toBe(false);
  expect(coreSnapshotSchema.safeParse({ ...snapshot, items: [...snapshot.items.slice(0, -1), snapshot.items[0]] }).success).toBe(false);
});

it("preserves historical Core snapshots with retired components", () => {
  const snapshot = coreFixture();
  const video = snapshot.items[0];
  const legacy = { ...snapshot, items: [...snapshot.items, { ...video, id: "hyperframes", name: "Hyperframes" }, { ...video, id: "audiovisual", name: "Audiovisual" }] };
  expect(coreSnapshotSchema.safeParse(legacy).success).toBe(true);
  expect(coreSnapshotSchema.safeParse({ ...snapshot, items: [...snapshot.items, legacy.items[legacy.items.length - 1]] }).success).toBe(true);
});

it("keeps legacy design snapshots readable without listing their components as active", () => {
  const snapshot = coreFixture();
  const reference = snapshot.items[0];
  for (const id of ["impeccable", "open-design"] as const) {
    const legacy = { ...snapshot, items: [...snapshot.items, { ...reference, id, name: id }] };
    expect(coreSnapshotSchema.safeParse(legacy).success).toBe(true);
    expect(activeCoreItem({ id })).toBe(false);
  }
  expect(ACTIVE_CORE_IDS).not.toContain("impeccable");
});
