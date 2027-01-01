import type { Managed } from './api.ts'

type Policy = Managed['policies'][string]
/** Whether it begins a new index from time to time. That works only for a data stream, or a name with one index that is written to. */
export const rolls = (p: Policy) => Object.values(p.policy.phases).some(x => !!x?.actions && 'rollover' in x.actions)
/** A policy this form can show as a whole. Others have steps that would be lost. */
export function simple(p: Policy) {
  const { phases, ...about } = p.policy
  const { hot, delete: gone, ...rest } = phases
  const { rollover, ...more } = (hot?.actions ?? {}) as { rollover?: Record<string, string>; [k: string]: unknown }
  const { max_age = '', max_primary_shard_size = '', ...other } = rollover ?? {}
  const days = /^(\d+)d$/.exec(gone?.min_age ?? '')?.[1]
  const age = /^(\d+)d$/.exec(max_age)?.[1] ?? ''
  const gb = /^(\d+)gb$/.exec(max_primary_shard_size)?.[1] ?? ''
  const { delete: last, ...first } = (gone?.actions ?? {}) as { delete?: { delete_searchable_snapshot?: boolean }; [k: string]: unknown }
  const { delete_searchable_snapshot: all = true, ...strange } = last ?? {}
  const plain = !!last && all && /^0?(ms|s|m|h|d)?$/.test(hot?.min_age ?? '') && [about, rest, more, other, first, strange].every(x => !Object.keys(x).length) && !!age === !!max_age && !!gb === !!max_primary_shard_size
  return days && plain ? { days, age, gb } : null
}
