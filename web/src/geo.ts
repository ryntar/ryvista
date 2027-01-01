/** A part of the world: the middle and the width, where the world is 1 wide and 1 high (Web Mercator, as the tiles of the database). */
export type Look = { x: number; y: number; span: number }
export type Edges = { top: number; left: number; bottom: number; right: number }

const MOST = 85.0511
/** About 40 m across the map: below that there is nothing more to tell apart. */
const LEAST = 1e-6
const clamp = (n: number, least: number, most: number) => Math.min(Math.max(n, least), most)

export function project(lon: number, lat: number): [number, number] {
  const s = Math.sin((clamp(lat, -MOST, MOST) * Math.PI) / 180)
  return [(lon + 180) / 360, clamp(0.5 - Math.log((1 + s) / (1 - s)) / (4 * Math.PI), 0, 1)]
}

export function unproject(x: number, y: number): [number, number] {
  return [x * 360 - 180, (Math.atan(Math.sinh(Math.PI * (1 - 2 * y))) * 180) / Math.PI]
}

/** Keeps the map on the world. `tall`: the height of the map for a width of 1. */
export function within(l: Look, tall: number): Look {
  const span = clamp(l.span, LEAST, Math.min(1, 1 / tall))
  const half = [span / 2, (span * tall) / 2] as const
  return { span, x: clamp(l.x, half[0], 1 - half[0]), y: clamp(l.y, half[1], 1 - half[1]) }
}

export function edges(l: Look, tall: number): Edges {
  const [left, top] = unproject(l.x - l.span / 2, Math.max(0, l.y - (l.span * tall) / 2))
  const [right, bottom] = unproject(l.x + l.span / 2, Math.min(1, l.y + (l.span * tall) / 2))
  return { top, left, bottom, right }
}

/** A look that has all of it in it, with some room around. */
export function fit(e: Edges, tall: number): Look {
  const [a, b] = project(e.left, e.top)
  const [c, d] = project(e.right, e.bottom)
  // (one place alone is shown with the land around it)
  return within({ x: (a + c) / 2, y: (b + d) / 2, span: Math.max((c - a) * 1.25, ((d - b) * 1.25) / tall, 0.004) }, tall)
}

/** How fine the tiles are, so that one is about 50 pixels wide: circles then hardly cover each other. */
export const fine = (span: number, width: number) => clamp(Math.round(Math.log2(width / 50 / span)), 0, 29)

/** The look at a tile of the database, "zoom/x/y". */
export function tile(key: string, tall: number): Look {
  const [z = 0, x = 0, y = 0] = key.split('/').map(Number)
  const size = 2 ** -z
  return within({ x: (x + 0.5) * size, y: (y + 0.5) * size, span: size * 2.5 }, tall)
}
