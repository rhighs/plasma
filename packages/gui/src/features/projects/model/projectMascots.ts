/** 8×8 mascots shown in place of a project's color dot; `#` takes the project color, `.` is transparent. */
const GRID = 8

type MascotRows = readonly string[]

export type ProjectMascot = {
  name: string
  rest: MascotRows
  talk: MascotRows
  /** SVG path data over an 8×8 viewBox, one per frame. */
  restPath: string
  talkPath: string
}

const REST: Record<string, MascotRows> = {
  wisp: ["...##...", "..####..", ".######.", ".#.##.#.", ".######.", ".######.", "..####..", "...##..."],
  prism: ["..####..", ".######.", "########", "##.##.##", "########", ".######.", "..####..", "...##..."],
  node: ["...##...", "...##...", "########", "#.####.#", "########", "########", ".#.##.#.", ".#....#."],
  tile: [".######.", "########", "#.####.#", "########", "########", "###..###", "########", ".######."],
  sprout: ["##....##", ".##..##.", "..####..", ".######.", "##.##.##", ".######.", "..####..", "...##..."],
  orbit: ["..####..", ".######.", ".#.##.#.", ".######.", "########", "..####..", "...##...", "........"],
  kite: ["...##...", "...##...", "..####..", "..#..#..", ".######.", "########", "...##...", "..#..#.."],
  pebble: ["........", "..####..", ".######.", "########", "##.##.##", "########", ".######.", "..#..#.."],
  cloud: ["........", "..###...", ".#####.#", "########", "#.####.#", "########", ".######.", "........"],
  lens: ["..####..", ".######.", "########", "###..###", "########", ".######.", ".#.##.#.", "#......#"],
}

const TALK: Record<string, MascotRows> = {
  wisp: ["..##....", "..####..", ".######.", ".#.##.#.", ".######.", ".######.", "..####..", "....##.."],
  prism: ["..####..", ".######.", "########", "##.##.##", "###..###", ".######.", "..####..", "..#..#.."],
  node: ["..##....", "...##...", "########", "#.####.#", "########", "########", "..#..#..", ".#....#."],
  tile: [".######.", "########", "#.####.#", "########", "########", "########", "###..###", ".######."],
  sprout: [".#....#.", "##....##", "..####..", ".######.", "##.##.##", ".######.", "..####..", "...##..."],
  orbit: ["..####..", ".######.", ".#.##.#.", ".######.", "########", "..####..", "..#..#..", "........"],
  kite: ["...##...", "...##...", "..####..", "..#..#..", ".######.", "########", "..##....", "...#.#.."],
  pebble: ["........", "..####..", ".######.", "########", "##.##.##", "########", ".######.", ".#....#."],
  cloud: ["........", "..###...", ".#####.#", "########", "#.####.#", "########", ".######.", "..#..#.."],
  lens: ["..####..", ".######.", "########", "###..###", "########", ".######.", "..#..#..", ".#....#."],
}

const LEGACY: Record<string, string> = {
  invader: "node",
  ghost: "wisp",
  robot: "tile",
  cat: "sprout",
  skull: "lens",
  crab: "orbit",
  mushroom: "cloud",
  rocket: "kite",
  dino: "pebble",
  frog: "prism",
}

/** Merges each row's filled runs into one rect so the path stays short. */
export function mascotPath(rows: MascotRows): string {
  let path = ""
  rows.forEach((row, y) => {
    let x = 0
    while (x < row.length) {
      if (row[x] !== "#") {
        x += 1
        continue
      }
      let run = 1
      while (row[x + run] === "#") run += 1
      path += `M${x} ${y}h${run}v1h-${run}z`
      x += run
    }
  })
  return path
}

export const PROJECT_MASCOTS: readonly ProjectMascot[] = Object.entries(REST).map(([name, rest]) => ({
  name,
  rest,
  talk: TALK[name],
  restPath: mascotPath(rest),
  talkPath: mascotPath(TALK[name]),
}))

export const MASCOT_GRID = GRID

export function findMascot(name: string | null | undefined): ProjectMascot | undefined {
  if (!name) return undefined
  const id = LEGACY[name] ?? name
  return PROJECT_MASCOTS.find((mascot) => mascot.name === id)
}

/** Stable per-project pick; uses a different hash mix than the color so mascot and color vary independently. */
export function projectMascot(project: string, name?: string | null): ProjectMascot {
  const chosen = findMascot(name)
  if (chosen) return chosen

  let hash = 0
  for (let i = 0; i < project.length; i++) {
    hash = (hash * 131 + project.charCodeAt(i)) >>> 0
  }
  return PROJECT_MASCOTS[hash % PROJECT_MASCOTS.length]
}
