const generated = crypto.randomUUID().slice(0, 8)

export function runID(): string {
  return generated
}
