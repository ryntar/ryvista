import assert from 'node:assert/strict'
import test from 'node:test'
import type { Field } from './fields.ts'
import { bring, formula, freeName, isKibana, rangeOf, readExport, settle, unreadable, USUAL } from './kibana.ts'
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
  assert.deepEqual(d.view.panels.map(p => missing(p)).filter(Boolean), [])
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
  assert.deepEqual([said.length, said[0]], [2, 'A filter "Mine" written as JSON is left out'])
  assert.match(said[1]!, /began with a whole day/)
  assert.deepEqual(panels.map(p => p.query), ['(k: 1) and (not q: "z") and ((ms >= 1 and ms < 5))', '(status:[500 TO 599]) AND (NOT q: "z") AND (ms:[1 TO 5})'])
  assert.deepEqual(rangeOf('2026-01-01T00:00:00Z', '2026-01-02T00:00:00Z'), { from: 1767225600000, to: 1767312000000 })
  assert.deepEqual([rangeOf('now/w', 'now/w'), rangeOf('now-1y/y', 'now-1y/y'), rangeOf(undefined, undefined)], [{ last: 7 * 86_400_000 }, null, null])
})

test('formulas', () => {
  assert.equal(formula("average('http bytes') / max(ms, kql='a: \"shift=\"')"), "average(`http bytes`) / max(ms, kql='a: \"shift=\"')")
  // (in Kibana this counts the documents that have the field)
  assert.deepEqual(["count('service')", 'count(http.status) / count()', "count(service, kql='a: 1')", "count(Records, kql='a: 1')"].map(f => formula(f)), ['count(service: *)', 'count(http.status: *) / count()', 'count((service: *) and (a: 1))', 'count(a: 1)'])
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
  const fields: Field[] = [{ name: 'host', type: 'text', exact: 'host.keyword', nanos: false }, { name: '@timestamp', type: 'date', exact: '@timestamp', nanos: false }]
  const set = settle(d, () => fields)
  assert.deepEqual([set.view.panels[0]!.by, set.notes.map(n => n.text)], ['host', ['There is no field gone in logs-*']])
  assert.deepEqual(settle(d, () => null).notes.map(n => n.text), ['This database has no index logs-*'])
})

test('nothing is lost without a word', () => {
  const xy = { layers: [{ layerId: 'L', xAccessor: 'a', splitAccessor: 'b', accessors: ['c'], seriesType: 'line' }] }
  const one = (b: J = {}, config: J = {}, layer: J = {}) => {
    const p = lens('p', 'lnsXY', { a: date, b: { ...terms('host'), params: { size: 5, orderDirection: 'desc', orderBy: { type: 'column' }, ...b } }, c: count }, xy)
    Object.assign(p.embeddableConfig, config)
    Object.assign(p.embeddableConfig.attributes.state.datasourceStates.formBased.layers.L, layer)
    return read(view, board([p])).said
  }
  assert.deepEqual(one(), [])
  const series = { split_mode: 'terms', terms_field: 'host', metrics: [{ type: 'count' }] }
  const tsvb = (params: J, more: J = {}) => read(view, old('v', { type: 'metrics', params: { index_pattern: 'm-*', series: [{ ...series, ...more }], ...params } }), board([{ panelRefName: 'panel_0', panelIndex: '0', gridData: grid(12, 0) }], {}, [{ name: 'panel_0', type: 'visualization', id: 'v' }])).said
  assert.deepEqual(tsvb({}).filter(t => !/^It showed 10 values/.test(t)), [])
  const map = (layer: J, source: J) => read(view, board([{ type: 'map', panelIndex: 'm', gridData: grid(24, 0), embeddableConfig: { attributes: { title: 'm', layerListJSON: s([{ ...layer, sourceDescriptor: { geoField: 'spot', indexPatternId: 'dv', ...source } }]) } } }]))
  for (const [said, wanted] of [
    [one({}, { timeRange: { from: 'now-1h', to: 'now' } }), /time of its own/], [one({ include: ['a'] }), /only some of the values/], [one({ exclude: ['a'] }), /only some of the values/],
    [one({ size: 20 }), /20 values of host.*the 5 largest/], [one({ orderBy: { type: 'alphabetical' } }), /order of the names/], [one({ orderDirection: 'asc' }), /smallest first/], [one({}, {}, { ignoreGlobalFilters: true }), /did not listen/],
    [tsvb({}, { terms_include: 'a.*' }), /only some of the values/], [tsvb({}, { terms_field: ['host', 'level'] }), /by 2 fields.*by host/], [tsvb({ ignore_global_filter: 1 }), /did not listen/],
    [map({}, { applyGlobalQuery: false }).said, /did not listen/], [map({}, { metrics: [{ type: 'avg', field: 'x' }] }).said, /documents are counted/],
  ] as [string[], RegExp][]) assert.match(said.join('\n'), wanted)
  assert.equal(map({ query: { query: 'a: 1', language: 'kuery' } }, {}).panels[0]!.query, 'a: 1')
  const early = { ...series, offset_time: '1w' }
  const moved = (...all: J[]) => read(view, old('v', { type: 'metrics', params: { index_pattern: 'm-*', series: all } }), board([{ panelRefName: 'panel_0', panelIndex: '0', gridData: grid(12, 0) }], {}, [{ name: 'panel_0', type: 'visualization', id: 'v' }]))
  assert.match(moved(early).lost[0]!, /only an earlier time/)
  assert.ok(moved(early, series).said.some(t => /earlier time stood alone/.test(t)))
  // (two words beside each other: one of them is enough in Lucene as Kibana has it)
  const words = (query: string, language = 'lucene') => read(view, board([], { kibanaSavedObjectMeta: { searchSourceJSON: s({ query: { query, language } }) } })).said.length
  assert.deepEqual(['a b', 'x:1 y:2', '(a b)', '"a b"', 'a AND b', 'NOT a', 'x: 1', 'x:[1 TO 5]', '+a +b', 'a OR (b AND NOT c)'].map(q => words(q)), [1, 1, 1, 0, 0, 0, 0, 0, 0, 0])
  assert.equal(words('a b', 'kuery'), 0)
})

/** A panel of each kind, with one thing that Ryvista does not have. */
test('each setting that changes something is named', () => {
  const xy = (more: J = {}) => ({ layers: [{ layerId: 'L', xAccessor: 'a', splitAccessor: 'b', accessors: ['c'], seriesType: 'line', ...more }] })
  const sum = { operationType: 'sum', sourceField: 'bytes' }
  const of = (p: unknown) => { const r = read(view, board([p])); assert.deepEqual(r.lost, []); return r }
  const said = (p: unknown) => of(p).said.join('\n')
  const top = (params: J, columns: J = {}) => lens('p', 'lnsXY', { b: { ...terms('host', 10), params: { size: 10, orderDirection: 'desc', orderBy: { type: 'column', columnId: 'c' }, ...params } }, c: count, ...columns }, { layers: [{ layerId: 'L', xAccessor: 'b', accessors: ['c'], seriesType: 'bar' }] })
  const visual = (state: J) => { const r = read(view, old('v', state), board([{ panelRefName: 'panel_0', panelIndex: '0', gridData: grid(12, 0) }], {}, [{ name: 'panel_0', type: 'visualization', id: 'v' }])); assert.deepEqual(r.lost, []); return r.said.join('\n') }
  const metric = { id: '1', enabled: true, type: 'count', schema: 'metric', params: {} }
  const bars = (params: J, more: J = {}) => visual({ type: 'histogram', params: more, aggs: [metric, { id: '2', enabled: true, type: 'date_histogram', schema: 'segment', params: { field: '@timestamp', ...params } }] })
  const values = (params: J, type = 'terms') => visual({ type: 'pie', aggs: [metric, { id: '3', enabled: true, type: 'sum', schema: 'metric', params: { field: 'bytes' } }, { id: '2', enabled: true, type, schema: 'segment', params: { field: 'host', size: 5, ...params } }].filter(a => a.id !== '3' || params.orderBy === '3') })
  assert.equal(said(top({})), '')
  assert.equal(bars({ interval: 'auto' }, { addLegend: true }), '')
  assert.equal(values({ orderBy: '1' }), '')
  for (const [text, wanted] of [
    [said(top({ orderBy: { type: 'custom' }, orderAgg: sum })), /largest "Sum of bytes".*largest "Documents"/], [said(top({ orderBy: { type: 'column', columnId: 'e' } }, { e: sum })), /largest "Sum of bytes"/],
    [values({ orderBy: 'custom', orderAgg: { type: 'sum', params: { field: 'bytes' } } }), /largest "Sum of bytes"/], [values({}, 'significant_terms'), /unusual values/],
    [said(top({ size: 3 })), /It showed 3 values of host. Here it shows the 5/], [said(top({ otherBucket: true })), /"Other"/], [said(top({ missingBucket: true })), /without a value/],
    [said(lens('t', 'lnsDatatable', { b: terms('host'), g: terms('path', 20), c: count }, { columns: [{ columnId: 'b' }, { columnId: 'g' }, { columnId: 'c' }] })), /20 values of path for each of host.*the 5/],
    [said(lens('d', 'lnsXY', { a: { ...date, params: { interval: '1d' } }, c: count }, xy())), /bars stood for 1d/], [bars({ interval: 'd' }), /bars stood for a day/], [bars({ interval: 'custom', customInterval: '3h' }), /stood for 3h/],
    [bars({}, { valueAxes: [{ scale: { mode: 'percentage' } }] }), /shares of 100%/], [said(lens('c', 'lnsXY', { a: date, b: terms('host'), c: count }, xy({ collapseFn: 'sum' }))), /several values together/],
    [said(lens('m', 'lnsMetric', { c: count, e: count }, { metricAccessor: 'c', maxAccessor: 'e' })), /largest number it could be/],
    // (and what nobody here has heard of)
    [said(top({ shinyNew: 5 })), /"shinyNew" is not known/], [said(lens('m', 'lnsMetric', { c: { ...count, turned: 'left' } }, { metricAccessor: 'c', odd: [1] })), /"turned"[^]*"odd"|"odd"[^]*"turned"/],
    [bars({ bent: true }), /"bent"/], [bars({}, { glow: 'much' }), /"glow"/],
  ] as [string, RegExp][]) assert.match(text, wanted)
  // (a table is put in order by its first number: that is the one)
  const rows = of(lens('t', 'lnsDatatable', { b: { ...terms('host'), params: { size: 5, orderDirection: 'desc', orderBy: { type: 'column', columnId: 'e' } } }, c: count, e: sum }, { columns: [{ columnId: 'b' }, { columnId: 'c' }, { columnId: 'e' }] }))
  assert.deepEqual([rows.said, rows.panels[0]!.op, rows.panels[0]!.more], [[], 'sum', [{ op: 'count', field: '' }]])
})

test('queries mean what they meant in Kibana', () => {
  const one = (query: string, language: string, more: J = {}) => read(view, board([lens('n', 'lnsMetric', { c: count }, { metricAccessor: 'c' }, { query: { query, language }, ...more })]))
  for (const [query, wanted] of [
    ['message: connection refused', 'message: (connection or refused)'], ['connection lost request', 'connection or lost or request'], ['url.path: /api/users', 'url.path: \\/api\\/users'], ['temp: -5', 'temp: \\-5'],
    ['level: error', 'level: error'], ['not found', 'not (found)'], ['NOT a: (b AND "c d")', 'not a: (b and "c d")'], ['items: { n > 5 }', 'items: { n > 5 }'], ['x: a?b*', 'x: a\\?b*'],
  ] as const) { const r = one(query, 'kuery'); assert.deepEqual([r.panels[0]!.query, r.said], [wanted, []], query) }
  const filters = [{ meta: {}, query: { match_phrase: { q: 'z' } } }]
  assert.equal(one('host: web?', 'lucene', { filters }).panels[0]!.query, '(host: web?) AND (q: "z")')
  assert.equal(one('error and warn', 'lucene').panels[0]!.query, 'error \\and warn')
  assert.equal(one('a b', 'kuery', { filters }).panels[0]!.query, '(a or b) and (q: "z")')
  assert.match(one('a: b c: d', 'kuery').said[0]!, /none that Kibana could read/)
  assert.equal(formula("count(kql='a: x y')"), "count(kql='a: (x or y)')")
  // (two languages in one panel: what Kibana says can be said in the other one, but for nested documents)
  const two = (query: string) => { const p = lens('n', 'lnsMetric', { c: count }, { metricAccessor: 'c' }, { query: { query, language: 'kuery' } }); Object.assign(p.embeddableConfig, { query: { query: 'host: web?', language: 'lucene' } }); return read(view, board([p])) }
  assert.equal(two('ms >= 5 and not b: c d').panels[0]!.query, '(host: web?) AND (ms:>=5 AND NOT b: (c OR d))')
  assert.match(two('a: { b: 1 }').lost[0]!, /two languages/)
})

test('the time of a data view, and one that stands in the chart', () => {
  const other = { ...view, attributes: { title: 'logs-*', timeFieldName: 'event.created' } }
  const bars = (sourceField: string) => lens('b', 'lnsXY', { a: { ...date, sourceField }, c: count }, { layers: [{ layerId: 'L', xAccessor: 'a', accessors: ['c'], seriesType: 'bar' }] })
  const { d, said } = read(other, board([bars('event.created')]))
  assert.deepEqual([d.view.timeField, said], ['event.created', []])
  assert.match(read(other, board([bars('order_date')])).said.join(), /stood on the time order_date/)
  const day = (name: string): Field => ({ name, type: 'date', exact: name, nanos: false })
  assert.deepEqual(settle(d, () => [day('@timestamp'), day('event.created')]).notes, [])
  assert.match(settle(d, () => [day('@timestamp')]).notes[0]!.text, /went by the time event.created. Here it goes by @timestamp/)
  const search = (index: unknown) => ({ id: 's', type: 'search', attributes: { title: 's', columns: [], sort: [['when', 'desc']], kibanaSavedObjectMeta: { searchSourceJSON: s({ index }) } }, references: [] })
  const got = bring(readExport([view, { id: '9', type: 'config', attributes: { defaultIndex: 'dv' }, references: [] }, search({ id: 'x', title: 'payments-*', timeFieldName: 'when' })].map(t => s(t)).join('\n')))
  const v = got.searches[0]!.view
  assert.deepEqual([v.index, v.timeField, v.sort, got.searches[0]!.needs], ['payments-*', 'when', '', []])
})

test('what is chosen holds, also in fields that do not fit', () => {
  const control = (i: number, more: J) => ({ order: i, type: 'optionsListControl', explicitInput: { fieldName: `f${i}`, ...more } })
  const all = Array.from({ length: 10 }, (_, i) => control(i, i === 9 ? { selectedOptions: ['x'] } : i === 1 ? { existsSelected: true } : i === 2 ? { existsSelected: true, exclude: true } : {}))
  const { d, said } = read(board([], { controlGroupInput: { panelsJSON: s(Object.fromEntries(all.map((c, i) => [`c${i}`, c]))) } }))
  assert.equal(d.view.controls.length, 8)
  assert.deepEqual(d.view.filters, [{ op: 'exists', field: 'f1' }, { op: 'missing', field: 'f2' }, { op: 'is', field: 'f9', value: 'x' }])
  assert.equal(said.filter(t => /not among them/.test(t)).length, 2)
})

test('two of the same name are two', () => {
  const quiet = { type: 'lens', gridData: grid(24, 0), embeddableConfig: { attributes: { visualizationType: 'lnsXY', state: { query: { esql: 'FROM a' } } } } }
  const other = structuredClone(quiet)
  other.embeddableConfig.attributes.state.query.esql = 'FROM b'
  const search = { id: 's', type: 'search', attributes: { title: 'Board', columns: [], sort: ['ms', 'asc'], kibanaSavedObjectMeta: { searchSourceJSON: s({ index: 'dv' }) } }, references: [] }
  const got = bring(readExport([view, board([quiet]), { ...board([other, quiet]), id: 'd2' }, search].map(t => s(t)).join('\n')))
  assert.deepEqual([...got.dashboards, ...got.searches].map(b => b.name), ['Board', 'Board (2)', 'ES|QL', 'ES|QL (2)', 'Board (3)'])
  // (a single pair, as the older ones have it)
  assert.deepEqual([got.searches[2]!.view.sort, got.searches[2]!.view.oldestFirst], ['ms', true])
  assert.equal(freeName('a', new Set(['a', 'a (2)'])), 'a (3)')
})

test('each says which indices it needs', () => {
  const tsvb = old('v', { type: 'metrics', params: { index_pattern: '', series: [{ metrics: [{ type: 'count' }] }] } })
  const first = board([{ panelRefName: 'panel_0', panelIndex: '0', gridData: grid(12, 0) }], {}, [{ name: 'panel_0', type: 'visualization', id: 'v' }])
  const search = (id: string, index: string) => ({ id, type: 'search', attributes: { title: id, columns: [], sort: [], kibanaSavedObjectMeta: { searchSourceJSON: s({ index }) } }, references: [] })
  const file = (...more: unknown[]) => readExport([view, tsvb, first, search('good', 'dv'), search('odd', 'constructor'), ...more].map(t => s(t)).join('\n'))
  const got = bring(file())
  assert.deepEqual([got.unknown, got.dashboards[0]!.needs, got.searches.map(b => b.needs)], [[USUAL, 'constructor'], [USUAL], [[], ['constructor']]])
  const named = bring(file(), { [USUAL]: 'logs-app' })
  assert.deepEqual([named.dashboards[0]!.view.index, named.dashboards[0]!.needs], ['logs-app', []])
  assert.equal(bring(file({ id: '9', type: 'config', attributes: { defaultIndex: 'dv' }, references: [] })).dashboards[0]!.view.index, 'logs-*')
})

test('one broken thing takes nothing else with it, and no name takes for ever', () => {
  const quiet = console.warn
  console.warn = () => {}
  try {
    const search = (id: string, more: J) => ({ id, type: 'search', attributes: { title: id, kibanaSavedObjectMeta: { searchSourceJSON: s({ index: 'dv' }) }, ...more }, references: [] })
    const broken = { ...board([], { sections: [{ gridData: { i: 'x' } }], controlGroupInput: { panelsJSON: s({ a: { explicitInput: { fieldName: 'f', selectedOptions: 5 }, order: 1 } }) } }), id: 'b' }
    const got = bring(readExport([view, search('tabs', { tabs: [null] }), search('query', { kibanaSavedObjectMeta: { searchSourceJSON: s({ index: 'dv', filter: [{ query: { range: { a: null } } }, null, 7] }) } }), search('good', {}), broken].map(t => s(t)).join('\n')))
    assert.deepEqual(got.searches.map(b => [b.name, b.kept]), [['tabs', 1], ['query', 1], ['good', 1]])
    const evil = lens('e', 'lnsMetric', { c: count }, { metricAccessor: 'c', layerId: '(a+)+' })
    evil.embeddableConfig.attributes.state.datasourceStates.formBased.layers = { '(a+)+': { columns: { c: count } } } as never
    evil.embeddableConfig.attributes.references = [{ type: 'index-pattern', id: 'dv', name: `layer-${'a'.repeat(40)}!` }]
    const sets = { operationType: 'filters', isBucketed: true, params: { filters: Array.from({ length: 8 }, (_, i) => ({ input: { query: `a: ${i}`, language: 'kuery' }, label: '' })) } }
    const many = lens('m', 'lnsDatatable', { a: sets, b: sets, c: sets, d: sets, e: sets, n: count }, { columns: ['a', 'b', 'c', 'd', 'e', 'n'].map(columnId => ({ columnId })) })
    const before = performance.now()
    const { d } = { d: bring(readExport([view, board([evil, many])].map(t => s(t)).join('\n'))).dashboards[0]! }
    assert.ok(performance.now() - before < 100)
    assert.match(d.notes.find(n => n.panel === 'm')!.text, /too many filters/)
  } finally { console.warn = quiet }
})

test('filters that were written by hand keep what they mean, or are named', () => {
  const of = (...filter: J[]) => {
    const { d, said } = read(view, board([], { kibanaSavedObjectMeta: { searchSourceJSON: s({ query: { query: '', language: 'kuery' }, filter }) } }))
    return { filters: d.view.filters, said }
  }
  const is = (value: string) => [{ op: 'is', field: 'm', value }]
  assert.deepEqual(of({ meta: {}, query: { match: { m: 'refused' } } }), { filters: is('refused'), said: [] })
  assert.deepEqual(of({ meta: {}, query: { match: { m: { query: 'connection refused', type: 'phrase' } } } }), { filters: is('connection refused'), said: [] })
  // (`m` itself may say that it is a phrase: what is asked counts)
  const words = of({ meta: { type: 'phrase', key: 'm', params: { query: 'connection refused' } }, query: { match: { m: 'connection refused' } } })
  assert.deepEqual(words.filters, [])
  assert.match(words.said[0]!, /written as JSON is left out/)
  const some = (least?: number | string) => of({ meta: {}, query: { bool: { should: [{ match_phrase: { m: 'a' } }, { match_phrase: { m: 'b' } }], ...(least !== undefined && { minimum_should_match: least }) } } })
  for (const one of [undefined, 1, '1']) assert.deepEqual(some(one), { filters: [{ op: 'one_of', field: 'm', values: ['a', 'b'] }], said: [] })
  for (const other of [0, 2, '100%']) { assert.deepEqual(some(other).filters, []); assert.match(some(other).said[0]!, /left out/) }
})

test('formulas with other quotes and other names', () => {
  assert.equal(formula('count(kql="level: error") / count()'), "count(kql='level: error') / count()")
  assert.equal(formula('count(kql="m: \\"it\'s\\"")'), "count(kql='m: \"it\\'s\"')")
  assert.equal(formula('average(http.response-time) / max(ms)'), 'average(`http.response-time`) / max(ms)')
  assert.equal(formula("percentile(a-b, percentile=95, kql='c: 1')"), "percentile(`a-b`, percentile=95, kql='c: 1')")
})

test('a search says what of its time and its order is not the same', () => {
  const search = (more: J) => bring(readExport([view, { id: 's', type: 'search', attributes: { title: 's', kibanaSavedObjectMeta: { searchSourceJSON: s({ index: 'dv' }) }, ...more }, references: [] }].map(t => s(t)).join('\n'))).searches[0]!
  const got = search({ timeRestore: true, timeRange: { from: 'now-1d/d', to: 'now-1d/d' }, sort: [['event_timestamp', 'desc'], ['b', 'asc']] })
  assert.equal(got.view.sort, 'event_timestamp')
  assert.deepEqual(got.notes.map(n => n.text), ['Its time is not known to Ryvista. It begins with the last 24 hours', 'It was also in the order of b. Here it is in the order of event_timestamp alone'])
  const usual = search({ sort: [['@timestamp', 'asc'], ['_doc', 'desc']] })
  assert.deepEqual([usual.view.sort, usual.view.oldestFirst, usual.notes], ['', true, []])
})

test('nothing of a file goes without a word', () => {
  const lines = [view, board([]), { ...board([]), id: 'e' }].map(t => s(t))
  const whole = `${lines.join('\n')}\n{"exportedCount":3}\n`
  assert.equal(unreadable(whole), 0)
  const cut = lines.join('\n').slice(0, -20)
  assert.deepEqual([unreadable(cut), bring(readExport(cut)).dashboards.length], [1, 1])
  // what no dashboard shows
  const query = { id: 'q', type: 'query', attributes: { title: 'Errors' }, references: [] }
  const used = { type: 'visualization', panelIndex: '1', gridData: grid(24, 0), panelRefName: 'panel_1' }
  const md = (id: string) => old(id, { type: 'markdown', params: { markdown: 'x' } })
  assert.deepEqual(read(view, md('here'), md('alone'), query, board([used], {}, [{ name: 'panel_1', type: 'visualization', id: 'here' }])).left, ['alone (visualization)', 'Errors (query)'])
  // a control of a kind there is not
  const controls = (c: J) => read(view, board([], { controlGroupInput: { panelsJSON: s({ a: c }) } }))
  for (const c of [{ type: 'esqlControl', explicitInput: { variableName: 'v', selectedOptions: ['x'] } }, { type: 'timeSlider', explicitInput: {} }, { type: 'esqlControl', explicitInput: { fieldName: 'f', selectedOptions: ['x'] } }]) {
    const { said, d } = controls(c)
    assert.match(said.join(), new RegExp(`another kind \\("${c.type}"\\) is left out`))
    assert.deepEqual([d.view.controls, d.view.filters], [[], []])
  }
  // a layer that is no places, a text that is too long, and the rest of a dashboard
  const layers = [{ type: 'EMS_VECTOR_TILE', sourceDescriptor: { type: 'EMS_TMS' } }, { sourceDescriptor: { type: 'ES_SEARCH', geoField: 'at', indexPatternId: 'dv' } }]
  const map = (all: unknown[]) => read(view, board([{ type: 'map', panelIndex: 'm', title: 'm', gridData: grid(24, 0), embeddableConfig: { attributes: { layerListJSON: s(all) } } }])).said
  assert.deepEqual(map(layers), [])
  assert.match(map([...layers, { sourceDescriptor: { type: 'EMS_FILE', id: 'world' }, joins: [{ right: { type: 'ES_TERM_SOURCE' } }] }]).join(), /A layer of the map/)
  const long = { type: 'visualization', panelIndex: 't', title: 't', gridData: grid(24, 0), embeddableConfig: { savedVis: { type: 'markdown', params: { markdown: 'a'.repeat(12_000) } } } }
  assert.match(read(view, board([long])).said.join(), /12,000 letters. Here are the first 10,000/)
  assert.deepEqual(read(view, board([], { description: 'For the night', refreshInterval: { pause: false, value: 10_000 } })).said.length, 2)
  assert.deepEqual(read(view, board([], { description: '', refreshInterval: { pause: true, value: 0 } })).said, [])
})
