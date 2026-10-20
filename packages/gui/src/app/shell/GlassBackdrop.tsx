import type { Ref } from "react"

/** Neither this layer nor its ancestors should animate; backdrop-filter composites on its own. */
export function GlassBackdrop({
  className = "popover-backdrop",
  ref,
}: {
  className?: string
  ref?: Ref<HTMLDivElement>
}) {
  return (
    <div
      ref={ref}
      aria-hidden="true"
      className={`pointer-events-none absolute inset-0 z-0 rounded-[inherit] backdrop-blur-xl ${className}`}
    />
  )
}
