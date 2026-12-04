import { expect, it } from "vitest";
import { activeCoreItem, coreSnapshotSchema } from "./core-components";
import { coreFixture } from "@/test/core-fixtures";

it("accepts a ready Core without video and ignores legacy video installations", () => {
  const snapshot = coreFixture();
  const legacy = { ...snapshot.items[0], id: "openmontage", name: "OpenMontage", installed: false, configured: false };
  expect(coreSnapshotSchema.safeParse(snapshot).success).toBe(true);
  expect(coreSnapshotSchema.safeParse({ ...snapshot, items: [...snapshot.items, legacy] }).success).toBe(true);
  expect(activeCoreItem({ id: "openmontage" })).toBe(false);
  expect(activeCoreItem({ id: "hyperframes" })).toBe(false);
  expect(activeCoreItem({ id: "audiovisual" })).toBe(false);
  expect(activeCoreItem({ id: "comfyui" })).toBe(true);
});
