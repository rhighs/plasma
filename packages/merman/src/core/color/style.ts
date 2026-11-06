export type DiagramFadeStep = 1 | 2 | 3 | 4 | 5

export const DIAGRAM_FADE_STEPS = [1, 2, 3, 4, 5] as const satisfies readonly DiagramFadeStep[]

export function numberedStyleKeys<Prefix extends string, Step extends number>(
  prefix: Prefix,
  steps: readonly Step[],
): Array<`${Prefix}${Step}`> {
  return steps.map((step) => `${prefix}${step}` as `${Prefix}${Step}`)
}
