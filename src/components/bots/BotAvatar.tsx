import { useId, type CSSProperties } from "react";
import feltTexture from "@/assets/bot-felt.webp";
import type { BotAppearance } from "./types";
import "./bot-avatar.css";

export type BotMotion = "idle" | "thinking" | "replying" | "waiting" | "celebrating";

const colors: Record<string, string> = {
  accent: "var(--bot-color-accent)",
  blue: "var(--bot-color-blue)", green: "var(--bot-color-green)", cyan: "var(--bot-color-cyan)",
  yellow: "var(--bot-color-yellow)", purple: "var(--bot-color-purple)", red: "var(--bot-color-red)", neutral: "var(--bot-color-neutral)",
};

type Silhouette = { outline: string; face: [number, number] };

const silhouettes: Record<BotAppearance["shape"], Silhouette> = {
  round: { outline: "M51 6C76 7 94 22 94 47C94 73 76 94 51 94S7 79 7 53C7 26 26 5 51 6Z", face: [53, 51] },
  square: { outline: "M27 13C41 8 68 7 79 15C90 22 93 34 93 52C93 73 86 85 68 89C54 93 34 91 22 86C11 81 7 67 7 49C7 30 14 17 27 13Z", face: [53, 50] },
  diamond: { outline: "M33 14C43 6 56 5 66 12L86 30C97 40 97 54 89 65L68 86C58 96 45 97 34 89L13 69C3 59 4 45 12 34Z", face: [53, 50] },
  triangle: { outline: "M41 13C47 5 54 5 60 13C69 25 86 52 92 69C97 82 90 89 77 91C62 94 34 92 19 89C7 87 4 78 9 66C16 49 32 26 41 13Z", face: [52, 63] },
  hexagon: { outline: "M29 15C38 10 58 8 70 12C83 16 93 32 95 43C97 56 86 78 73 86C61 95 37 93 24 87C11 81 5 66 6 53C7 37 16 22 29 15Z", face: [53, 50] },
  star: { outline: "M45 10C48 3 55 4 59 11L67 31L88 33C96 34 98 41 92 46L76 61L80 82C82 91 75 94 68 90L50 78L32 90C25 94 18 90 20 82L24 61L8 46C2 40 5 34 12 33L34 31Z", face: [53, 52] },
  moon: { outline: "M63 8C68 8 70 12 66 16C49 33 51 56 67 66C75 71 84 72 91 68C94 66 97 69 94 75C84 91 67 97 50 94C25 90 10 71 11 49C12 26 30 8 55 7Z", face: [37, 58] },
  cloud: { outline: "M24 40C26 25 37 16 50 17C62 17 70 24 73 34C86 32 96 43 96 57C96 71 88 80 76 82C58 87 31 84 19 80C8 77 3 67 6 55C8 45 15 41 24 40Z", face: [54, 59] },
  drop: { outline: "M46 8C49 4 53 4 56 9C68 26 86 46 86 65C86 82 73 94 52 95C31 96 15 84 15 66C15 47 32 29 46 8Z", face: [53, 63] },
  flame: { outline: "M53 8C56 4 61 7 60 12C57 26 60 36 66 41C70 38 71 32 75 34C81 41 87 55 87 67C87 84 72 95 52 95C32 95 15 83 14 67C13 55 21 39 30 32C34 29 37 31 36 36C34 41 37 45 40 47C36 30 46 17 53 8Z", face: [53, 65] },
  pebble: { outline: "M17 30C29 17 50 10 70 17C88 23 97 37 93 53C89 72 72 88 48 89C29 91 10 84 6 69C2 56 6 43 17 30Z", face: [56, 51] },
  seed: { outline: "M8 57C8 36 24 28 40 28C38 20 40 11 55 7C59 6 62 9 60 13C58 19 54 23 48 28C57 28 68 30 77 37C89 47 94 63 86 78C79 92 66 96 50 94C30 93 8 78 8 57Z", face: [52, 62] },
  petal: { outline: "M45 20C51 6 67 4 75 13C81 19 83 27 81 36C91 39 97 48 95 60C93 69 85 74 76 74C75 87 66 96 54 94C46 93 39 87 36 82C27 87 15 81 10 73C3 63 8 52 18 46C12 34 19 24 29 21C35 19 41 19 45 20Z", face: [54, 53] },
  comet: { outline: "M8 72C1 69 2 63 8 60L26 49C33 44 34 38 39 28C49 8 77 4 91 22C105 40 94 66 76 73C64 78 50 76 39 83L28 90C20 96 13 91 17 85L24 76L13 75Z", face: [68, 43] },
};

const eyes: Record<BotAppearance["eyes"], string> = {
  round: "M-6 0a6 6 0 1 1 12 0a6 6 0 1 1-12 0Z",
  wide: "M-5-6a5 5 0 0 1 10 0V6a5 5 0 0 1-10 0Z",
  sleepy: "M-6-1C-2 3 2 3 6-1Q9-1 8 2C4 8-4 8-8 2Q-9-1-6-1Z",
  smiling: "M-8 2C-7-7 7-7 8 2Q8 6 5 4C2-1-2-1-5 4Q-8 6-8 2Z",
  focused: "M-6-6Q-6-11-1-9L4-7Q6-6 6-3V6a5 5 0 0 1-10 0Z",
};

function veryLightFelt(color: string) {
  const [red, green, blue] = [1, 3, 5].map(offset => Number.parseInt(color.slice(offset, offset + 2), 16));
  return red * 0.299 + green * 0.587 + blue * 0.114 > 212;
}

export function BotAvatar({ appearance, size = "normal", motion }: { appearance: BotAppearance; size?: "small" | "normal" | "large"; motion?: BotMotion }) {
  const id = `felt-${useId().replace(/[^a-z0-9_-]/gi, "")}`;
  const ref = (part: string) => `url(#${id}-${part})`;
  const customColor = /^#[\da-f]{6}$/i.test(appearance.color) ? appearance.color : undefined;
  const silhouette = silhouettes[appearance.shape];
  const [x, y] = silhouette.face;
  const eye = eyes[appearance.eyes];
  const darkEyes = customColor && veryLightFelt(customColor);
  const eyeColor = appearance.color === "accent" ? "var(--primary-foreground)" : darkEyes ? "var(--background)" : "var(--bot-eye-ivory)";
  const fuzzyEdge = size === "large";
  const restDelay = [...id].reduce((phase, character) => (phase * 33 + character.charCodeAt(0)) % 1_000, 0);
  const style = {
    color: customColor ?? colors[appearance.color] ?? colors.cyan,
    "--bot-rest-delay": `-${restDelay * 6}ms`,
    "--bot-thinking-delay": `-${restDelay * 2}ms`,
  } as CSSProperties;
  return <span aria-hidden="true" data-motion={motion} data-shape={appearance.shape} data-color={appearance.color} data-eyes={appearance.eyes} className={`bot-avatar relative inline-flex shrink-0 items-center justify-center transition-colors motion-reduce:transition-none ${size === "large" ? "size-24" : size === "small" ? "size-6" : "size-8"}`} style={style}>
    <svg className="bot-avatar-figure size-full overflow-visible" viewBox="0 0 100 100" focusable="false">
      <defs>
        <clipPath id={`${id}-cut`}><path d={silhouette.outline} /></clipPath>
        <linearGradient id={`${id}-body`} x1="0.21" y1="0" x2="0.63" y2="1">
          <stop stopColor="color-mix(in oklab, currentColor 88%, white)" />
          <stop offset="0.27" stopColor="currentColor" />
          <stop offset="0.72" stopColor="color-mix(in oklab, currentColor 84%, black)" />
          <stop offset="1" stopColor="color-mix(in oklab, currentColor 58%, black)" />
        </linearGradient>
        <mask id={`${id}-nap`} maskUnits="userSpaceOnUse" x="0" y="0" width="100" height="100">
          <image href={feltTexture} x="-5" y="-5" width="110" height="110" className="bot-avatar-felt" />
        </mask>
        <radialGradient id={`${id}-light`} cx="0.29" cy="0.21" r="0.73">
          <stop stopColor="white" stopOpacity="0.20" />
          <stop offset="1" stopColor="white" stopOpacity="0" />
        </radialGradient>
        <linearGradient id={`${id}-eyes`} x1="0" y1="0" x2="0.3" y2="1">
          <stop stopColor={eyeColor} />
          <stop offset="1" stopColor={`color-mix(in srgb, ${eyeColor} 86%, var(--tone-yellow))`} />
        </linearGradient>
        {fuzzyEdge && <filter id={`${id}-fibers`} x="-8%" y="-8%" width="116%" height="116%" colorInterpolationFilters="sRGB">
          <feTurbulence type="fractalNoise" baseFrequency="0.69" numOctaves={2} seed={21} result="nap" />
          <feDisplacementMap in="SourceGraphic" in2="nap" scale="4" xChannelSelector="R" yChannelSelector="G" />
        </filter>}
      </defs>
      <g className="isolate">
        {fuzzyEdge && <path d={silhouette.outline} fill={ref("body")} stroke={ref("body")} strokeWidth="2.4" filter={ref("fibers")} />}
        <path d={silhouette.outline} fill={ref("body")} />
        <g clipPath={ref("cut")}>
          <path d={silhouette.outline} fill={ref("light")} />
          <path d={silhouette.outline} fill="white" opacity=".29" mask={ref("nap")} />
        </g>
      </g>
      <g transform={`translate(${x} ${y}) rotate(-9)`}>
        <g className="bot-avatar-eyes" fill={ref("eyes")}>
          <path d={eye} transform="translate(-9 0)" />
          <path d={eye} transform="translate(9 0)" />
        </g>
      </g>
    </svg>
  </span>;
}
