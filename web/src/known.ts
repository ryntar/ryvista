import { useEffect, useState } from 'preact/hooks'
import { api, Refused } from './api.ts'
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

/** `turn`: another number asks again, when the last answer was an error. */
export function useFields(known: Known, index: string, own: Field[], ownIndex: string, turn = 0, onSignIn?: () => void): { fields: Field[] | null; error: string } {
  const [got, setGot] = useState<{ index: string; fields: Field[] | null; error: string }>({ index: '', fields: null, error: '' })
  const [asked, setAsked] = useState(turn)
  useEffect(() => { if (got.error) setAsked(turn) }, [turn])
  useEffect(() => {
    if (index === ownIndex) return
    let gone = false
    known.of(index).then(fields => gone || setGot({ index, fields, error: '' }), e => {
      if (gone) return
      if (e instanceof Refused && e.status === 401) onSignIn?.()
      setGot({ index, fields: null, error: (e as Error).message })
    })
    return () => { gone = true }
  }, [known, index, ownIndex, asked])
  return index === ownIndex ? { fields: own, error: '' } : got.index === index ? got : { fields: null, error: '' }
}
