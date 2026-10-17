import claude from "../../../assets/providers/claude.svg";
import codex from "../../../assets/providers/codex.svg";
import type { HarnessId } from "../model/session";

export const HARNESS_ICONS: Record<HarnessId, string> = {
  claude,
  codex,
  supercode: "/supercode.svg",
};

/** White marks that must follow `currentColor` so they stay visible in light mode. */
export const MONOCHROME_HARNESSES = new Set<HarnessId>([]);

/** Supercode's mark: a terminal prompt, drawn inline like the others. */
export function SupercodeMark({ className = "size-3.5" }: { className?: string }) {
  return (
    <svg
      viewBox="192 192 640 640"
      fill="none"
      stroke="currentColor"
      strokeWidth="88"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
      className={`block ${className}`}
    >
      <path d="m300 310 224 202-224 202" />
      <path d="M572 714h180" />
    </svg>
  );
}

export function HarnessIcon({
  harness,
  className = "size-3.5",
}: {
  harness: HarnessId;
  className?: string;
}) {
  if (harness === "supercode") {
    return <SupercodeMark className={className} />;
  }
  return (
    <img
      src={HARNESS_ICONS[harness]}
      alt=""
      draggable={false}
      className={`block object-contain ${className}`}
    />
  );
}
