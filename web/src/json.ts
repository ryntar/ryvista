/** JSON with whole numbers longer than JavaScript can count (ids of traces, for example) kept to the last digit. */
export function parse(text: string): unknown {
  if (!/\d{16}/.test(text)) return JSON.parse(text)
  const exact = (_: string, v: unknown, at?: { source?: string }) =>
    typeof v === 'number' && !Number.isSafeInteger(v) && /^-?\d+$/.test(at?.source ?? '') ? BigInt(at!.source!) : v
  return JSON.parse(text, exact as (k: string, v: unknown) => unknown)
}

const raw = (JSON as unknown as { rawJSON?: (s: string) => unknown }).rawJSON

export function write(v: unknown, space?: number): string {
  return JSON.stringify(v, (_, x: unknown) => (typeof x === 'bigint' ? (raw ? raw(String(x)) : String(x)) : x), space)
}
