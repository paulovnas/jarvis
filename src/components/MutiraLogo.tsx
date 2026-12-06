import type { ComponentProps } from "react";
import { cn } from "@/lib/utils";

const mark = <g className="text-primary" fill="currentColor">
  <rect width="17" height="48" rx="8.5" />
  <path d="M 27 10 L 38 23 L 49 10" fill="none" stroke="currentColor" strokeWidth="16" strokeLinecap="round" strokeLinejoin="round" />
  <rect x="59" width="17" height="48" rx="8.5" />
</g>;

export function MutiraLogo({ variant = "mark", className = "size-6", alt = "", ...props }: ComponentProps<"svg"> & { variant?: "horizontal" | "mark" | "symbol" | "icon"; alt?: string }) {
  const horizontal = variant === "horizontal";
  const tile = variant === "icon";
  return <svg viewBox={horizontal ? "0 0 208 48" : tile ? "0 0 96 96" : "0 0 76 48"}
    role={alt ? "img" : undefined} aria-label={alt || undefined} aria-hidden={!alt || undefined} focusable="false"
    className={cn("shrink-0 select-none", className)} {...props}>
    {tile ? <><rect width="96" height="96" rx="23" className="fill-secondary" /><g transform="translate(14 26) scale(.895)">{mark}</g></> : mark}
    {horizontal && <text x="88" y="37" fontSize="38" fontWeight="700" letterSpacing="-1" className="fill-foreground font-sans">Mutira</text>}
  </svg>;
}
