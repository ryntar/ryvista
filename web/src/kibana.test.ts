import assert from 'node:assert/strict'
import test from 'node:test'
import type { Field } from './fields.ts'
import { bring, formula, isKibana, rangeOf, readExport, settle } from './kibana.ts'
import { EMPTY, missing, PANELS, type Panel } from './panels.ts'
import { decodeView, encodeView } from './view.ts'

type J = Record<string, unknown>
const s = JSON.stringify
const view = { id: 'dv', type: 'index-pattern', attributes: { title: 'logs-*', timeFieldName: '@timestamp' }, references: [] }
const grid = (w: number, y: number, x = 0) => ({ w, h: 10, x, y, i: `p${y}-${x}` })
const lens = (id: string, type: string, columns: J, visualization: J, more: J = {}) => ({
  type: 'lens', panelIndex: id, title: id, gridData: grid(24, 0), embeddableConfig: {
    attributes: { visualizationType: type, references: [{ type: 'index-pattern', id: 'dv', name: 'indexpattern-datasource-layer-L' }],
      state: { query: { query: '', language: 'kuery' }, filters: [], datasourceStates: { formBased: { layers: { L: { columns } } } }, visualization: { layerId: 'L', ...visualization }, ...more } } },
})
const board = (panels: unknown[], more: J = {}, references: unknown[] = []) => ({ id: 'd', type: 'dashboard', attributes: { title: 'Board', panelsJSON: s(panels), ...more }, references })
const old = (id: string, visState: J, source: J = {}) => ({ id, type: 'visualization', attributes: { title: id, visState: s(visState), kibanaSavedObjectMeta: { searchSourceJSON: s({ query: { query: '', language: 'kuery' }, filter: [], indexRefName: 'kibanaSavedObjectMeta.searchSourceJSON.index', ...source }) } }, references: [{ name: 'kibanaSavedObjectMeta.searchSourceJSON.index', type: 'index-pattern', id: 'dv' }] })
/** The one dashboard of a file, and only what is not usual in its panels. */
const read = (...things: unknown[]) => {
  const got = bring(readExport([...things, { exportedCount: 1 }].map(t => s(t)).join('\n')))
  const d = got.dashboards[0]!
  const panels = d.view.panels.map(p => Object.fromEntries(Object.entries(p).filter(([k, v]) => s(v) !== s(EMPTY[k as keyof Panel]))))
  // what comes over has to be a whole panel, which an address can hold
  assert.deepEqual(d.view.panels.map(missing).filter(Boolean), [])
  assert.deepEqual(decodeView(encodeView(d.view)), d.view)
  return { ...got, d, panels, lost: d.notes.filter(n => n.lost).map(n => `${n.panel}: ${n.text}`), said: d.notes.filter(n => !n.lost).map(n => n.text) }
}
const count = { operationType: 'count', sourceField: '___records___', label: 'Count' }
const date = { operationType: 'date_histogram', sourceField: '@timestamp', isBucketed: true }
const terms = (sourceField: string, size = 5) => ({ operationType: 'terms', sourceField, isBucketed: true, params: { size, orderDirection: 'desc', orderBy: { type: 'column' } } })

test('a file of Kibana is known by its first line', () => {
  assert.ok(isKibana(s(view)) && isKibana(`${s(board([]))}\n{"exportedCount":1}`))
  for (const other of ['', 'a,b\n1,2', '{"type":"dashboard","message":"x"}', '{"id":"1","type":"error","attributes":{}}', '[1]']) assert.ok(!isKibana(other), other)
})

test('charts of Lens', () => {
  const xy = (seriesType: string, more: J) => ({ layers: [{ layerId: 'L', layerType: 'data', seriesType, ...more }] })
  const { panels, d, lost, said } = read(view, board([
    lens('over time', 'lnsXY', { a: date, b: terms('service.name'), c: count }, xy('bar_stacked', { xAccessor: 'a', splitAccessor: 'b', accessors: ['c'] })),
    lens('two', 'lnsXY', { a: date, c: { operationType: 'average', sourceField: 'ms' }, e: { operationType: 'percentile', sourceField: 'ms', params: { percentile: 95 }, label: 'Slow', customLabel: true } }, xy('line', { xAccessor: 'a', accessors: ['c', 'e'] })),
    lens('last week', 'lnsXY', { a: date, c: count, e: { ...count, timeShift: '1w' } }, xy('area', { xAccessor: 'a', accessors: ['c', 'e'] })),
    lens('values', 'lnsXY', { b: terms('host', 20), c: count }, xy('bar_horizontal', { xAccessor: 'b', accessors: ['c'] })),
    lens('side', 'lnsXY', { b: terms('host'), g: terms('level'), c: count }, xy('bar', { xAccessor: 'b', splitAccessors: ['g'], accessors: ['c'] })),
    lens('share', 'lnsPie', { b: terms('level'), c: count }, { layers: [{ layerId: 'L', primaryGroups: ['b'], metrics: ['c'] }], shape: 'donut' }),
    lens('errors', 'lnsMetric', { c: { operationType: 'formula', label: 'x', params: { formula: "count(kql='level: error') / count()" } } }, { metricAccessor: 'c' }),
    lens('only', 'lnsLegacyMetric', { c: { operationType: 'sum', sourceField: 'http.bytes', filter: { query: 'status >= 500', language: 'kuery' } } }, { accessor: 'c' }),
    lens('rows', 'lnsDatatable', { b: terms('host'), c: count, e: { operationType: 'unique_count', sourceField: 'user' } }, { columns: [{ columnId: 'b' }, { columnId: 'c' }, { columnId: 'e' }] }),
    lens('heat', 'lnsHeatmap', { a: date, b: terms('host'), c: count }, { xAccessor: 'a', yAccessor: 'b', valueAccessor: 'c' }),
    lens('codes', 'lnsXY', { a: date, b: { operationType: 'filters', isBucketed: true, params: { filters: [{ input: { query: 'status < 400', language: 'kuery' }, label: 'good' }, { input: { query: 'status >= 400', language: 'kuery' }, label: '' }] } }, c: count }, xy('bar_stacked', { xAccessor: 'a', splitAccessor: 'b', accessors: ['c'] })),
    lens('average', 'lnsMetric', { c: { operationType: 'moving_average', label: 'x' } }, { metricAccessor: 'c' }),
    lens('ranges', 'lnsPie', { b: { operationType: 'range', isBucketed: true }, c: count }, { layers: [{ layerId: 'L', primaryGroups: ['b'], metrics: ['c'] }] }),
  ]))
  assert.equal(d.view.index, 'logs-*')
  assert.deepEqual(panels, [
    { kind: 'bars', title: 'over time', by: 'service.name', width: 2 },
    { kind: 'line', title: 'two: Average of ms', op: 'avg', field: 'ms', width: 2 },
    { kind: 'line', title: 'two: Slow', op: 'p95', field: 'ms', width: 2 },
    { kind: 'line', title: 'last week', width: 2, before: 'week' },
    { kind: 'top', title: 'values', by: 'host', width: 2, rows: 25 },
    { kind: 'table', title: 'side', by: 'host', and: 'level', width: 2, rows: 5 },
    { kind: 'pie', title: 'share', by: 'level', width: 2 },
    { title: 'errors', op: 'formula', field: "count(kql='level: error') / count()", width: 2 },
    { title: 'only', op: 'formula', field: 'sum(http.bytes, status >= 500)', width: 2 },
    { kind: 'table', title: 'rows', by: 'host', more: [{ op: 'unique', field: 'user' }], width: 2, rows: 5 },
    { kind: 'heat', title: 'heat', by: 'host', width: 2 },
    { kind: 'bars', title: 'codes: good', query: 'status < 400', width: 2 },
    { kind: 'bars', title: 'codes: status >= 400', query: 'status >= 400', width: 2 },
  ])
  assert.deepEqual([d.of, d.kept], [13, 11])
  assert.match(lost.join('\n'), /^average: It shows a moving average.*\nranges: It counts by ranges/)
  assert.ok(said.some(t => /2 numbers in one chart/.test(t)) && said.some(t => /split by 2 filters/.test(t)))
})

test('the older editors', () => {
  const agg = (type: string, schema: string, params: J = {}) => ({ enabled: true, type, schema, params })
  const tsvb = (params: J) => ({ type: 'metrics', params: { index_pattern: 'metrics-*', ...params } })
  const things = [
    old('lines', { type: 'line', aggs: [agg('avg', 'metric', { field: 'ms' }), agg('terms', 'group', { field: 'host' }), agg('date_histogram', 'segment')] }),
    old('percent', { type: 'metric', aggs: [agg('percentiles', 'metric', { field: 'ms', percents: [50, 90] })] }),
    old('cloud', { type: 'tagcloud', aggs: [agg('count', 'metric'), agg('terms', 'segment', { field: 'tag', size: 50 })] }),
    old('note', { type: 'markdown', params: { markdown: '**Hello**' } }),
    old('ratio', tsvb({ type: 'timeseries', series: [{ split_mode: 'terms', terms_field: 'host', metrics: [{ type: 'filter_ratio', metric_agg: 'count', numerator: { query: 'a: 1' }, denominator: { query: '*' } }] }] })),
    old('sum', tsvb({ type: 'metric', time_range_mode: 'entire_time_range', series: [{ split_mode: 'filter', filter: { query: 'a: 1' }, metrics: [{ type: 'sum', field: 'x' }] }] })),
    old('rate', tsvb({ series: [{ metrics: [{ type: 'max', field: 'x' }, { type: 'derivative' }] }] })),
    old('vega', { type: 'vega' }),
    old('pick', { type: 'input_control_vis', params: { controls: [{ fieldName: 'region' }] } }),
  ]
  const { panels, d, lost } = read(view, ...things, board(things.map((_, i) => ({ panelRefName: `panel_${i}`, panelIndex: String(i), gridData: grid(12, i) })), {}, things.map((t, i) => ({ name: `panel_${i}`, type: t.type, id: t.id }))))
  assert.deepEqual(panels, [
    { kind: 'line', title: 'lines', op: 'avg', field: 'ms', by: 'host' },
    { title: 'percent: Median of ms', op: 'p50', field: 'ms' },
    { title: 'percent: percentile(ms, 90)', op: 'formula', field: 'percentile(ms, 90)' },
    { kind: 'top', title: 'cloud', by: 'tag', rows: 50 },
    { kind: 'text', title: 'note', text: '**Hello**' },
    { kind: 'line', title: 'ratio', op: 'formula', field: 'count(a: 1) / count()', by: 'host', index: 'metrics-*' },
    { title: 'sum', op: 'sum', field: 'x', query: 'a: 1', index: 'metrics-*' },
  ])
  assert.deepEqual(d.view.controls, ['region'])
  assert.deepEqual(lost.map(l => l.split(':')[0]), ['rate', 'vega'])
})

test('filters, controls and the time', () => {
  const f = (meta: J, query: J) => ({ meta: { disabled: false, negate: false, alias: null, ...meta }, query })
  const filters = [
    f({ type: 'phrase', key: 'a' }, { match_phrase: { a: 'x "y"' } }), f({ type: 'phrase', negate: true }, { match_phrase: { b: 5 } }),
    f({ type: 'phrases', key: 'c' }, { bool: { minimum_should_match: 1, should: [{ match_phrase: { c: 'x' } }, { match_phrase: { c: 'y' } }] } }),
    f({ type: 'range' }, { range: { ms: { gte: 1, lte: 9 } } }), f({ type: 'range' }, { range: { n: { gte: 1, lt: 9 } } }), f({ type: 'exists', negate: true }, { exists: { field: 'e' } }),
    f({ disabled: true }, { match_phrase: { z: 1 } }), f({ type: 'custom', alias: 'Mine' }, { script: {} }),
    f({ type: 'combined', relation: 'OR', params: [f({}, { match_phrase: { g: 'x' } }), f({ negate: true }, { exists: { field: 'h' } })] }, {}),
  ]
  const more = {
    kibanaSavedObjectMeta: { searchSourceJSON: s({ query: { query: 'level: error', language: 'kuery' }, filter: filters }) }, timeRestore: true, timeFrom: 'now-7d/d', timeTo: 'now',
    controlGroupInput: { panelsJSON: s({ y: { order: 1, type: 'rangeSliderControl', explicitInput: { fieldName: 'bytes', value: ['5', ''] } }, x: { order: 0, type: 'optionsListControl', explicitInput: { fieldName: 'host', selectedOptions: ['a', 'b'] } } }) },
  }
  const own = (query: J) => lens('n', 'lnsMetric', { c: count }, { metricAccessor: 'c' }, { query, filters: [f({ negate: true }, { match_phrase: { q: 'z' } }), f({}, { range: { ms: { gte: 1, lt: 5 } } })] })
  const { d, said, panels } = read(view, board([own({ query: 'k: 1', language: 'kuery' }), own({ query: 'status:[500 TO 599]', language: 'lucene' })], more))
  assert.deepEqual(d.view.filters, [
    { op: 'is', field: 'a', value: 'x "y"' }, { op: 'is_not', field: 'b', value: 5 }, { op: 'one_of', field: 'c', values: ['x', 'y'] }, { op: 'between', field: 'ms', from: 1, to: 9 }, { op: 'missing', field: 'e' },
    { op: 'one_of', field: 'host', values: ['a', 'b'] }, { op: 'between', field: 'bytes', from: 5, to: null },
  ])
  assert.equal(d.view.query, '(level: error) and ((n >= 1 and n < 9)) and (((g: "x") or (not h: *)))')
  assert.deepEqual([d.view.controls, d.view.range], [['host', 'bytes'], { last: 7 * 86_400_000 }])
  assert.deepEqual(said, ['A filter "Mine" written as JSON is left out'])
  assert.deepEqual(panels.map(p => p.query), ['(k: 1) and (not q: "z") and ((ms >= 1 and ms < 5))', '(status:[500 TO 599]) AND (NOT q: "z") AND (ms:[1 TO 5})'])
  assert.deepEqual(rangeOf('2026-01-01T00:00:00Z', '2026-01-02T00:00:00Z'), { from: 1767225600000, to: 1767312000000 })
  assert.deepEqual([rangeOf('now/w', 'now/w'), rangeOf('now-1y/y', 'now-1y/y'), rangeOf(undefined, undefined)], [{ last: 7 * 86_400_000 }, null, null])
})

test('formulas', () => {
  assert.equal(formula("average('http bytes') / max(ms, kql='a: \"shift=\"')"), "average(`http bytes`) / max(ms, kql='a: \"shift=\"')")
  assert.equal(formula('percentile(ms, percentile=99)'), 'percentile(ms, percentile=99)')
  for (const bad of ["count(shift='1w')", 'moving_average(count(), window=5)', 'round(count() / 2)']) assert.throws(() => formula(bad), /which Ryvista does not have/)
})

test('lists of documents, ES|QL and what is not in the file', () => {
  const search = { id: 's', type: 'search', attributes: { title: 'Errors', columns: ['level', 'message'], sort: [['ms', 'asc']], kibanaSavedObjectMeta: { searchSourceJSON: s({ query: { query: 'level: error', language: 'kuery' }, filter: [] }) } }, references: [{ name: 'kibanaSavedObjectMeta.searchSourceJSON.index', type: 'index-pattern', id: 'gone' }] }
  const esql = { type: 'lens', panelIndex: 'q', title: 'Asked', gridData: grid(24, 1), embeddableConfig: { attributes: { visualizationType: 'lnsXY', state: { query: { esql: 'FROM logs-* | STATS count(*)' }, datasourceStates: { textBased: { layers: {} } } } } } }
  const file = [search, board([{ panelRefName: 'panel_s', panelIndex: 's', gridData: grid(24, 0) }, esql, { panelRefName: 'panel_x', panelIndex: 'x', gridData: grid(24, 2) }], {}, [{ name: 's:panel_s', type: 'search', id: 's' }, { name: 'panel_x', type: 'lens', id: 'nowhere' }])]
  const { searches, unknown, lost } = read(...file)
  assert.deepEqual(unknown, ['gone'])
  assert.equal(lost.length, 3)
  assert.match(lost[2]!, /not in this file/)
  assert.deepEqual(searches.map(x => x.name), ['Asked', 'Errors'])
  assert.equal(searches[0]!.view.esql, 'FROM logs-* | STATS count(*)')
  const named = bring(readExport(file.map(x => s(x)).join('\n')), { gone: 'app-*' }).searches[1]!.view
  assert.deepEqual([named.index, named.query, named.columns, named.sort, named.oldestFirst], ['app-*', 'level: error', ['level', 'message'], 'ms', true])
})

test('the order, sections, and more panels than fit', () => {
  const text = (content: string, gridData: J) => ({ type: 'visualization', panelIndex: content, gridData, embeddableConfig: { savedVis: { type: 'markdown', params: { markdown: content } } } })
  const { panels } = read(board([text('c', { ...grid(48, 0), sectionId: 's1' }), text('b', grid(12, 0, 24)), text('a', grid(24, 0, 0))], { sections: [{ title: 'More', gridData: { i: 's1', y: 9 } }] }))
  assert.deepEqual(panels.map(p => [p.text, p.width ?? 1]), [['a', 2], ['b', 1], ['## More', 4], ['c', 4]])
  const many = bring(readExport(s(board(Array.from({ length: PANELS + 1 }, (_, i) => text(`t${i}`, grid(12, i))))))).dashboards
  assert.deepEqual(many.map(d => [d.name, d.view.panels.length]), [['Board (1 of 2)', PANELS], ['Board (2 of 2)', 1]])
})

test('names of fields as the database has them', () => {
  const { d } = read(view, board([lens('a', 'lnsXY', { b: terms('host.keyword'), c: { operationType: 'sum', sourceField: 'gone' } }, { layers: [{ layerId: 'L', xAccessor: 'b', accessors: ['c'], seriesType: 'bar' }] })]))
  const fields: Field[] = [{ name: 'host', type: 'text', exact: 'host.keyword', nanos: false }]
  const set = settle(d, () => fields)
  assert.deepEqual([set.view.panels[0]!.by, set.notes.map(n => n.text)], ['host', ['There is no field gone in logs-*']])
  assert.deepEqual(settle(d, () => null).notes.map(n => n.text), ['This database has no index logs-*'])
})
