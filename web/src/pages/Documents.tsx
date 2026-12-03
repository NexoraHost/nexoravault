import { useEffect, useMemo, useRef, useState } from 'react'
import { Link, useSearchParams } from 'react-router'
import { FileImage, FileText, FileWarning, LayoutGrid, List, Loader2, Search, X } from 'lucide-react'
import { api, type DocRow } from '../api'
import { useApp, useMeta } from '../app'
import { fmtDate, fmtSize } from '../format'
import { Badge, Button, Card, cx, Empty, Input, Loading, PageHeader, Select, TagChip, useToast } from '../ui'

interface ListResult {
  total: number
  page: number
  per_page: number
  items: DocRow[]
}

export function DocThumb({ id, hasThumb, mime, className }: { id: string; hasThumb: boolean; mime: string; className?: string }) {
  const [failed, setFailed] = useState(false)
  const isImage = mime.startsWith('image/') && !mime.includes('svg')
  const src = hasThumb ? `/api/documents/${id}/thumb` : isImage ? `/api/documents/${id}/file` : null
  return (
    <div className={cx('overflow-hidden rounded-lg border border-line bg-surface-2', className)}>
      {src && !failed ? (
        <img src={src} alt="" loading="lazy" onError={() => setFailed(true)} className="size-full object-cover object-top" />
      ) : (
        <div className="grid size-full place-items-center text-muted">{mime.startsWith('image/') ? <FileImage className="size-7" /> : <FileText className="size-7" />}</div>
      )}
    </div>
  )
}

/** Treffer-Ausschnitt: [[wort]] → hervorgehoben, ohne HTML einzuschleusen. */
export function Snippet({ text }: { text: string }) {
  const parts = text.replace(/\s+/g, ' ').trim().split(/(\[\[.*?\]\])/g)
  return (
    <>
      {parts.map((p, i) => (p.startsWith('[[') && p.endsWith(']]') ? <mark key={i}>{p.slice(2, -2)}</mark> : <span key={i}>{p}</span>))}
    </>
  )
}

export function StatusBadge({ status }: { status: DocRow['status'] }) {
  if (status === 'pending' || status === 'processing')
    return (
      <Badge tone="accent">
        <Loader2 className="size-3 animate-spin" /> wird gelesen
      </Badge>
    )
  if (status === 'failed')
    return (
      <Badge tone="bad">
        <FileWarning className="size-3" /> Fehler
      </Badge>
    )
  return null
}

export default function Documents() {
  const { space, spaces, revision } = useApp()
  const [params, setParams] = useSearchParams()
  const [query, setQuery] = useState(params.get('q') ?? '')
  const [data, setData] = useState<ListResult | null>(null)
  const [loadingMore, setLoadingMore] = useState(false)
  const [view, setView] = useState<'grid' | 'list'>(() => {
    try {
      return (localStorage.getItem('nv-view') as 'grid' | 'list') || 'grid'
    } catch {
      return 'grid'
    }
  })
  const toast = useToast()
  // Filter nach Schlagwort/Absender/Art nur innerhalb eines Bereichs sinnvoll
  const filterSpace = space ?? (spaces.length === 1 ? spaces[0].id : null)
  const { meta } = useMeta(filterSpace)
  const tagMap = useMemo(() => new Map((meta?.tags ?? []).map((t) => [t.id, t])), [meta])

  const filters = {
    q: params.get('q') ?? '',
    tag: params.get('tag') ?? '',
    correspondent: params.get('correspondent') ?? '',
    doc_type: params.get('doc_type') ?? '',
    status: params.get('status') ?? '',
    sort: params.get('sort') ?? '',
  }
  const key = JSON.stringify([filters, space, revision])

  const buildQs = (page: number) => {
    const qs = new URLSearchParams()
    if (space) qs.set('space', space)
    Object.entries(filters).forEach(([k, v]) => v && qs.set(k, v))
    qs.set('page', String(page))
    qs.set('per_page', '48')
    return qs.toString()
  }

  useEffect(() => {
    let live = true
    api<ListResult>('/documents?' + buildQs(1))
      .then((d) => live && setData(d))
      .catch(toast.error)
    return () => {
      live = false
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key])

  // Solange etwas verarbeitet wird, regelmäßig nachladen
  const processing = data?.items.some((d) => d.status === 'pending' || d.status === 'processing')
  useEffect(() => {
    if (!processing) return
    const t = setInterval(() => {
      api<ListResult>('/documents?' + buildQs(1))
        .then((fresh) => setData((old) => (old && old.items.length > fresh.items.length ? { ...fresh, items: [...fresh.items, ...old.items.slice(fresh.items.length)] } : fresh)))
        .catch(() => {})
    }, 3000)
    return () => clearInterval(t)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [processing, key])

  // Suche mit kurzer Verzögerung
  const first = useRef(true)
  useEffect(() => {
    if (first.current) {
      first.current = false
      return
    }
    const t = setTimeout(() => setFilter('q', query.trim()), 300)
    return () => clearTimeout(t)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [query])

  const setFilter = (k: string, v: string) => {
    const p = new URLSearchParams(params)
    if (v) p.set(k, v)
    else p.delete(k)
    setParams(p, { replace: true })
  }

  const more = async () => {
    if (!data) return
    setLoadingMore(true)
    try {
      const next = await api<ListResult>('/documents?' + buildQs(data.page + 1))
      setData({ ...next, items: [...data.items, ...next.items] })
    } catch (e) {
      toast.error(e)
    } finally {
      setLoadingMore(false)
    }
  }

  const switchView = (v: 'grid' | 'list') => {
    setView(v)
    try {
      localStorage.setItem('nv-view', v)
    } catch {
      /* egal */
    }
  }

  const activeFilters = !!(filters.tag || filters.correspondent || filters.doc_type || filters.status)

  return (
    <>
      <PageHeader title="Dokumente" subtitle={data ? `${data.total} ${data.total === 1 ? 'Dokument' : 'Dokumente'}${filters.q ? ` für „${filters.q}“` : ''}` : undefined} />
      <div className="mb-5 space-y-3">
        <div className="relative">
          <Search className="pointer-events-none absolute left-3 top-1/2 size-4 -translate-y-1/2 text-muted" />
          <Input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Suchen – auch Wortteile, „genaue Phrase“, -ausschließen" title="Findet auch Wortteile (versicherung → Hausratversicherung). „In Anführungszeichen“ = genaue Phrase, -wort = ohne dieses Wort. Durchsucht Titel, Text, Notizen, Schlagwörter, Absender und Art." className="h-11 pl-10 text-base sm:text-sm" type="search" />
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {meta && meta.tags.length > 0 && (
            <Select value={filters.tag} onChange={(e) => setFilter('tag', e.target.value)} className="w-auto!">
              <option value="">Alle Schlagwörter</option>
              {meta.tags.map((t) => (
                <option key={t.id} value={t.id}>
                  {t.name} ({t.documents})
                </option>
              ))}
            </Select>
          )}
          {meta && meta.correspondents.length > 0 && (
            <Select value={filters.correspondent} onChange={(e) => setFilter('correspondent', e.target.value)} className="w-auto!">
              <option value="">Alle Absender</option>
              {meta.correspondents.map((t) => (
                <option key={t.id} value={t.id}>
                  {t.name} ({t.documents})
                </option>
              ))}
            </Select>
          )}
          {meta && meta.types.length > 0 && (
            <Select value={filters.doc_type} onChange={(e) => setFilter('doc_type', e.target.value)} className="w-auto!">
              <option value="">Alle Arten</option>
              {meta.types.map((t) => (
                <option key={t.id} value={t.id}>
                  {t.name}
                </option>
              ))}
            </Select>
          )}
          <Select value={filters.sort} onChange={(e) => setFilter('sort', e.target.value)} className="w-auto!">
            <option value="">{filters.q ? 'Beste Treffer' : 'Neueste zuerst'}</option>
            <option value="added">Zuletzt hinzugefügt</option>
            <option value="date">Dokumentdatum</option>
            <option value="title">Titel A–Z</option>
          </Select>
          {activeFilters && (
            <Button variant="ghost" icon={<X className="size-4" />} onClick={() => setParams(filters.q ? { q: filters.q } : {}, { replace: true })}>
              Filter zurücksetzen
            </Button>
          )}
          <div className="ml-auto flex rounded-lg border border-line p-0.5">
            <button onClick={() => switchView('grid')} className={cx('rounded-md p-1.5', view === 'grid' ? 'bg-surface-2 text-fg' : 'text-muted')} aria-label="Kacheln">
              <LayoutGrid className="size-4" />
            </button>
            <button onClick={() => switchView('list')} className={cx('rounded-md p-1.5', view === 'list' ? 'bg-surface-2 text-fg' : 'text-muted')} aria-label="Liste">
              <List className="size-4" />
            </button>
          </div>
        </div>
        {!filterSpace && spaces.length > 1 && <p className="text-xs text-muted">Tipp: Wähle links einen Bereich, um nach Schlagwort, Absender oder Art zu filtern.</p>}
      </div>

      {!data ? (
        <Loading />
      ) : data.items.length === 0 ? (
        <Card>
          <Empty
            icon={<FileText className="size-5" />}
            title={filters.q || activeFilters ? 'Nichts gefunden' : 'Noch keine Dokumente'}
            text={filters.q || activeFilters ? 'Versuch es mit weniger oder anderen Wörtern.' : 'Zieh Dateien hierher, nutze „Hochladen“ oder scanne Briefe mit dem Handy.'}
          />
        </Card>
      ) : view === 'grid' ? (
        <div className="grid grid-cols-2 gap-x-3 gap-y-5 sm:grid-cols-3 lg:grid-cols-4 xl:grid-cols-6">
          {data.items.map((d) => (
            <Link key={d.id} to={`/documents/${d.id}`} className="group min-w-0">
              <div className="relative">
                <DocThumb id={d.id} hasThumb={d.has_thumb} mime={d.mime} className="aspect-[3/4] transition-colors group-hover:border-accent/60" />
                <div className="absolute left-2 top-2">
                  <StatusBadge status={d.status} />
                </div>
              </div>
              <div className="mt-2 line-clamp-2 text-sm font-medium leading-snug group-hover:text-accent">{d.title}</div>
              <div className="mt-0.5 truncate text-xs text-muted">
                {fmtDate(d.doc_date)}
                {d.correspondent && ` · ${d.correspondent}`}
              </div>
              {d.snippet && (
                <div className="mt-1 line-clamp-3 text-xs text-muted">
                  <Snippet text={d.snippet} />
                </div>
              )}
              <Tags ids={d.tag_ids} tagMap={tagMap} />
            </Link>
          ))}
        </div>
      ) : (
        <Card className="divide-y divide-line overflow-hidden">
          {data.items.map((d) => (
            <Link key={d.id} to={`/documents/${d.id}`} className="flex items-center gap-4 px-4 py-3 hover:bg-surface-2/50">
              <DocThumb id={d.id} hasThumb={d.has_thumb} mime={d.mime} className="h-14 w-11 shrink-0" />
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-2">
                  <span className="truncate font-medium">{d.title}</span>
                  <StatusBadge status={d.status} />
                </div>
                <div className="truncate text-sm text-muted">
                  {[d.correspondent, d.doc_type, !space && spaces.length > 1 ? d.space_name : null].filter(Boolean).join(' · ') || d.original_name}
                </div>
                {d.snippet && (
                  <div className="line-clamp-1 text-xs text-muted">
                    <Snippet text={d.snippet} />
                  </div>
                )}
              </div>
              <div className="hidden text-right text-sm sm:block">
                <div className="tabular-nums">{fmtDate(d.doc_date)}</div>
                <div className="text-xs text-muted">{fmtSize(d.size)}</div>
              </div>
            </Link>
          ))}
        </Card>
      )}
      {data && data.items.length < data.total && (
        <div className="mt-6 flex justify-center">
          <Button variant="secondary" onClick={more} loading={loadingMore}>
            Weitere laden ({data.total - data.items.length})
          </Button>
        </div>
      )}
    </>
  )
}

function Tags({ ids, tagMap }: { ids: string | null; tagMap: Map<string, { name: string; color: string | null }> }) {
  if (!ids) return null
  const tags = ids
    .split(',')
    .map((id) => tagMap.get(id))
    .filter(Boolean) as { name: string; color: string | null }[]
  if (!tags.length) return null
  return (
    <div className="mt-1.5 flex flex-wrap gap-1">
      {tags.slice(0, 3).map((t) => (
        <TagChip key={t.name} name={t.name} color={t.color} />
      ))}
    </div>
  )
}
