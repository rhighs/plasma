import type { ReactNode } from "react";
import claude from "../../../assets/providers/claude.svg";
import codex from "../../../assets/providers/codex.svg";
import type { HarnessId } from "../model/session";

export const HARNESS_ICONS: Record<HarnessId, string> = {
  claude,
  codex,
  supercode: codex,
};

/** White marks that must follow `currentColor` so they stay visible in light mode. */
export const MONOCHROME_HARNESSES = new Set<HarnessId>([]);

/** Supercode's mark: a terminal prompt, drawn inline like the others. */
export function SupercodeMark({ className = "size-3.5" }: { className?: string }) {
  return (
    <MonoIcon className={className} viewBox="0 0 29 29">
      <path d="M4 5.5 13.5 14.5 4 23.5 7.5 23.5 17 14.5 7.5 5.5Z" />
      <path d="M15 21.5H25V24.5H15Z" />
    </MonoIcon>
  );
}

function MonoIcon({
  className,
  children,
  viewBox = "-4 -4 37 37",
}: {
  className: string;
  children: ReactNode;
  viewBox?: string;
}) {
  return (
    <svg
      viewBox={viewBox}
      fill="currentColor"
      aria-hidden
      className={`block ${className}`}
    >
      {children}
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
