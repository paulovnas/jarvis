const textTones = new Map([
  ["accent", "var(--bot-color-accent)"],
  ["blue", "var(--tone-blue)"],
  ["green", "var(--tone-green)"],
  ["cyan", "var(--tone-cyan)"],
  ["yellow", "var(--tone-yellow)"],
  ["purple", "var(--tone-purple)"],
  ["red", "var(--tone-red)"],
  ["neutral", "var(--muted-foreground)"],
]);

export function botColors(color: string) {
  const custom = /^#[\da-f]{6}$/i.test(color);
  const tone = textTones.get(color);
  const fill = custom ? color : tone ? `var(--bot-color-${color})` : "var(--bot-color-cyan)";
  const textTone = custom ? fill : tone ?? "var(--tone-cyan)";
  // Custom colors can sit at either end of the contrast range in either theme.
  const weight = custom ? 28 : color === "accent" ? 75 : 84;
  return { fill, text: `color-mix(in srgb, ${textTone} ${weight}%, var(--foreground))`, custom };
}
