import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { project } from './src/geo.ts'

type Arcs = (number | Arcs)[]
type Topology = { transform: { scale: [number, number]; translate: [number, number] }; arcs: [number, number][][]; objects: Record<string, { geometries: { arcs?: Arcs }[] }> }

/** The steps of the grid the lines are drawn on: one is about 600 m. */
const GRID = 65_536

type Point = readonly [number, number]
/** A ring that goes over the line where east becomes west falls into parts, one for each side. */
function cut(ring: Point[]): Point[][] {
  const over = (i: number) => Math.abs(ring[i]![0] - ring[(i + ring.length - 1) % ring.length]![0]) > GRID / 2
  const first = ring.findIndex((_, i) => over(i))
  if (first < 0) return [ring]
  const parts: Point[][] = []
  ring.forEach((_, n) => {
    const i = (first + n) % ring.length
    if (over(i)) parts.push([])
    parts.at(-1)!.push(ring[i]!)
  })
  // each part ends on the line itself; the one around the pole goes down to the edge of the map
  return parts.map(part => {
    const [a, b] = [part[0]!, part.at(-1)!]
    const side = (p: Point) => (p[0] > GRID / 2 ? GRID : 0)
    return parts.length % 2 ? [[side(a), GRID], [side(a), a[1]], ...part, [side(b), b[1]], [side(b), GRID]] : [[side(a), a[1]], ...part, [side(b), b[1]]]
  })
}

/** Land and the borders of countries from Natural Earth (public domain), as two lines for an SVG: the program brings its map along. */
export function world(): string {
  const path = createRequire(import.meta.url).resolve('world-atlas/countries-50m.json')
  const t = JSON.parse(readFileSync(path, 'utf8')) as Topology
  const arcs = t.arcs.map(arc => {
    let [x, y] = [0, 0]
    const points = arc.map(([dx, dy]) => {
      x += dx; y += dy
      const [px, py] = project(x * t.transform.scale[0] + t.transform.translate[0], y * t.transform.scale[1] + t.transform.translate[1])
      return [Math.round(px * GRID), Math.round(py * GRID)] as const
    })
    return points.filter((p, i) => i === 0 || p[0] !== points[i - 1]![0] || p[1] !== points[i - 1]![1])
  })
  const line = (points: (readonly [number, number])[], close: boolean) => {
    let [x, y] = points[0]!
    let out = `M${x} ${y}l`
    points.slice(1).forEach(([px, py], i) => { out += `${i && px - x >= 0 ? ' ' : ''}${px - x}${py - y < 0 ? '' : ' '}${py - y}`; x = px; y = py })
    return out + (close ? 'z' : '')
  }
  const rings = (a: Arcs): number[][] => (typeof a[0] === 'number' ? [a as number[]] : (a as Arcs[]).flatMap(rings))
  const land = t.objects.land!.geometries.flatMap(g => rings(g.arcs ?? [])).map(ring => {
    const points = ring.flatMap(i => (i < 0 ? [...arcs[~i]!].reverse() : arcs[i]!))
    return points.length > 3 ? cut(points).map(part => line(part, true)).join('') : ''
  })
  // a line that two countries share
  const seen = new Map<number, number>()
  for (const g of t.objects.countries!.geometries) for (const i of new Set(rings(g.arcs ?? []).flat().map(i => (i < 0 ? ~i : i)))) seen.set(i, (seen.get(i) ?? 0) + 1)
  const borders = [...seen].filter(([, n]) => n > 1).map(([i]) => arcs[i]!).filter(a => a.length > 1).map(a => line(a, false))
  return JSON.stringify({ grid: GRID, land: land.join(''), borders: borders.join('') })
}
