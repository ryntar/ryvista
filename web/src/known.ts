import { useEffect, useState } from 'preact/hooks'
import { api } from './api.ts'
import { withComputed, type Computed } from './computed.ts'
import { readFields, type Field } from './fields.ts'

/** The fields of the indices that panels of one dashboard look at, each asked for once. */
export class Known {
  private all = new Map<string, Promise<Field[]>>()
  private db: string
  private computed: Computed[]
  constructor(db: string, index: string, fields: Field[], computed: Computed[]) {
    this.db = db
    this.computed = computed
    this.all.set(index, Promise.resolve(fields))
  }
  of(index: string): Promise<Field[]> {
    let found = this.all.get(index)
    if (!found) {
      found = api.fields(this.db, index).then(c => withComputed(readFields(c), this.computed))
      // (a failure is not kept)
      found.catch(() => this.all.delete(index))
      this.all.set(index, found)
    }
    return found
  }
}

export function useFields(known: Known, index: string, own: Field[], ownIndex: string): { fields: Field[] | null; error: string } {
  const [got, setGot] = useState<{ index: string; fields: Field[] | null; error: string }>({ index: '', fields: null, error: '' })
  useEffect(() => {
    if (index === ownIndex) return
    let gone = false
    known.of(index).then(fields => gone || setGot({ index, fields, error: '' }), e => gone || setGot({ index, fields: null, error: (e as Error).message }))
    return () => { gone = true }
  }, [known, index, ownIndex])
  return index === ownIndex ? { fields: own, error: '' } : got.index === index ? got : { fields: null, error: '' }
}
