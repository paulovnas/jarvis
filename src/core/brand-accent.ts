import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export const DEFAULT_BRAND_ACCENT = "#c5de78";
export const BRAND_ACCENTS = [
  ["Verde-pera", DEFAULT_BRAND_ACCENT],
  ["Azul oceano", "#79b5fa"],
  ["Turquesa", "#6dd6c6"],
  ["Lilás", "#c7a5ee"],
  ["Coral", "#f6a392"],
  ["Âmbar", "#ebbc70"],
] as const;

type Rgb = [number, number, number];
const subscribers = new Set<() => void>();
let accent = DEFAULT_BRAND_ACCENT;

export function getBrandAccent() { return accent; }

export function subscribeToBrandAccent(callback: () => void) {
  subscribers.add(callback);
  return () => { subscribers.delete(callback); };
}

function rgb(hex: string): Rgb {
  const value = Number.parseInt(hex.slice(1), 16);
  return [value >> 16, (value >> 8) & 255, value & 255];
}

function luminance(channels: Rgb) {
  const linear = (channel: number) => {
    const value = channel / 255;
    return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * linear(channels[0]) + 0.7152 * linear(channels[1]) + 0.0722 * linear(channels[2]);
}

function contrast(first: Rgb, second: Rgb) {
  const a = luminance(first) + 0.05;
  const b = luminance(second) + 0.05;
  return Math.max(a, b) / Math.min(a, b);
}

export function accentInk(hex: string) {
  return luminance(rgb(hex)) >= 0.179 ? "#000000" : "#ffffff";
}

function legibleAccent(hex: string, backdrop: string, target: number) {
  const source = rgb(hex);
  const surface = rgb(backdrop);
  if (contrast(source, surface) >= 4.5) return hex;
  for (let step = 1; step <= 20; step += 1) {
    const blend = (channel: number) => Math.round(channel + (target - channel) * step / 20);
    const candidate: Rgb = [blend(source[0]), blend(source[1]), blend(source[2])];
    if (contrast(candidate, surface) >= 4.5) {
      return `#${candidate.map(channel => channel.toString(16).padStart(2, "0")).join("")}`;
    }
  }
  return target ? "#ffffff" : "#000000";
}

export function applyBrandAccent(value: unknown) {
  if (typeof value !== "string" || !/^#[\da-f]{6}$/i.test(value)) return;
  const color = value.toLowerCase();
  const dark = legibleAccent(color, "#30312e", 255);
  const light = legibleAccent(color, "#edede9", 0);
  const style = document.documentElement.style;
  style.setProperty("--mutira-dark-accent", dark);
  style.setProperty("--mutira-dark-on-accent", accentInk(dark));
  style.setProperty("--mutira-light-accent", light);
  style.setProperty("--mutira-light-on-accent", accentInk(light));
  if (accent === color) return;
  accent = color;
  subscribers.forEach(callback => callback());
}

export async function startBrandAccentSync() {
  let changed = false;
  const unsubscribe = await listen<string>("app:accent-color", ({ payload }) => {
    changed = true;
    applyBrandAccent(payload);
  }).catch(() => undefined);
  try {
    const color = await invoke<string>("get_accent_color");
    if (!changed) applyBrandAccent(color);
  } catch {
    // The CSS fallback remains available before native preferences are ready.
  }
  return unsubscribe;
}
