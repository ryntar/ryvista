import { timeField, type Field } from './fields.ts'
import { fromKuery, fromLucene, textOf, together as joined, type Asking } from './kuery.ts'
import { EMPTY, HEAT, measureName, MORE, PANELS, ROWS, SERIES, stacks, tidy, WITHIN, WORDS, type Before, type Kind, type Measure, type Panel } from './panels.ts'
import type { Range } from './time.ts'
import { CONTROLS, START, type Filter, type View } from './view.ts'

// What Kibana writes with "Export" under Saved Objects: one object on each line, many of them with JSON as text within.

type Json = Record<string, any>
type Ref = { name: string; type: string; id: string }
export type Thing = { id: string; type: string; attributes: Json; references: Ref[] }
/** What did not come over as it was. `lost`: the panel is not there at all. */
export type Note = { panel: string; text: string; lost: boolean }
/** The time a panel went by. Empty: its data view had none. */
type Timed = { panel: string; index: string; time: string }
/** `needs`: the data views it looks at whose indices nobody knows. */
export type Brought = { name: string; view: View; of: number; kept: number; notes: Note[]; needs: string[]; times?: Timed[] }
export type Bringing = {
  dashboards: Brought[]
  /** Saved searches and questions in ES|QL. */
  searches: Brought[]
  /** The ids of data views that are not in the file: nobody knows their indices. */
  unknown: string[]
  /** What is in the file, but in none of its dashboards: it stays behind. */
  left: string[]
}

/** In the place of an id: what Kibana takes when a chart names no data view. It is a setting of Kibana, and not always in the file. */
export const USUAL = 'the data view that Kibana takes by default'

const isObject = (v: unknown): v is Json => typeof v === 'object' && v !== null && !Array.isArray(v)
/** A part that is JSON as text in one version and the thing itself in another. */
function open(v: unknown): any {
  if (typeof v !== 'string') return v
  try { return JSON.parse(v) } catch { return undefined }
}
const list = (v: unknown): any[] => { const all = open(v); return Array.isArray(all) ? all : [] }
const text = (v: unknown): string => (typeof v === 'string' ? v : '')

const TYPES = /^(dashboard|lens|visualization|search|index-pattern|map|links|tag|config|canvas-workpad|event-annotation-group|url|query)$/

function thing(v: unknown): Thing | null {
  if (!isObject(v) || typeof v.type !== 'string' || typeof v.id !== 'string' || !isObject(v.attributes)) return null
  return { id: v.id, type: v.type, attributes: v.attributes, references: list(v.references).filter(r => isObject(r) && typeof r.id === 'string' && typeof r.name === 'string') as Ref[] }
}

/** Whether a file that begins like this comes from Kibana. */
export function isKibana(start: string): boolean {
  const line = start.replace(/^\uFEFF/, '').trimStart().split('\n', 1)[0]!
  const first = thing(open(line))
  if (first) return TYPES.test(first.type) && 'references' in (open(line) as Json)
  // (a first line so long that it was cut off)
  return line.length > 50_000 && /^\{"attributes":\{/.test(line)
}

function objectsOf(file: string): unknown[] {
  const whole = file.replace(/^\uFEFF/, '').trim()
  const one = open(whole)
  // (a single object over several lines, or a list of them, as packages for Kibana have it)
  return Array.isArray(one) ? one : isObject(one) ? (Array.isArray(one.objects) ? one.objects : [one]) : whole.split(/\r?\n/).filter(l => l.trim()).map(open)
}
export const readExport = (file: string): Thing[] => objectsOf(file).map(thing).filter(t => t !== null)
/** How many lines are nothing one could read: a file that did not come as a whole ends within one. (The last line of a whole one only says how many there are.) */
export const unreadable = (file: string): number => objectsOf(file).filter(o => !thing(o) && !(isObject(o) && 'exportedCount' in o)).length

/** Why a panel cannot come over. */
class Lost extends Error {}

type Warn = (text: string) => void

// What Kibana has and Ryvista does not, place by place. Nothing of it may go without a word: the numbers would be others, and nobody would know why.
type Differs = [there: (o: Json) => unknown, text: string][]
const some = (v: unknown) => (typeof v === 'string' ? v.trim() !== '' : Array.isArray(v) ? v.length > 0 : isObject(v) ? Object.keys(v).length > 0 : !!v)
const ONLY = 'It showed only some of the values. Here all of them are counted'
const DEAF = 'It did not listen to the filters of the dashboard. Here it does'
const OTHERS = 'The rest of the values, put together as "Other", is left out'
const NONE = 'The documents without a value, which it showed as one more, are left out'
const SHARES = 'It showed shares of 100%. Here the numbers themselves are shown'
const SMALLEST = 'It had the smallest first. Here the largest come first'
const SUMMED = 'It put the numbers of several values together. Here each value stands for itself'
const UNFINISHED = 'It left out the bar that is not finished yet. Here it is shown'
const JSONED = 'Something was added to its question as JSON. That is left out'
const FRAME: Differs = [
  [o => some(o.timeRange) || some(o.time_range), 'It had a time of its own. Here it shows the time of the dashboard'],
  [o => some(o.enhancements?.dynamicActions?.events) || some(o.drilldowns), 'Where a click on it leads is left out'],
  [o => some(o.hiddenLayers), 'Some layers of the map were hidden. Here they are shown'],
]
const LAYER: Differs = [[o => o.ignoreGlobalFilters === true || o.ignore_global_filters === true, DEAF]]
const VALUES: Differs = [
  [o => some(isObject(o.include) ? o.include.pattern : o.include) || some(isObject(o.exclude) ? o.exclude.pattern : o.exclude), ONLY],
  [o => o.orderBy?.type === 'alphabetical' || o.orderBy === '_key' || o.orderBy === '_term', 'It was in the order of the names. Here the largest come first'],
  [o => o.orderDirection === 'asc' && o.orderBy?.type !== 'alphabetical' || o.orderBy?.type === 'rare' || o.order === 'asc' && !/^_(key|term)$/.test(text(o.orderBy)), SMALLEST],
  [o => o.orderBy?.type === 'significant', 'It showed unusual values. Here the most frequent ones are shown'],
  [o => o.missingBucket === true, NONE], [o => some(o.json), JSONED],
]
const every = (v: unknown) => `Each of its bars stood for ${text(v)}. Here their width goes by the time that is shown`
const BARS: Differs = [[o => on1(o.dropPartials) || on1(o.drop_partials), UNFINISHED], [o => o.ignoreTimeRange === true, 'It showed the documents of all times. Here it shows the time of the dashboard'], [o => on1(o.scaleMetricValues), 'Its numbers were spread over the time of a bar. Here they stand for the bar'], [o => some(o.json), JSONED]]
const COLUMN: Differs = [[o => /^(percent|bytes|bits|duration|custom)$/.test(text(o.format?.id)), 'Its numbers were written in a way of their own, as per cent or bytes. Here they are plain']]
const XY: Differs = [[o => some(o.collapseFn), SUMMED]]
const PIE: Differs = [[o => some(o.collapseFns), SUMMED]]
const TABLE: Differs = [[o => some(o.sorting), 'Its rows were put in order by a column. Here the largest values come first']]
const CELLS: Differs = [[o => some(o.collapseFn), SUMMED], [o => o.isTransposed === true, 'The values of a field stood beside each other, as columns. Here they stand below each other'], [o => some(o.summaryRow) && o.summaryRow !== 'none', 'The row below the table, with all of it together, is left out']]
const NUMBER: Differs = [[o => some(o.collapseFn), SUMMED], [o => some(o.maxAccessor), 'The largest number it could be was shown with it. That is left out'], [o => some(o.trendlineLayerId), 'The small line behind the number is left out']]
const OLD: Differs = [
  [o => list(o.valueAxes).some(a => a?.scale?.mode === 'percentage') || o.mode === 'percentage', SHARES],
  [o => o.percentageMode === true || o.metric?.percentageMode === true || o.gauge?.percentageMode === true, 'It showed per cent of a range. Here the numbers themselves are shown'],
  [o => o.thresholdLine?.show === true, 'The line of a limit is left out'], [o => o.showTotal === true, 'The row below the table, with all of it together, is left out'], [o => some(o.percentageCol), 'A column with shares is left out'],
  [o => some(o.sort?.columnIndex ?? null), 'Its rows were put in order by a column. Here the largest values come first'],
]
const TSVB: Differs = [
  [o => some(o.terms_include) || some(o.terms_exclude), ONLY], [o => on1(o.ignore_global_filter), DEAF], [o => o.terms_direction === 'asc', SMALLEST],
  [o => o.stacked === 'percent', SHARES], [o => on1(o.override_index_pattern), 'A part of it looks at other indices. Here all of it looks at the same'],
  [o => some(o.annotations), 'The marks of events are left out'], [o => some(o.drilldown_url), 'Where a click on it leads is left out'], [o => on1(o.drop_last_bucket), UNFINISHED],
  [o => some(o.aggregate_by) && some(o.aggregate_function), SUMMED], [o => /^(percent|bytes)$/.test(text(o.formatter)), COLUMN[0]![1]],
]
const PLACES: Differs = [
  [o => o.applyGlobalQuery === false, DEAF], [o => o.applyGlobalTime === false, 'It showed the documents of all times. Here it shows the time of the dashboard'],
  [o => list(o.metrics).some(m => m?.type && m.type !== 'count'), 'It measured something at each place. Here the documents are counted'],
  [o => o.scalingType === 'TOP_HITS', 'It showed the newest documents of each value. Here it shows all'],
]
// The settings that are known: brought over, named above, or only about how it looks. Any other one is named as it is called.
const SETTINGS = {
  frame: 'attributes savedObjectId savedVis savedSearchId title hidePanelTitles hideTitle hide_title hideBorder hide_border enhancements drilldowns timeRange time_range query filters content description uiState vis mapCenter isLayerTOCOpen openTOCDetails hiddenLayers mapBuffer references id type searchSessionId syncColors syncCursor syncTooltips overrides table columns sort grid rowHeight rowsPerPage sampleSize headerRowHeight density palette disabledActions viewMode lastReloadRequestTime className style noPadding forceDSL version legendOpen',
  state: 'datasourceStates visualization query filters internalReferences adHocDataViews needsRefresh',
  layer: 'columns columnOrder incompleteColumns sampling indexPatternId ignoreGlobalFilters ignore_global_filters linkToLayers',
  column: 'label customLabel customDescription dataType operationType isBucketed isSplit isStaticValue scale sourceField params filter timeShift timeScale reducedTimeRange references',
  measure: 'format emptyAsNull percentile formula isFormulaBroken ast',
  values: 'size orderBy orderDirection orderAgg otherBucket missingBucket parentFormat include exclude includeIsRegex excludeIsRegex secondaryFields accuracyMode format field order otherBucketLabel missingBucketLabel customLabel json row',
  bars: 'interval includeEmptyRows dropPartials ignoreTimeRange format field customInterval min_doc_count extended_bounds timeRange useNormalizedEsInterval used_interval scaleMetricValues drop_partials time_zone customLabel json row',
  sets: 'filters customLabel json row',
  xy: 'layers layerId preferredSeriesType legend valueLabels title xTitle yTitle yRightTitle axisTitlesVisibilitySettings tickLabelsVisibilitySettings gridlinesVisibilitySettings labelsOrientation fittingFunction endValue emphasizeFitting curveType fillOpacity hideEndzones showCurrentTimeMarker valuesInLegend minBarHeight pointVisibility xExtent yLeftExtent yRightExtent yLeftScale yRightScale',
  lines: 'layerId layerType accessors xAccessor splitAccessor splitAccessors seriesType yConfig palette colorMapping collapseFn position showGridlines isHistogram simpleView xScaleType',
  pie: 'layerId layerType primaryGroups secondaryGroups groups metric metrics allowMultipleMetrics numberDisplay categoryDisplay legendDisplay legendPosition legendStats nestedLegend percentDecimals emptySizeRatio legendMaxLines legendSize truncateLegend colorMapping collapseFns colorsByDimension showValuesInLegend',
  table: 'layerId layerType columns sorting rowHeight rowHeightLines headerRowHeight headerRowHeightLines paging density showRowNumbers',
  cells: 'columnId hidden width isTransposed isMetric summaryRow summaryLabel alignment colorMode palette colorMapping collapseFn oneClickFilter',
  number: 'layerId layerType metricAccessor accessor secondaryMetricAccessor maxAccessor minAccessor goalAccessor breakdownByAccessor collapseFn subtitle secondaryPrefix secondaryLabel secondaryLabelPosition secondaryTrend secondaryColorMode secondaryAlign primaryAlign primaryPosition progressDirection showBar color icon iconAlign palette maxCols trendlineLayerId trendlineLayerType trendlineTimeAccessor trendlineMetricAccessor trendlineSecondaryMetricAccessor trendlineBreakdownByAccessor titlesTextAlign valuesTextAlign textAlign titlePosition titleWeight valueFontMode size colorMode applyColorTo shape ticksPosition labelMajorMode labelMajor labelMinor respectRanges percentageMode',
  heat: 'layerId layerType shape valueAccessor xAccessor yAccessor gridConfig legend palette',
  tags: 'layerId layerType tagAccessor valueAccessor maxFontSize minFontSize orientation palette showLabel colorMapping',
  old: 'addLegend addTooltip addTimeMarker categoryAxes valueAxes grid legendPosition legendDisplay legendSize maxLegendLines truncateLegend nestedLegend seriesParams thresholdLine times type palette labels isDonut orderBucketsBySum fittingFunction radiusRatio detailedTooltip circlesRadius fillOpacity interpolate shareYAxis smoothLines scale setYExtents defaultYExtents yAxis mode drawLinesBetweenPoints showCircles spyPerPage metric gauge perPage showPartialRows showMetricsAtAllLevels showTotal totalFunc percentageCol showToolbar sort row autoFitRowToContent orientation minFontSize maxFontSize showLabel enableHover colorsNumber colorSchema setColorRange colorsRange invertColors percentageMode xAxis distinctColors emptySizeRatio hideEndzones handleNoResults fontSize isCellContentFilterable',
  number_of: 'field customLabel percents json timeShift emptyAsNull showEmptyFields',
  tsvb: 'id type series index_pattern index_pattern_ref_name use_kibana_indexes time_field interval max_lines_legend axis_formatter axis_max axis_min axis_position axis_scale show_legend legend_position show_grid tooltip_mode truncate_legend background_color background_color_rules bar_color_rules gauge_color_rules gauge_inner_color gauge_inner_width gauge_max gauge_style gauge_width filter ignore_global_filter ignore_global_filters drop_last_bucket time_range_mode isModelInvalid default_index_pattern default_timefield pivot_id pivot_rows pivot_label pivot_type annotations drilldown_url markdown markdown_css markdown_less markdown_scrollbars markdown_openLinksInNewTab markdown_vertical_align hide_last_value_indicator',
  series: 'id color split_mode palette metrics separate_axis axis_position axis_min axis_max axis_scale formatter value_template chart_type line_width point_size fill stacked label terms_field terms_size terms_order_by terms_direction terms_include terms_exclude split_filters split_color_mode filter offset_time hidden hide_in_legend override_index_pattern series_index_pattern series_interval series_time_field series_drop_last_bucket series_max_bars aggregate_by aggregate_function color_rules steps time_range_mode type',
  place: 'id type geoField filterByMapBounds scalingType applyGlobalQuery applyGlobalTime applyForceRefresh sortField sortOrder tooltipProperties topHitsSplitField topHitsSize topHitsGroupByTimeseries indexPatternRefName indexPatternId metrics requestType resolution',
}
const known = Object.fromEntries(Object.entries(SETTINGS).map(([k, v]) => [k, new Set(v.split(' '))])) as Record<keyof typeof SETTINGS, Set<string>>
/** Names what is different in a part, and every setting of it nobody here knows. */
const check = (o: unknown, as: keyof typeof SETTINGS, all: Differs, warn: Warn) => {
  if (!isObject(o)) return
  differs(o, all, warn)
  for (const [key, v] of Object.entries(o)) if (some(v) && !known[as].has(key)) warn(`Its setting "${key.slice(0, 60)}" is not known to Ryvista, and is left out`)
}
const on1 = (v: unknown) => v === true || v === 1 || v === '1'
const differs = (o: unknown, all: Differs, warn: Warn) => { if (isObject(o)) for (const [there, text] of all) if (there(o)) warn(text) }

// ---- queries

const word = (v: unknown) => (typeof v === 'number' && v >= 0 || typeof v === 'boolean' ? String(v) : `"${String(v).replace(/[\\"]/g, '\\$&')}"`)
const nameIn = (field: string) => field.replace(/[\s():<>"*{}\\]/g, '\\$&')
const unquoted = (q: string) => q.replace(/"(\\.|[^"\\])*"/g, '""')
const ANY: Asking = { ours: '', lucene: '' }
const both = (text: string): Asking => ({ ours: text, lucene: text })

/** Several conditions that are all meant. */
function together(all: Asking[]): Asking {
  const out = joined(all)
  if (!out) throw new Lost('It is searched in two languages at once, which cannot be put together')
  return out
}

/** Whether two conditions stand beside each other with nothing between them. */
function beside(q: string): boolean {
  const words = unquoted(q).replace(/[[{][^\]}]*[\]}]/g, 'x').replace(/:\s+/g, ':').split(/\s+|(?<=\()|(?=\))/).filter(w => w && !/^[()]+$/.test(w))
  const joins = (w: string | undefined) => w === undefined || /^(AND|OR|NOT|&&|\|\||!)$/.test(w)
  return words.some((w, i) => i > 0 && !joins(w) && !joins(words[i - 1]) && !/^[+!-]/.test(w))
}

/** A query box, as { query, language }. Without a language it is from the time when there was only that of the database. */
function queryOf(q: unknown, warn: Warn): Asking {
  const v = isObject(q) ? q.query : q
  if (typeof v === 'string') {
    if (isObject(q) && q.language === 'kuery') {
      const asked = fromKuery(v)
      if (!asked) warn(`Its query is none that Kibana could read, and stays as it is written: ${v.trim().slice(0, 100)}`)
      return asked ?? both(v.trim())
    }
    if (isObject(q) && q.language === 'lucene' && beside(v)) warn('In Kibana one of the words of its query was enough. Here all of them are meant: write OR between them')
    return fromLucene(v)
  }
  if (isObject(v) && isObject(v.query_string)) return fromLucene(text(v.query_string.query))
  if (isObject(v) && !v.match_all && Object.keys(v).length) warn('A query written as JSON is left out')
  return ANY
}

/** What a filter asks: its field and what is wanted of it. */
type Asked = { field: string; not: boolean } & ({ values: (string | number | boolean)[] } | { exists: true } | { range: Json })

function asked(f: Json): Asked | null {
  const meta = isObject(f.meta) ? f.meta : {}
  const q: Json = isObject(f.query) ? f.query : f
  const not = meta.negate === true
  const plain = (v: unknown) => ['string', 'number', 'boolean'].includes(typeof v)
  const exists = q.exists ?? f.exists
  if (isObject(exists) && typeof exists.field === 'string') return { field: exists.field, not, exists: true }
  const range = q.range ?? f.range
  if (isObject(range)) {
    const [field, ends] = Object.entries(range)[0] ?? []
    return field && isObject(ends) ? { field, not, range: ends } : null
  }
  const phrase = (x: Json): [string, string | number | boolean] | null => {
    const found = x.match_phrase ?? x.match ?? x.term
    if (!isObject(found)) return null
    const [field, v] = Object.entries(found)[0] ?? []
    const value = isObject(v) ? (v.query ?? v.value) : v
    // (of the words of a `match` one is enough, and that is no filter of ours)
    if (found === x.match && !(isObject(v) && v.type === 'phrase') && /\s/.test(String(value).trim())) return null
    return field && plain(value) ? [field, value] : null
  }
  const one = phrase(q)
  if (one) return { field: one[0], not, values: [one[1]] }
  const least = isObject(q.bool) ? (q.bool.minimum_should_match ?? 1) : 1
  const should = isObject(q.bool) && String(least) === '1' && Object.keys(q.bool).every(k => k === 'should' || k === 'minimum_should_match') ? list(q.bool.should).map(x => (isObject(x) ? phrase(x) : null)) : []
  if (should.length && should.every(x => x && x[0] === should[0]![0])) return { field: should[0]![0], not, values: should.map(x => x![1]) }
  if (q.match || q.bool) return null
  // (older ones say it only in `meta`)
  const values = Array.isArray(meta.params) ? meta.params : [isObject(meta.params) ? meta.params.query : undefined]
  if (/^phrases?$/.test(text(meta.type)) && typeof meta.key === 'string' && values.length && values.every(plain)) return { field: meta.key, not, values }
  return null
}

const on = (f: unknown): f is Json => isObject(f) && !(isObject(f.meta) && f.meta.disabled === true)

/** A filter in the words of a query, in one language or the other, or nothing when it has none. */
function inWords(f: Json, lucene: boolean): string | null {
  const [and, or, no] = lucene ? ['AND', 'OR', 'NOT'] : ['and', 'or', 'not']
  const meta = isObject(f.meta) ? f.meta : {}
  if (meta.type === 'combined') {
    const parts = list(meta.params).filter(on).map(x => inWords(x, lucene))
    if (!parts.length || parts.some(x => x === null)) return null
    return `${meta.negate === true ? `${no} ` : ''}(${parts.map(x => `(${x})`).join(text(meta.relation).toUpperCase() === 'OR' ? ` ${or} ` : ` ${and} `)})`
  }
  const a = asked(f)
  if (!a) return null
  const field = nameIn(a.field)
  let out
  if ('exists' in a) out = `${field}: *`
  else if ('values' in a) out = a.values.length === 1 ? `${field}: ${word(a.values[0])}` : `${field}: (${a.values.map(word).join(` ${or} `)})`
  else {
    const signs: Record<string, string> = { gte: '>=', gt: '>', lte: '<=', lt: '<' }
    const ends = Object.entries(a.range).filter(([k, v]) => signs[k] && v !== null && v !== undefined)
    if (!ends.length) return null
    out = ends.map(([k, v]) => `${field} ${signs[k]} ${word(v)}`).join(` ${and} `)
    if (lucene) {
      const { gte, gt, lte, lt } = a.range
      out = `${field}:${gt == null ? '[' : '{'}${word(gt ?? gte ?? '*').replace('"*"', '*')} TO ${word(lt ?? lte ?? '*').replace('"*"', '*')}${lt == null ? ']' : '}'}`
    } else if (ends.length > 1) out = `(${out})`
  }
  return a.not ? `${no} ${out}` : out
}

/** A filter as one of ours, which can be taken away with a click, or nothing. */
function asFilter(f: Json): Filter[] | null {
  const a = asked(f)
  if (!a) return null
  if ('exists' in a) return [{ op: a.not ? 'missing' : 'exists', field: a.field }]
  if ('values' in a) {
    if (a.not) return a.values.map(value => ({ op: 'is_not', field: a.field, value }))
    return [a.values.length === 1 ? { op: 'is', field: a.field, value: a.values[0]! } : { op: 'one_of', field: a.field, values: a.values }]
  }
  const { gte = null, lte = null, gt, lt } = a.range
  const end = (x: unknown) => x === null || typeof x === 'number'
  return !a.not && gt == null && lt == null && end(gte) && end(lte) && gte !== lte ? [{ op: 'between', field: a.field, from: gte, to: lte }] : null
}

/** A query and its filters, together. */
function narrowed(query: unknown, filters: unknown, warn: Warn, first: Asking[] = []): Asking {
  const parts = [...first, queryOf(query, warn)]
  for (const f of list(filters).filter(on)) {
    const words = { ours: inWords(f, false), lucene: inWords(f, true) }
    if (words.ours !== null || words.lucene !== null) parts.push(words)
    else warn(`A filter${text(f.meta?.alias) ? ` "${f.meta.alias}"` : ''} written as JSON is left out`)
  }
  return together(parts)
}

// ---- what is measured, and by what

type Measured = Measure & { label: string; shift: Before; query: Asking }
/** `first`: the number whose largest values are shown, where it is known. `rest`: what the others are put together as. */
type Bucket = { kind: 'time' } | { kind: 'terms'; field: string; size: number; first?: Measure | undefined; rest?: boolean } | { kind: 'filters'; all: { name: string; query: Asking }[] }
/** A chart as all three editors of Kibana mean it. */
type Chart = { kind: 'number' | 'line' | 'bars' | 'pie' | 'top' | 'heat' | 'table'; measures: Measured[]; buckets: Bucket[] }

const quoted = (field: string) => (/^[\p{L}_@][\p{L}\p{N}_.@]*$/u.test(field) ? field : `\`${field}\``)
const PLAIN: Record<string, Measure['op']> = { avg: 'avg', sum: 'sum', min: 'min', max: 'max', unique: 'unique' }

/** One number: a function of a field, perhaps only of some documents. */
function measure(op: string, field: string, asked: Asking, percent = 50): Measure {
  const query = textOf(asked)
  if (op === 'count') {
    const only = textOf(together([asked, field ? both(`${nameIn(field)}: *`) : ANY]))
    return only ? { op: 'formula', field: `count(${only})` } : { op: 'count', field: '' }
  }
  if (!field) throw new Lost('It measures no field')
  const ready = op === 'percentile' ? ({ 50: 'p50', 95: 'p95', 99: 'p99' } as Record<number, Measure['op']>)[percent] : PLAIN[op]
  if (ready && !query) return { op: ready, field }
  return { op: 'formula', field: `${op}(${quoted(field)}${op === 'percentile' ? `, ${percent}` : ''}${query ? `, ${query}` : ''})` }
}

const KNOWN = /^(count|avg|average|sum|min|max|unique|unique_count|median|percentile)$/

/** A formula of Lens in our words. */
export function formula(given: string, warn: Warn = () => {}): string {
  const written = given.replace(/\b(kql|lucene)(\s*=\s*)(?:'((?:\\.|[^'\\])*)'|"((?:\\.|[^"\\])*)")/gs, (_, language: string, is: string, one?: string, two?: string) =>
    `${language}${is}'${textOf(queryOf({ query: one?.replace(/\\'/g, "'") ?? two!.replace(/\\"/g, '"'), language: language === 'kql' ? 'kuery' : language }, warn)).replace(/'/g, "\\'")}'`)
  const bare = written.replace(/'(\\.|[^'\\])*'|"(\\.|[^"\\])*"|`[^`]*`/g, '""')
  const strange = [...bare.matchAll(/([a-zA-Z_]+)\s*\(/g)].map(m => m[1]!).find(f => !KNOWN.test(f))
  if (strange) throw new Lost(`Its formula uses ${strange}(), which Ryvista does not have`)
  const option = /\b(shift|reducedTimeRange)\s*=/.exec(bare)
  if (option) throw new Lost(`Its formula uses ${option[1]}=, which Ryvista does not have`)
  // (`count(field)` of Lens counts the documents that have the field. Here a word in `count()` is one that is looked for)
  const counted = written.trim().replace(/\bcount\(\s*(?:'([^'\\]+)'|"([^"\\]+)"|([\p{L}_@][\p{L}\p{N}_.@-]*))\s*(?:,\s*kql\s*=\s*'((?:\\.|[^'\\])*)'\s*)?\)/gu, (_, a?: string, b?: string, c?: string, only?: string) => {
    const field = (a ?? b ?? c)!
    return `count(${textOf(together([/^(___records___|Records)$/.test(field) ? ANY : both(`${nameIn(field)}: *`), both((only ?? '').replace(/\\'/g, "'"))]))})`
  })
  if (/\bcount\(\s*(?!(kql|lucene)\s*=)['"\p{L}_@][^:()]*,/u.test(counted)) throw new Lost('Its formula counts a field in a way Ryvista does not know')
  // (Lens lets names of fields stand in quotes)
  const out = counted.replace(/\b([a-z_]+\(\s*)(?:'([^'\\]+)'|"([^"\\]+)")(?=\s*[,)])/g, (_, before: string, a?: string, b?: string) => `${before}${quoted((a ?? b)!)}`)
  // (and a - in a name is none to take away here)
  return out.replace(/\b([a-z_]+\(\s*)([\p{L}_@][\p{L}\p{N}_.@-]*)(?=\s*[,)])/gu, (_, before: string, field: string) => `${before}${quoted(field)}`)
}

const shiftOf = (v: unknown): Before | null => {
  const s = text(v).trim()
  return !s ? '' : s === 'previous' ? 'same' : /^(1d|24h)$/.test(s) ? 'day' : /^(1w|7d)$/.test(s) ? 'week' : null
}
const shifted = (v: unknown) => {
  const s = shiftOf(v)
  if (s === null) throw new Lost(`It shows the time ${text(v)} before, and Ryvista compares with a day, a week or the time right before`)
  return s
}

const LENS: Record<string, string> = { count: 'count', average: 'avg', sum: 'sum', min: 'min', max: 'max', unique_count: 'unique', median: 'percentile', percentile: 'percentile' }
const CALLED: Record<string, string> = {
  last_value: 'the last value of a field', moving_average: 'a moving average', cumulative_sum: 'a running total', differences: 'the difference to the time before',
  counter_rate: 'the rate of a counter', standard_deviation: 'a standard deviation', percentile_rank: 'a percentile rank', static_value: 'a fixed number',
}

function lensMeasure(c: Json, warn: Warn): Measured {
  const op = text(c.operationType)
  if (op !== 'formula' && !LENS[op]) throw new Lost(`It shows ${CALLED[op] ?? `"${op}"`}, which Ryvista does not have`)
  if (c.timeScale) warn(`The number stands for each bar, not per ${({ s: 'second', m: 'minute', h: 'hour', d: 'day' } as Json)[c.timeScale] ?? c.timeScale}`)
  if (c.reducedTimeRange) throw new Lost(`It looks only at the last ${c.reducedTimeRange} of the time`)
  check(c, 'column', [], warn)
  check(c.params, 'measure', COLUMN, warn)
  const query = queryOf(c.filter, warn)
  const field = /^(___records___|Records)$/.test(text(c.sourceField)) ? '' : text(c.sourceField)
  const percent = op === 'percentile' ? Number(c.params?.percentile ?? 95) : 50
  const m: Measure = op === 'formula' ? { op, field: formula(text(c.params?.formula), warn) } : measure(LENS[op]!, field, query, percent)
  if (op === 'formula' && textOf(query)) throw new Lost('Its formula has a filter of its own')
  return { ...m, label: c.customLabel || op === 'formula' ? text(c.label) : '', shift: shifted(c.timeShift), query: ANY }
}

/** What else a number may be, where it is only asked which one it is. */
const quietly = <T,>(f: () => T): T | undefined => { try { return f() } catch { return undefined } }

function lensBucket(c: Json, columns: Json, warn: Warn): Bucket {
  const p = isObject(c.params) ? c.params : {}
  check(c, 'column', [], warn)
  if (c.operationType === 'date_histogram') {
    check(p, 'bars', BARS, warn)
    if (some(p.interval) && p.interval !== 'auto') warn(every(p.interval))
    return { kind: 'time' }
  }
  if (c.operationType === 'terms') {
    if (list(p.secondaryFields).length) throw new Lost('It counts by several fields put together. Make a computed field of them first')
    check(p, 'values', VALUES, warn)
    const by = p.orderBy?.type === 'custom' ? p.orderAgg : p.orderBy?.type === 'column' ? columns[p.orderBy.columnId] : undefined
    return { kind: 'terms', field: text(c.sourceField), size: Number(p.size) || 5, rest: p.otherBucket === true, first: isObject(by) ? quietly(() => lensMeasure(by, () => {})) : undefined }
  }
  if (c.operationType === 'filters') return { kind: 'filters', all: list(p.filters).filter(isObject).map(f => { const query = queryOf(f.input, warn); return { name: text(f.label) || textOf(query) || 'All', query } }) }
  throw new Lost(c.operationType === 'range' ? 'It counts by ranges of a number, which Ryvista does not' : `It counts by "${c.operationType}", which Ryvista does not`)
}

/** What goes into a panel besides the chart itself. */
type Frame = { title: string; query: Asking; width: Panel['width']; index: string }

/** One chart of Kibana as the panels that show the same. */
function panelsOf(c: Chart, f: Frame, warn: Warn): Panel[] {
  const sets = c.buckets.find(b => b.kind === 'filters')
  if (sets?.kind === 'filters') {
    // (several of them multiply)
    const all = c.buckets.reduce((n, b) => n * (b.kind === 'filters' ? b.all.length : 1), 1)
    if (!all || all > PANELS || sets.all.length > 8) throw new Lost('It is split by too many filters')
    warn(`It was split by ${sets.all.length} filters: each has a panel of its own`)
    const rest = { ...c, buckets: c.buckets.filter(b => b !== sets) }
    return sets.all.flatMap(s => panelsOf(rest, { ...f, title: [f.title, s.name].filter(Boolean).join(': '), query: together([f.query, s.query]), width: rest.buckets.length ? f.width : 1 }, warn))
  }
  // a number of another time belongs to the same number of this one
  let now = c.measures.filter(m => !m.shift)
  const before = (m: Measured) => c.measures.find(x => x.shift && x.op === m.op && x.field === m.field)?.shift ?? ''
  for (const m of c.measures) if (m.shift && !now.some(x => before(x) === m.shift)) warn('A number of an earlier time stood alone, and is left out')
  if (!now.length) throw new Lost(c.measures.length ? 'It shows only an earlier time' : 'It shows no number')

  const time = c.buckets.some(b => b.kind === 'time')
  const terms = c.buckets.filter(b => b.kind === 'terms')
  const [one, two] = terms
  // the largest values of which number: of several in a table it is the first one, and where it is another one that is told
  const counted = (m: Measure) => (m.op === 'formula' ? 'count' : m.op === 'count' ? 'count' : `${m.op} ${m.field}`)
  const first = one?.first
  if (c.kind === 'table' && first) now = [...now.filter(m => counted(m) === counted(first)), ...now.filter(m => counted(m) !== counted(first))]
  const other = first && (c.kind === 'table' ? now.slice(0, 1) : now).find(m => counted(m) !== counted(first))
  if (other) warn(`It showed the values of ${one!.field} with the largest "${measureName(first)}". Here they are those with the largest "${measureName(other.op === 'formula' ? { op: 'count', field: '' } : other)}"`)
  const rows = ROWS.find(r => r >= (one?.size ?? 10)) ?? 50
  const make = (kind: Kind, m: Measured, more: Partial<Panel>): Panel => {
    const title = now.length > 1 && !more.more?.length ? [f.title, m.label || measureName(m)].filter(Boolean).join(': ') : f.title || (kind === 'number' ? m.label : '')
    const p = { ...EMPTY, kind, op: m.op, field: m.field, title, query: textOf(together([f.query, m.query])), index: f.index, width: f.width, rows, before: before(m), ...more }
    const out = tidy(p)
    if (p.before && !out.before) warn('The comparison with an earlier time is left out')
    return out
  }
  const each = (kind: Kind, more: Partial<Panel>) => {
    if (now.length > 1) warn(`It had ${now.length} numbers in one chart: each has a panel of its own`)
    return now.map(m => make(kind, m, more))
  }
  /** So many of its values are drawn at once. */
  const drawn = (most: number) => {
    if (one && one.size !== most) warn(`It showed ${one.size} values of ${one.field}. Here it shows the ${most} largest`)
    if (one?.rest && c.kind !== 'pie') warn(OTHERS)
  }
  const tooMany = (most: number) => { if (terms.length > most) warn(`It was split by ${terms.length} fields. Here it is by ${terms.slice(0, most).map(t => t.field).join(' and ')}`) }

  if (c.kind === 'heat') {
    if (time && one) { tooMany(1); drawn(HEAT); return each('heat', { by: one.field }) }
    if (one && two) { if (two.size !== HEAT) warn(`It showed ${two.size} values of ${two.field}. Here it shows the ${HEAT} largest`); drawn(HEAT) }
    if (one && two) return each('heat', { by: two.field, and: one.field })
  }
  if (time) {
    if (c.kind === 'table' || c.kind === 'heat') warn('It was a table of times. Here it is a chart, which has a button to see it as a table')
    tooMany(1)
    drawn(SERIES)
    const by = one?.field ?? ''
    // (averages are not put on each other)
    return each(c.kind === 'line' || (by && !now.every(stacks)) ? 'line' : 'bars', { by })
  }
  if (!one) return each('number', { width: now.length > 1 ? 1 : f.width === 4 ? 2 : f.width })
  if (c.kind === 'pie' && now.every(stacks)) { tooMany(1); drawn(SERIES); return each('pie', { by: one.field }) }
  if (c.kind !== 'table' && !(two && c.kind !== 'pie') && now.length === 1) { tooMany(1); drawn(rows); return each('top', { by: one.field }) }
  tooMany(2)
  drawn(rows)
  if (two && two.size !== WITHIN) warn(`It showed ${two.size} values of ${two.field} for each of ${one.field}. Here it shows the ${WITHIN} largest`)
  if (now.length > MORE + 1) warn(`It shows the first ${MORE + 1} numbers`)
  if (c.kind !== 'table') warn('It was a chart of several values side by side. Here it is a table')
  return [make('table', now[0]!, { by: one.field, and: two?.field ?? '', more: now.slice(1, MORE + 1).map(({ op, field }) => ({ op, field })) })]
}

// ---- the three editors

/** A data view as it is named in a chart: by its id, or as a whole. */
type Looked = { title: string; /** Nothing: nobody knows. Empty: it has none. */ time: string | null }
/** `look`: the indices of a data view. `bars`: the time the bars of a chart stand on. `time`: the one it goes by, where that is said in the chart. */
type Look = (view: unknown, said?: { bars?: string; time?: string }) => string
type Around = Frame & { refs: Ref[]; index: string; look: Look; warn: Warn; ask: (name: string, esql: string) => void }

// (names are compared as they are: a file may hold an expression that takes for ever)
const of = (refs: Ref[], is: (name: string) => boolean) => refs.find(r => is(r.name) && r.type === 'index-pattern')?.id
const ofSearch = (refs: Ref[]) => of(refs, n => n.endsWith('searchSourceJSON.index'))

function lens(a: Json, x: Around): Panel[] {
  const state = open(a.state)
  if (!isObject(state)) throw new Lost('It is written in a way Ryvista does not know')
  const sources: Json = state.datasourceStates ?? {}
  const v: Json = state.visualization ?? {}
  const asked = [...Object.values<any>(sources.textBased?.layers ?? {})].map(l => text(l?.query?.esql)).filter(Boolean)
  if (asked.length || text(state.query?.esql)) {
    x.ask(x.title || 'ES|QL', asked[0] ?? state.query.esql)
    throw new Lost('It asks in ES|QL. The question is under "Saved", as a search')
  }
  const layers: Json = (sources.formBased ?? sources.indexpattern)?.layers ?? {}
  const refs = [...x.refs, ...list(state.internalReferences)]
  const views: Json = state.adHocDataViews ?? {}
  check(state, 'state', [], x.warn)
  const type = text(a.visualizationType)

  const chart = (id: string, kind: Chart['kind'], measures: unknown[], buckets: unknown[]): Panel[] => {
    const layer = layers[id]
    if (!isObject(layer?.columns)) throw new Lost('It has no data')
    const columns: Json = layer.columns
    const there = (ids: unknown[]) => ids.filter((c): c is string => typeof c === 'string' && isObject(columns[c])).map(c => columns[c] as Json)
    check(layer, 'layer', LAYER, x.warn)
    const view = of(refs, n => n.endsWith(`layer-${id}`)) ?? text(layer.indexPatternId)
    const bars = text(there(buckets).find(c => c.operationType === 'date_histogram')?.sourceField)
    const index = x.look(Object.hasOwn(views, view) && text(views[view]?.title) ? views[view] : view, { bars })
    const query = narrowed(state.query, state.filters, x.warn, [x.query])
    return panelsOf({ kind, measures: there(measures).map(c => lensMeasure(c, x.warn)), buckets: there(buckets).map(c => lensBucket(c, columns, x.warn)) }, { ...x, query, index }, x.warn)
  }

  if (type === 'lnsXY') {
    const all = list(v.layers).filter(isObject)
    const data = all.filter(l => (l.layerType ?? 'data') === 'data' && list(l.accessors).length)
    if (all.some(l => l.layerType === 'referenceLine')) x.warn('The line of a limit is left out')
    if (all.some(l => l.layerType === 'annotations')) x.warn('The marks of events are left out')
    if (data.some(l => /percentage/.test(l.seriesType))) x.warn(SHARES)
    check(v, 'xy', [], x.warn)
    for (const l of data) check(l, 'lines', XY, x.warn)
    return data.flatMap(l => chart(l.layerId, /line|area/.test(l.seriesType ?? v.preferredSeriesType) ? 'line' : 'bars', list(l.accessors), [l.xAccessor, ...list(l.splitAccessors), l.splitAccessor]))
  }
  if (type === 'lnsPie') {
    for (const l of list(v.layers)) check(l, 'pie', PIE, x.warn)
    return list(v.layers).filter(isObject).flatMap(l => chart(l.layerId, 'pie', list(l.metrics).length ? list(l.metrics) : [l.metric], [...list(l.primaryGroups ?? l.groups), ...list(l.secondaryGroups)]))
  }
  if (type === 'lnsDatatable') { check(v, 'table', TABLE, x.warn); for (const c of list(v.columns)) check(c, 'cells', CELLS, x.warn) }
  if (type === 'lnsHeatmap') check(v, 'heat', [], x.warn)
  if (type === 'lnsTagcloud') check(v, 'tags', [], x.warn)
  if (type === 'lnsDatatable') return chart(v.layerId, 'table', ...sides(list(v.columns).filter(c => !c?.hidden).map(c => c?.columnId), layers[v.layerId]?.columns))
  if (type === 'lnsHeatmap') return chart(v.layerId, 'heat', [v.valueAccessor], [v.xAccessor, v.yAccessor])
  if (type === 'lnsTagcloud') return chart(v.layerId, 'top', [v.valueAccessor], [v.tagAccessor])
  if (type === 'lnsGauge') x.warn('It was a gauge. Here it is the number alone')
  if (type === 'lnsMetric' || type === 'lnsLegacyMetric' || type === 'lnsGauge') {
    check(v, 'number', type === 'lnsGauge' ? [] : NUMBER, x.warn)
    if (v.secondaryMetricAccessor) x.warn('The second, small number has a panel of its own')
    return chart(v.layerId, 'number', [v.metricAccessor ?? v.accessor, v.secondaryMetricAccessor], [v.breakdownByAccessor])
  }
  throw new Lost(type === 'lnsChoropleth' ? 'It colours countries on a map, which Ryvista does not' : 'It is a kind of chart Ryvista does not have')
}

/** The columns of a table: numbers, and what they are counted by. */
function sides(ids: unknown[], columns: Json = {}): [unknown[], unknown[]] {
  const isBucket = (id: unknown) => columns[id as string]?.isBucketed === true
  return [ids.filter(id => !isBucket(id)), ids.filter(isBucket)]
}

const AGGS: Record<string, string> = { count: 'count', avg: 'avg', sum: 'sum', min: 'min', max: 'max', cardinality: 'unique', median: 'percentile' }
const DRAWN: Record<string, Chart['kind']> = {
  line: 'line', area: 'line', histogram: 'bars', horizontal_bar: 'bars', pie: 'pie', table: 'table', tagcloud: 'top', heatmap: 'heat', metric: 'number', gauge: 'number', goal: 'number',
}
const OTHER: Record<string, string> = { vega: 'Vega', timelion: 'Timelion', region_map: 'an old map of regions', tile_map: 'an old map' }

/** The older editors. `state`: what the visualization is, `source`: what it searches. */
function visualization(state: Json, source: Json, x: Around): Panel[] {
  const params: Json = state.params ?? {}
  if (state.type === 'markdown') return [words(text(params.markdown), x)]
  if (state.type === 'metrics') return tsvb(params, x)
  const kind = Object.hasOwn(DRAWN, state.type) ? DRAWN[state.type] : undefined
  if (!kind) throw new Lost(`It is made with ${OTHER[state.type] ?? `"${state.type}"`}, which Ryvista does not have`)
  const aggs = list(state.aggs).filter(a => isObject(a) && a.enabled !== false)
  check(params, 'old', OLD, x.warn)
  const numberOf = (type: string, p: Json): Measure => {
    if (!AGGS[type]) throw new Lost(`It shows "${type}", which Ryvista does not have`)
    return measure(AGGS[type]!, text(p.field), ANY)
  }
  /** What the largest values were asked of: the number of documents, one of the numbers, or one of its own. */
  const firstOf = (p: Json) => quietly((): Measure | undefined => {
    if (p.orderBy === '_count') return { op: 'count', field: '' }
    const by = p.orderBy === 'custom' ? open(p.orderAgg) : aggs.find(a => a.id !== undefined && String(a.id) === text(p.orderBy).split('.')[0])
    if (!isObject(by)) return undefined
    return by.type === 'percentiles' ? measure('percentile', text(by.params?.field), ANY, Number(text(p.orderBy).split('.').slice(1).join('.')) || 50) : numberOf(by.type, by.params ?? {})
  })
  const measures = aggs.filter(a => a.schema === 'metric' || a.schema === 'radius').flatMap((a): Measured[] => {
    const p: Json = a.params ?? {}
    const made = (m: Measure): Measured => ({ ...m, label: text(p.customLabel), shift: shifted(p.timeShift), query: ANY })
    if (a.schema === 'radius') { x.warn('The size of its points is left out'); return [] }
    check(p, 'number_of', [[o => some(o.json), JSONED]], x.warn)
    if (a.type === 'percentiles') return list(p.percents).map(n => made(measure('percentile', text(p.field), ANY, Number(n))))
    return [made(numberOf(a.type, p))]
  })
  if (aggs.some(a => a.schema === 'split')) x.warn('It was split into several charts. Here it is one')
  const buckets = aggs.filter(a => ['segment', 'group', 'bucket'].includes(a.schema)).sort((a, b) => Number(b.schema === 'segment') - Number(a.schema === 'segment')).map((a): Bucket => {
    const p: Json = a.params ?? {}
    if (a.type === 'date_histogram') {
      check(p, 'bars', BARS, x.warn)
      const width = p.interval === 'custom' ? p.customInterval : p.interval
      if (some(width) && width !== 'auto') x.warn(every(({ s: 'a second', m: 'a minute', h: 'an hour', d: 'a day', w: 'a week', M: 'a month', y: 'a year' } as Json)[width] ?? width))
      return { kind: 'time' }
    }
    if (a.type === 'terms' || a.type === 'significant_terms') {
      check(p, 'values', VALUES, x.warn)
      if (a.type === 'significant_terms') x.warn('It showed unusual values. Here the most frequent ones are shown')
      return { kind: 'terms', field: text(p.field), size: Number(p.size) || 5, rest: p.otherBucket === true, first: firstOf(p) }
    }
    if (a.type === 'filters') check(p, 'sets', [[o => some(o.json), JSONED]], x.warn)
    if (a.type === 'filters') return { kind: 'filters', all: list(p.filters).filter(isObject).map(f => { const query = queryOf(f.input, x.warn); return { name: text(f.label) || textOf(query) || 'All', query } }) }
    throw new Lost(a.type === 'range' || a.type === 'histogram' ? 'It counts by ranges of a number, which Ryvista does not' : `It counts by "${a.type}", which Ryvista does not`)
  })
  const view = ofSearch(x.refs) ?? source.index
  const bars = text(aggs.find(a => a.type === 'date_histogram')?.params?.field)
  return panelsOf({ kind, measures: measures.length ? measures : [{ op: 'count', field: '', label: '', shift: '', query: ANY }], buckets },
    { ...x, query: narrowed(source.query, source.filter, x.warn, [x.query]), index: x.look(view, { bars }) }, x.warn)
}

function words(markdown: string, x: Around): Panel {
  if (!markdown.trim()) throw new Lost('It is an empty text')
  if (markdown.length > WORDS) x.warn(`Its text has ${markdown.length.toLocaleString('en')} letters. Here are the first ${WORDS.toLocaleString('en')}`)
  return tidy({ ...EMPTY, kind: 'text', title: x.title, width: x.width, text: markdown })
}

/** "TSVB". */
function tsvb(params: Json, x: Around): Panel[] {
  const kind = ({ timeseries: 'line', metric: 'number', gauge: 'number', top_n: 'top', table: 'table', markdown: 'text' } as Record<string, Chart['kind'] | 'text'>)[params.type ?? 'timeseries']
  if (kind === 'text') {
    if (/\{\{/.test(text(params.markdown))) throw new Lost('It is a text with numbers in it')
    return [words(text(params.markdown), x)]
  }
  if (!kind) throw new Lost(`It is a "${params.type}"`)
  const pattern = params.index_pattern
  const view = of(x.refs, n => (text(params.index_pattern_ref_name) ? n === params.index_pattern_ref_name : n.startsWith('metrics_'))) ?? (isObject(pattern) ? pattern : '')
  const time = text(params.time_field)
  const index = x.look(view || (typeof pattern === 'string' && pattern.trim() ? { title: pattern.trim() } : ''), time ? { time } : {})
  check(params, 'tsvb', TSVB, x.warn)
  if (kind === 'line' && some(params.interval) && !/^(auto$|>=)/.test(text(params.interval))) x.warn(every(params.interval))
  const base = narrowed(params.filter, [], x.warn, [x.query])
  if (kind === 'number' && params.time_range_mode !== 'entire_time_range') x.warn('It showed the last moment only. Here it is the whole time')
  const shown = list(params.series).filter(s => isObject(s) && !s.hidden)
  const all = shown.filter(s => !text(s.offset_time).trim())
  if (!all.length && shown.length) throw new Lost('It shows only an earlier time')
  if (all.length < shown.length) x.warn('A number of an earlier time stood alone, and is left out')
  const parts = all.map(s => {
    check(s, 'series', TSVB, x.warn)
    const metrics = list(s.metrics).filter(isObject)
    if (metrics.length !== 1) throw new Lost('It reckons with several numbers one after the other. A formula may do the same')
    const m = metrics[0]!
    let found: Measure[]
    if (m.type === 'filter_ratio') {
      const [a, b] = [m.numerator, m.denominator].map(q => queryOf(q, x.warn))
      const op = AGGS[m.metric_agg ?? 'count']
      if (!op) throw new Lost(`It shows a share of "${m.metric_agg}"`)
      const side = (q: Asking) => { const y = measure(op, op === 'count' ? '' : text(m.field), q); return y.op === 'formula' ? y.field : y.op === 'count' ? 'count()' : `${y.op}(${quoted(y.field)})` }
      found = [{ op: 'formula', field: `${side(a!)} / ${side(b!)}` }]
    } else if (m.type === 'percentile') found = list(m.percentiles).map(p => measure('percentile', text(m.field), ANY, Number(p?.value)))
    else if (AGGS[m.type]) found = [measure(AGGS[m.type]!, m.type === 'count' ? '' : text(m.field), ANY)]
    else throw new Lost(`It shows "${m.type}", which Ryvista does not have`)
    const buckets: Bucket[] = kind === 'line' ? [{ kind: 'time' }] : []
    // (the largest by the number of documents, when nothing else is said)
    const first: Measure | undefined = !text(s.terms_order_by) || s.terms_order_by === '_count' ? { op: 'count', field: '' } : s.terms_order_by === m.id ? found[0] : undefined
    if (/^_(key|term)$/.test(text(s.terms_order_by))) x.warn(VALUES[1]![1])
    const by = [kind === 'table' ? params.pivot_id : s.split_mode === 'terms' ? s.terms_field : []].flat()
    if (by.length > 1) x.warn(`It was split by ${by.length} fields. Here it is by ${text(by[0])}`)
    if (kind === 'table') buckets.push({ kind: 'terms', field: text(by[0]), size: Number(params.pivot_rows) || 10 })
    else if (s.split_mode === 'terms') buckets.push({ kind: 'terms', field: text(by[0]), size: Number(s.terms_size) || 10, first })
    else if (s.split_mode === 'filters') buckets.push({ kind: 'filters', all: list(s.split_filters).filter(isObject).map(f => { const query = queryOf(f.filter, x.warn); return { name: text(f.label) || textOf(query) || 'All', query } }) })
    const query = queryOf(s.filter, x.warn)
    return { measures: found.map((y): Measured => ({ ...y, label: text(s.label), shift: '', query })), buckets, kind: kind === 'line' && s.chart_type === 'bar' ? 'bars' as const : kind }
  })
  if (!parts.length) throw new Lost('It shows no number')
  // the rows of a table have all their numbers beside each other
  if (kind === 'table' && parts.every(p => p.measures.every(m => !textOf(m.query)))) return panelsOf({ kind, buckets: parts[0]!.buckets, measures: parts.flatMap(p => p.measures) }, { ...x, query: base, index }, x.warn)
  if (parts.length > 1) x.warn(`It had ${parts.length} numbers in one chart: each has a panel of its own`)
  return parts.flatMap(p => panelsOf(p, { ...x, query: base, index, title: parts.length > 1 ? [x.title, p.measures[0]!.label].filter(Boolean).join(': ') : x.title }, x.warn))
}

function map(a: Json, x: Around): Panel[] {
  const layers = list(a.layerListJSON).filter(isObject)
  const found = layers.filter(l => isObject(l.sourceDescriptor) && typeof l.sourceDescriptor.geoField === 'string')
  if (!found.length) throw new Lost('It is a map without places of documents')
  if (layers.some(l => !found.includes(l) && (list(l.joins).some(j => j?.right) || text(l.sourceDescriptor?.type) && !/^(EMS_TMS|EMS_XYZ|WMS|KIBANA_TILEMAP)$/.test(l.sourceDescriptor.type)))) x.warn('A layer of the map that shows no places of documents is left out')
  if (found.length > 1) x.warn('The map had several layers: each has a panel of its own')
  return found.map(l => {
    const s: Json = l.sourceDescriptor
    const view = (s.indexPatternRefName && of(x.refs, n => n === s.indexPatternRefName)) || text(s.indexPatternId)
    check(s, 'place', PLACES, x.warn)
    if (list(l.joins).some(j => j?.right)) x.warn('What was joined to the places is left out')
    return tidy({ ...EMPTY, kind: 'map', by: s.geoField, title: x.title, width: x.width, query: textOf(narrowed(open(a.mapStateJSON)?.query, open(a.mapStateJSON)?.filters, x.warn, [x.query, queryOf(l.query, x.warn)])), index: x.look(view) })
  })
}

// ---- a dashboard

const UNIT: Record<string, number> = { s: 1000, m: 60_000, h: 3_600_000, d: 86_400_000, w: 7 * 86_400_000, M: 30 * 86_400_000, y: 365 * 86_400_000 }

/** A time of Kibana that begins with a whole day, week or year is not the same as the last so many hours. */
const rounded = (from: unknown, to: unknown) => /\/[smhdwMy]$/.test(text(from)) && rangeOf(from, to) !== null && /^now/.test(text(from))
const ROUNDED = 'Its time began with a whole day, week or year, like "today". Here it is the last so many hours or days'

/** "now-7d" to "now", "now/d" or two moments. */
export function rangeOf(from: unknown, to: unknown): Range | null {
  const last = /^now-(\d+)([smhdwMy])(\/[smhdwMy])?$/.exec(text(from))
  if (last && /^now(\/[smhdwMy])?$/.test(text(to))) return { last: Number(last[1]) * UNIT[last[2]!]! }
  const whole = /^now\/([hdwMy])$/.exec(text(from))
  if (whole && /^now(\/[hdwMy])?$/.test(text(to))) return { last: UNIT[whole[1]!]! }
  const [a, b] = [from, to].map(t => Date.parse(text(t)))
  return a! < b! ? { from: a!, to: b! } : null
}

/** The time something was saved with, and a word when it is not quite the same. */
function timeKept(from: unknown, to: unknown, warn: Warn): Range | null {
  const range = rangeOf(from, to)
  if (!range) warn('Its time is not known to Ryvista. It begins with the last 24 hours')
  else if (rounded(from, to)) warn(ROUNDED)
  return range
}

const PARTS: Record<string, string> = { links: 'links to other dashboards', image: 'a picture' }

/** A name nobody has yet: "Logs", or else "Logs (2)". */
export function freeName(name: string, taken: { has: (name: string) => boolean }): string {
  for (let i = 1; ; i++) { const next = i === 1 ? name : `${name} (${i})`; if (!taken.has(next)) return next }
}

/** Everything in a file. `names`: the indices of data views that are not in it, as someone has given them. */
export function bring(things: Thing[], names: Record<string, string> = {}): Bringing {
  const at = new Map(things.map(t => [`${t.type} ${t.id}`, t]))
  const searches: Brought[] = []
  const used = new Set<Thing>()
  const usual = text(things.find(t => t.type === 'config' && text(t.attributes.defaultIndex))?.attributes.defaultIndex)
  let needs = new Set<string>()
  const viewOf = (given: unknown): Looked => {
    // (one that was made for this chart alone stands in it as a whole)
    if (isObject(given) && text(given.title).trim()) return { title: text(given.title).trim(), time: typeof given.timeFieldName === 'string' ? given.timeFieldName : null }
    const id = text(isObject(given) ? given.id : given) || usual || USUAL
    const found = at.get(`index-pattern ${id}`)?.attributes
    if (text(found?.title)) return { title: text(found!.title), time: text(found!.timeFieldName) }
    const named = Object.hasOwn(names, id) ? text(names[id]).trim() : ''
    if (named) return { title: named, time: null }
    // (the views of Elastic itself are called as their indices)
    if (/[*]/.test(id)) return { title: id, time: null }
    needs.add(id)
    return { title: '', time: null }
  }
  /** Reads one thing. What is broken in it takes nothing else with it. */
  const one = (name: string, page: View['page'], read: () => Brought[]): Brought[] => {
    const outer = needs
    needs = new Set()
    try { return read().map(b => ({ ...b, needs: [...needs] })) } catch (e) {
      console.warn(name, e)
      return [{ name, of: 1, kept: 0, needs: [], notes: [{ panel: name, text: 'It is written in a way Ryvista does not know', lost: true }], view: { ...START, page } }]
    } finally { needs = outer }
  }
  const searchOf = (name: string, a: Json, refs: Ref[]): Brought => one(name, 'search', () => [readSearch(name, a, refs)])[0]!
  const readSearch = (name: string, a: Json, refs: Ref[]): Brought => {
    // (newer ones have tabs)
    const tabs = list(a.tabs).filter(t => isObject(t) && isObject(t.attributes))
    const t: Json = tabs.length ? { ...a, ...tabs[0].attributes } : a
    const source = open(t.kibanaSavedObjectMeta?.searchSourceJSON) ?? {}
    const notes: Note[] = []
    const warn = (text: string) => notes.push({ panel: '', text, lost: false })
    if (tabs.length > 1) warn(`It has ${tabs.length} tabs. Here is the first one`)
    const range = t.timeRestore ? timeKept(t.timeRange?.from, t.timeRange?.to, warn) : null
    if (text(source.query?.esql)) return { name, of: 1, kept: 1, notes, needs: [], view: { ...START, page: 'esql', esql: source.query.esql, ...(range && { range }) } }
    const { title: index, time } = viewOf(ofSearch(refs) ?? source.index)
    const { filters, query } = narrow(source.query, source.filter, warn)
    // (older ones have a single pair, newer ones a list of them)
    const sort = list(t.sort)
    const [field, way] = (Array.isArray(sort[0]) ? sort[0] : sort).map(text) as string[]
    const further = Array.isArray(sort[0]) ? sort.slice(1).map(s => text(list(s)[0])).filter(f => f && f !== '_doc') : []
    if (further.length) warn(`It was also in the order of ${further.join(', ')}. Here it is in the order of ${field} alone`)
    return { name, of: 1, kept: 1, notes, needs: [], view: { ...START, index, query, filters, timeField: time ?? '', columns: list(t.columns).filter(c => typeof c === 'string' && c !== '_source'), sort: field && field !== (time ?? '@timestamp') && field !== '_score' ? field : '', oldestFirst: way === 'asc', ...(range && { range }) } }
  }

  const dashboards = things.filter(t => t.type === 'dashboard').flatMap(d => one(text(d.attributes.title).trim() || 'Dashboard', 'dashboard', () => dashboard(d, { at, viewOf, search: s => searches.push(s), searchOf, used })))
  for (const t of things) if (t.type === 'search') searches.push(searchOf(text(t.attributes.title) || t.id, t.attributes, t.references))
  // (a name is the place where a thing is kept: two with the same one would leave only the last)
  const taken = new Set<string>()
  const named = (b: Brought) => { const name = freeName(b.name, taken); taken.add(name); return { ...b, name } }
  const same = (a: Brought, b: Brought) => a.name === b.name && JSON.stringify(a.view) === JSON.stringify(b.view)
  const different = searches.filter((s, i) => searches.findIndex(x => same(x, s)) === i)
  const all = { dashboards: dashboards.map(named), searches: different.map(named) }
  const left = things.filter(t => !used.has(t) && !/^(dashboard|search|index-pattern|config|config-global|tag)$/.test(t.type)).map(t => `${text(t.attributes.title).trim() || t.id} (${t.type})`)
  return { ...all, left, unknown: [...new Set([...all.dashboards, ...all.searches].flatMap(b => b.needs))] }
}

/** The filters that can be ours, and the rest as a query. */
function narrow(q: unknown, all: unknown, warn: Warn): { filters: Filter[]; query: string } {
  const filters: Filter[] = []
  const rest: Json[] = []
  for (const f of list(all).filter(on)) { const ours = asFilter(f); if (ours) filters.push(...ours); else rest.push(f) }
  try { return { filters, query: textOf(narrowed(q, rest, warn)) } } catch (e) {
    warn((e as Error).message)
    return { filters, query: textOf(queryOf(q, warn)) }
  }
}

type Tools = { at: Map<string, Thing>; viewOf: (view: unknown) => Looked; search: (s: Brought) => void; searchOf: (name: string, a: Json, refs: Ref[]) => Brought; used: Set<Thing> }

function dashboard(d: Thing, t: Tools): Brought[] {
  const a = d.attributes
  const name = text(a.title).trim() || 'Dashboard'
  const notes: Note[] = []
  const source = open(a.kibanaSavedObjectMeta?.searchSourceJSON) ?? {}
  const { filters, query } = narrow(source.query, source.filter, text => notes.push({ panel: '', text, lost: false }))
  const controls: string[] = []
  const choose = (c: Json) => {
    const field = text(c.fieldName)
    if (!field || /esql|time_?slider/i.test(text(c.type))) { notes.push({ panel: '', text: `A control of another kind${some(c.type) ? ` ("${text(c.type)}")` : ''} is left out${some(c.selectedOptions) || some(c.value) ? ', with what was chosen in it' : ''}`, lost: false }); return }
    if (controls.includes(field)) return
    // (what is chosen in it still holds)
    if (controls.length < CONTROLS) controls.push(field)
    else notes.push({ panel: '', text: `It has more than ${CONTROLS} fields to choose from: ${field} is not among them`, lost: false })
    if (c.existsSelected === true) filters.push({ op: c.exclude ? 'missing' : 'exists', field })
    const chosen = list(c.selectedOptions).filter(v => ['string', 'number', 'boolean'].includes(typeof v))
    if (chosen.length) filters.push(...(c.exclude ? chosen.map((value): Filter => ({ op: 'is_not', field, value })) : [chosen.length === 1 ? { op: 'is', field, value: chosen[0] } as Filter : { op: 'one_of', field, values: chosen } as Filter]))
    const ends = Array.isArray(c.value) ? c.value.map(v => (v === '' || v === null || Number.isNaN(Number(v)) ? null : Number(v))) : []
    if (ends.length === 2 && ends.some(v => v !== null)) filters.push({ op: 'between', field, from: ends[0]!, to: ends[1]! })
  }
  const group: Json = open(a.controlGroupInput?.panelsJSON) ?? {}
  for (const c of Object.values<any>(group).filter(isObject).sort((x, y) => (x.order ?? 0) - (y.order ?? 0))) choose({ ...c, ...(c.explicitInput ?? {}) })

  // where a panel stands: the sections after what stands above them, each from the top, and from left to right
  const sections = list(a.sections).filter(isObject)
  const row = (p: Json) => { const s = sections.find(s => s.gridData?.i && s.gridData.i === p.gridData?.sectionId); return [s ? Number(s.gridData.y) + 1 : 0, Number(p.gridData?.y ?? p.row ?? 0), Number(p.gridData?.x ?? p.col ?? 0)] }
  const all = list(a.panelsJSON).filter(isObject).map(p => ({ p, row: row(p) })).sort((x, y) => x.row[0]! - y.row[0]! || x.row[1]! - y.row[1]! || x.row[2]! - y.row[2]!)
  const panels: Panel[] = []
  const times: Timed[] = []
  let kept = 0
  let inside = 0
  for (const { p, row } of all) {
    const config: Json = p.embeddableConfig ?? {}
    const own = `${text(p.panelIndex) || p.gridData?.i || ''}:`
    // the references of a panel stand with the dashboard, with its name before them
    const around = d.references.filter(r => r.name.startsWith(own)).map(r => ({ ...r, name: r.name.slice(own.length) }))
    const link = p.panelRefName ? (d.references.find(r => r.name === p.panelRefName) ?? around.find(r => r.name === p.panelRefName)) : around.find(r => r.name === 'savedObjectRef')
    const type = link?.type ?? text(p.type)
    const id = link?.id ?? (text(config.savedObjectId) || (isObject(config.attributes) || config.savedVis ? '' : text(p.id)))
    const saved = id ? t.at.get(`${type} ${id}`) : undefined
    if (saved) t.used.add(saved)
    const attributes: Json = saved?.attributes ?? config.attributes ?? {}
    const title = (text(config.title) || text(p.title) || text(config.savedVis?.title) || text(attributes.title)).trim()
    const called = title || 'A panel without a name'
    const warn = (text: string) => { if (!notes.some(n => n.panel === called && n.text === text)) notes.push({ panel: called, text, lost: false }) }
    try {
      if (id && !saved) throw new Lost('It is not in this file. Export the dashboard with "Include related objects"')
      const wide = Number(p.gridData?.w ?? (Number(p.size_x) || 6) * 4)
      const x: Around = {
        title, width: wide <= 15 ? 1 : wide <= 32 ? 2 : 4, index: '', refs: [...(saved?.references ?? []), ...list(attributes.references), ...around], warn,
        look: (given, { bars = '', time: own } = {}) => {
          const { title: index, time: its } = t.viewOf(given)
          const time = own ?? its ?? (bars || null)
          if (time !== null) times.push({ panel: called, index, time })
          if (time && bars && bars !== time) warn(`Its bars stood on the time ${bars}. Here they stand on the time by which the documents are chosen, as ${time} was there`)
          return index
        },
        query: narrowed(config.query, config.filters, warn),
        ask: (name, esql) => t.search({ name, of: 1, kept: 1, notes: [], needs: [], view: { ...START, page: 'esql', esql } }),
      }
      let made: Panel[]
      if (type === 'lens') made = lens(attributes, x)
      else if (type === 'map') made = map(attributes, x)
      else if (type === 'visualization') {
        const state: Json = config.savedVis ?? open(attributes.visState) ?? {}
        let from: Json = config.savedVis ? { ...config.savedVis.data?.searchSource, aggs: 0 } : (open(attributes.kibanaSavedObjectMeta?.searchSourceJSON) ?? {})
        if (state.type === 'input_control_vis') { list(state.params?.controls).forEach(choose); kept++; continue }
        // (one that looks at a saved search has the index, the query and the filters of it)
        const search = t.at.get(`search ${x.refs.find(r => r.type === 'search')?.id ?? config.savedVis?.data?.savedSearchId ?? ''}`)
        if (search) {
          const base = open(search.attributes.kibanaSavedObjectMeta?.searchSourceJSON) ?? {}
          x.query = narrowed(base.query, base.filter, warn, [x.query])
          x.refs = [...x.refs, ...search.references]
          from = { index: base.index, ...from }
        }
        made = visualization(config.savedVis ? { ...state, aggs: state.data?.aggs } : state, from, x)
      } else if (type === 'search') {
        if (!saved) t.search(t.searchOf(title || name, attributes, x.refs))
        throw new Lost('It is a list of documents. It is under "Saved", as a search')
      } else if (typeof config.content === 'string') made = [words(config.content, x)]
      else throw new Lost(`It has ${PARTS[type] ?? `"${type}"`}, which Ryvista does not show in a dashboard`)
      check(config, 'frame', FRAME, warn)
      const section = sections.find(s => s.gridData?.i && s.gridData.i === p.gridData?.sectionId)
      if (section && row[0] !== inside) { inside = row[0]!; if (text(section.title)) panels.push({ ...EMPTY, kind: 'text', width: 4, text: `## ${section.title}` }) }
      panels.push(...made)
      kept++
    } catch (e) {
      if (!(e instanceof Lost)) console.warn(called, e)
      notes.push({ panel: called, text: e instanceof Lost ? e.message : 'It is written in a way Ryvista does not know', lost: true })
    }
  }

  // the index most panels look at is the one of the dashboard
  const counts = new Map<string, number>()
  for (const p of panels) if (p.index) counts.set(p.index, (counts.get(p.index) ?? 0) + 1)
  const index = [...counts].sort((x, y) => y[1] - x[1])[0]?.[0] ?? ''
  const its = times.filter(t => t.index === index && t.time).map(t => t.time)
  const time = its.sort((x, y) => its.filter(t => t === y).length - its.filter(t => t === x).length)[0] ?? ''
  const say = (text: string) => notes.push({ panel: '', text, lost: false })
  const range = a.timeRestore ? timeKept(a.timeFrom, a.timeTo, say) : null
  if (text(a.description).trim()) say(`Its description is left out: ${text(a.description).trim().slice(0, 200)}`)
  if (isObject(a.refreshInterval) && a.refreshInterval.pause === false && a.refreshInterval.value > 0) say(`It asked again by itself every ${Math.round(a.refreshInterval.value / 1000)} seconds. Here that has to be switched on, and is every 10 seconds`)
  const view: View = { ...START, page: 'dashboard', index, query, filters, controls, timeField: time, ...(range && { range }), panels: panels.map(p => (p.index === index ? { ...p, index: '' } : p)) }
  const pages = Math.max(1, Math.ceil(panels.length / PANELS))
  if (pages > 1) notes.push({ panel: '', text: `It has ${panels.length} panels. Ryvista shows ${PANELS} at most, so there are ${pages} dashboards`, lost: false })
  return Array.from({ length: pages }, (_, i) => ({
    name: pages > 1 ? `${name} (${i + 1} of ${pages})` : name, of: all.length, kept, notes: i ? [] : notes, times: i ? [] : times, needs: [], view: { ...view, panels: view.panels.slice(i * PANELS, (i + 1) * PANELS) },
  }))
}

// ---- against what the database has

/** The names of fields as Ryvista has them, and a word about those that are not there. `fieldsOf`: nothing for an index that is not there. */
export function settle(b: Brought, fieldsOf: (index: string) => Field[] | null): Brought {
  const v = b.view
  const notes = [...b.notes]
  const say = (panel: string, text: string) => { if (!notes.some(n => n.panel === panel && n.text === text)) notes.push({ panel, text, lost: false }) }
  const name = (index: string, field: string, panel: string): string => {
    const fields = fieldsOf(index)
    if (!field || !fields) return field
    const found = fields.find(f => f.name === field) ?? fields.find(f => f.exact === field)
    if (!found) say(panel, `There is no field ${field} in ${index}`)
    return found?.name ?? field
  }
  for (const index of new Set([v.index, ...v.panels.map(p => p.index)])) if (index && !fieldsOf(index)?.length) say('', `This database has no index ${index}`)
  for (const t of b.times ?? []) {
    const fields = fieldsOf(t.index)
    if (!fields?.length) continue
    const time = timeField(fields, t.index === v.index ? v.timeField : '')?.name
    if (time && !t.time) say(t.panel, `Its data view had no time, and it showed all documents. Here it shows those of the chosen time, by ${time}`)
    else if (time !== t.time) say(t.panel, `It went by the time ${t.time}. Here it goes by ${time ?? 'none, as there is no such field'}`)
  }
  const panels = v.panels.map(p => {
    if (p.kind === 'text') return p
    const index = p.index || v.index
    const called = p.title || 'A panel without a name'
    const of = (m: Measure): Measure => (m.op === 'count' || m.op === 'formula' ? m : { ...m, field: name(index, m.field, called) })
    return { ...p, ...of(p), by: name(index, p.by, called), and: name(index, p.and, called), more: p.more.map(of) }
  })
  const controls = [...new Set(v.controls.map(c => name(v.index, c, 'The fields to choose from')))]
  return { ...b, notes, view: { ...v, panels, controls, columns: v.columns.map(c => name(v.index, c, 'The columns')), sort: name(v.index, v.sort, 'The order') } }
}
