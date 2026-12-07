import { z } from "zod";
import { claudeProviderPreferencesSchema, museProviderPreferencesSchema } from "./executors";
import { modelChoiceSchema } from "./workflow-catalog";

export const sleepModes = {
  off: "Desligado",
  active: "Enquanto houver agentes/chats ativos",
  open: "Enquanto o Mutira estiver aberto",
} as const;

export const responseLanguageValues = ["pt-BR", "en", "es", "fr", "de", "it", "ja", "zh-CN"] as const;
export const closeBehaviors = { tray: "Minimizar na bandeja", exit: "Encerrar" } as const;
export const responseLanguages: Record<(typeof responseLanguageValues)[number], string> = {
  "pt-BR": "Português (Brasil)",
  en: "English",
  es: "Español",
  fr: "Français",
  de: "Deutsch",
  it: "Italiano",
  ja: "日本語",
  "zh-CN": "简体中文",
};

export const DEFAULT_TERMINAL_PREFERENCES = {
  shell: null,
  arguments: [] as string[],
  fontFamily: null,
  fontSize: 13,
};

export const terminalPreferencesSchema = z.object({
  shell: z.string().min(1).max(4096).nullable(),
  arguments: z.array(z.string().min(1).max(512)).max(16),
  fontFamily: z.string().min(1).max(160).nullable(),
  fontSize: z.number().int().min(9).max(32),
});

export const browserApplications = { chrome: "Google Chrome", edge: "Microsoft Edge", brave: "Brave", chromium: "Chromium", firefox: "Mozilla Firefox" } as const;
export const browserPreferencesSchema = z.object({ mode: z.enum(["embedded", "extension"]).default("embedded"), application: z.enum(["chrome", "edge", "brave", "chromium", "firefox"]).default("chrome") });
export const DEFAULT_BROWSER_PREFERENCES = browserPreferencesSchema.parse({});
export type BrowserPreferences = z.infer<typeof browserPreferencesSchema>;

export const operationModes = { supervised: "Supervisionado", yolo: "YOLO" } as const;
export const chatSendModes = { queued: "Em fila", instant: "Instantâneo" } as const;
export type ChatSendMode = keyof typeof chatSendModes;

export const systemSnapshotSchema = z.object({
  preferences: z.object({
    operationMode: z.enum(["supervised", "yolo"]).optional(),
    userDisplayName: z.string().max(120).optional(),
    preventSleep: z.enum(["off", "active", "open"]),
    closeBehavior: z.enum(["tray", "exit"]).default("tray"),
    notifications: z.boolean(),
    companionEnabled: z.boolean().default(false),
    askUserTimeoutSeconds: z.number().int().min(1).max(3600),
    responseLanguage: z.enum(responseLanguageValues).default("pt-BR"),
    chatSendMode: z.enum(["queued", "instant"]).default("queued"),
    chatTitleModel: modelChoiceSchema.nullish(),
    promptRefinementModel: modelChoiceSchema.nullish(),
    messagePredictionsEnabled: z.boolean().default(true),
    messagePredictionModel: modelChoiceSchema.nullish(),
    terminal: terminalPreferencesSchema.default(DEFAULT_TERMINAL_PREFERENCES),
    browser: browserPreferencesSchema.default(DEFAULT_BROWSER_PREFERENCES),
    computerUseMode: z.enum(["manual", "yolo"]).optional(),
    claude: claudeProviderPreferencesSchema.optional(),
    muse: museProviderPreferencesSchema.optional(),
  }),
  sleepInhibited: z.boolean(),
  sleepError: z.string().nullable(),
  notificationError: z.string().nullable(),
  companionSupported: z.boolean().default(false),
  traySupported: z.boolean().default(false),
  companionError: z.string().nullable().default(null),
  availableTerminalShells: z.array(z.string()).default([]),
  availableTerminalFonts: z.array(z.string()).default([]),
  resolvedTerminalShell: z.string().nullable().default(null),
  terminalError: z.string().nullable().default(null),
  terminalFontError: z.string().nullable().default(null),
});
export type SystemSnapshot = z.infer<typeof systemSnapshotSchema>;
export type SystemPreferences = SystemSnapshot["preferences"];
export type TerminalPreferences = SystemPreferences["terminal"];

export const TERMINAL_FONT_PRIORITY = [
  "MesloLGS NF",
  "MesloLGS Nerd Font Mono",
  "NotoSansM Nerd Font Mono",
  "NotoMono Nerd Font Mono",
  "JetBrainsMono Nerd Font",
  "CaskaydiaCove Nerd Font Mono",
  "Hack Nerd Font Mono",
  "FiraCode Nerd Font",
  "JetBrains Mono",
] as const;

export const AUTOMATIC_TERMINAL_FONT_STACK = TERMINAL_FONT_PRIORITY.map(font => `"${font}"`).join(", ") + ", monospace";

export function resolveTerminalFont(font: string | null, available: string[]): string | null {
  if (font) return available.find(candidate => candidate.toLocaleLowerCase() === font.toLocaleLowerCase()) ?? font;
  for (const preferred of TERMINAL_FONT_PRIORITY) {
    const installed = available.find(candidate => candidate.toLocaleLowerCase() === preferred.toLocaleLowerCase());
    if (installed) return installed;
  }
  return available.find(candidate => /nerd font/i.test(candidate)) ?? available[0] ?? null;
}

export function terminalFontFamily(font: string | null): string {
  if (!font) return AUTOMATIC_TERMINAL_FONT_STACK;
  const escaped = font.replace(/\\/g, "\\\\").replace(/"/g, '\\"');
  return `"${escaped}", "JetBrains Mono", monospace`;
}
