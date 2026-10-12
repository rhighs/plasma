const clamp = (value: number) => Math.max(0, Math.min(1, value))

/** Ken Perlin's smootherstep: a 0..1 ramp with zero first and second derivatives at both ends. */
export const smootherstep = (value: number) => value * value * value * (value * (value * 6 - 15) + 10)

/** Fade strength at `index` behind a front moving through `head`/`tail` cells. */
export const intensityAt = (index: number, front: number, head: number, tail: number) => {
  const distance = front - index
  return distance < 0 ? smootherstep(clamp(1 + distance / head)) : smootherstep(clamp(1 - distance / tail))
}

/** Eases a 0..1 progress value in and out, leaving the middle linear. */
export const coast = (value: number) => {
  const ramp = 0.2
  if (value < ramp) return (value * value) / (2 * ramp * (1 - ramp))
  if (value > 1 - ramp) return 1 - ((1 - value) * (1 - value)) / (2 * ramp * (1 - ramp))
  return (value - ramp / 2) / (1 - ramp)
}
