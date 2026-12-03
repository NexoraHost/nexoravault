import { useEffect, useState } from 'react'
import { Link } from 'react-router'
import { Copy as CopyIcon, FileQuestion, TrendingUp, X, AlertTriangle, ArrowRight, CalendarClock, FileText, Handshake, Loader2, Wallet } from 'lucide-react'
import { api, type DocRow, type Notice, type Overview as OverviewData, type SavedView } from '../api'
import { useApp, useViews } from '../app'
import { CATEGORIES, daysUntil, fmtDate, fmtMoney, relDays } from '../format'
import { Badge, Card, CardHeader, cx, Empty, Loading, PageHeader, useToast } from '../ui'
import { DocThumb } from './Documents'

export default function Overview() {
  const { space, me, revision, spaces } = useApp()
  const [data, setData] = useState<OverviewData | null>(null)
  const toast = useToast()

  useEffect(() => {
    api<OverviewData>('/overview' + (space ? `?space=${space}` : ''))
      .then(setData)
      .catch(toast.error)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [space, revision])

  if (!data) return <Loading />
  const name = me.display_name || me.username
  const hour = new Date().getHours()
  const greeting = hour < 11 ? 'Guten Morgen' : hour < 18 ? 'Hallo' : 'Guten Abend'
  const soon = data.upcoming.filter((u) => daysUntil(u.date) <= 14).length
  const spaceName = space ? spaces.find((s) => s.id === space)?.name : null

  return (
    <>
      <PageHeader
        title={`${greeting}, ${name}`}
        subtitle={soon === 0 ? 'In den nächsten zwei Wochen steht nichts an.' : soon === 1 ? 'In den nächsten zwei Wochen steht eine Frist an.' : `In den nächsten zwei Wochen stehen ${soon} Fristen an.`}
      />

      <div className="mb-6 grid grid-cols-2 gap-3 lg:grid-cols-4">
        <Stat icon={<Wallet className="size-4" />} label="Fixkosten pro Monat" value={fmtMoney(data.costs.monthly_cents)} hint={`${fmtMoney(data.costs.yearly_cents)} im Jahr`} />
        <Stat icon={<Handshake className="size-4" />} label="Laufende Verträge" value={String(data.contracts_active)} to="/contracts" />
        <Stat icon={<CalendarClock className="size-4" />} label="Fristen (120 Tage)" value={String(data.upcoming.length)} to="/deadlines" tone={soon > 0 ? 'warn' : undefined} />
        <Stat
          icon={<FileText className="size-4" />}
          label="Dokumente"
          value={String(data.documents.total)}
          to="/documents"
          hint={data.documents.processing ? `${data.documents.processing} in Bearbeitung` : data.documents.failed ? `${data.documents.failed} mit Fehler` : spaceName ? `in „${spaceName}“` : undefined}
        />
      </div>

      <Notices />
      <ViewCards />

      <div className="grid grid-cols-1 gap-6 lg:grid-cols-5">
        <Card className="lg:col-span-3">
          <CardHeader title="Als Nächstes" actions={<Link to="/deadlines" className="text-sm text-muted hover:text-fg">Alle Fristen</Link>} />
          {data.upcoming.length === 0 ? (
            <Empty icon={<CalendarClock className="size-5" />} title="Keine Fristen in Sicht" text="Lege Verträge mit Laufzeit an oder trage eigene Fristen ein – z. B. Garantie, TÜV oder eine offene Rechnung." />
          ) : (
            <ul className="divide-y divide-line">
              {data.upcoming.slice(0, 8).map((u) => {
                const d = daysUntil(u.date)
                return (
                  <li key={u.kind + u.id}>
                    <Link to={u.kind === 'contract' ? `/contracts/${u.id}` : `/deadlines/${u.id}`} className="flex items-center gap-4 px-5 py-3 hover:bg-surface-2/50">
                      <DateTile date={u.date} urgent={d <= 7} />
                      <div className="min-w-0 flex-1">
                        <div className="truncate font-medium">{u.title}</div>
                        {u.detail && <div className="truncate text-sm text-muted">{u.detail}</div>}
                      </div>
                      <Badge tone={d < 0 ? 'bad' : d <= 7 ? 'warn' : 'neutral'}>{relDays(u.date)}</Badge>
                    </Link>
                  </li>
                )
              })}
            </ul>
          )}
        </Card>

        <Card className="lg:col-span-2">
          <CardHeader title="Wofür das Geld geht" subtitle="Laufende Verträge, pro Monat" />
          {data.costs.categories.length === 0 ? (
            <Empty icon={<Wallet className="size-5" />} title="Noch keine Kosten" text="Trage bei Verträgen den Betrag ein, dann siehst du hier, wohin dein Geld fließt." action={<Link to="/contracts/new" className="text-sm font-medium text-accent">Vertrag anlegen</Link>} />
          ) : (
            <div className="space-y-3.5 px-5 py-4">
              {data.costs.categories.map((c) => (
                <div key={c.category}>
                  <div className="mb-1 flex justify-between text-sm">
                    <span>{CATEGORIES[c.category] ?? c.category}</span>
                    <span className="tabular-nums text-muted">{fmtMoney(c.monthly_cents)}</span>
                  </div>
                  <div className="h-1.5 overflow-hidden rounded-full bg-surface-2">
                    <div className="h-full rounded-full bg-accent" style={{ width: `${(c.monthly_cents / Math.max(1, data.costs.monthly_cents)) * 100}%` }} />
                  </div>
                </div>
              ))}
            </div>
          )}
        </Card>
      </div>

      <div className="mt-8">
        <div className="mb-3 flex items-center justify-between">
          <h2 className="font-semibold">Zuletzt hinzugefügt</h2>
          <Link to="/documents" className="flex items-center gap-1 text-sm text-muted hover:text-fg">
            Alle Dokumente <ArrowRight className="size-3.5" />
          </Link>
        </div>
        {data.recent.length === 0 ? (
          <Card>
            <Empty icon={<FileText className="size-5" />} title="Noch keine Dokumente" text="Zieh Dateien ins Fenster, lade sie über „Hochladen“ hoch oder scanne mit dem Handy. Aus Paperless kannst du alles unter Einstellungen → Import übernehmen." />
          </Card>
        ) : (
          <div className="grid grid-cols-2 gap-3 sm:grid-cols-4 lg:grid-cols-8">
            {data.recent.map((d) => (
              <Link key={d.id} to={`/documents/${d.id}`} className="group">
                <DocThumb id={d.id} hasThumb={d.has_thumb} mime={d.mime} className="aspect-[3/4]" />
                <div className="mt-1.5 truncate text-xs font-medium group-hover:text-accent">{d.title}</div>
                <div className="text-[11px] text-muted">{fmtDate(d.doc_date)}</div>
              </Link>
            ))}
          </div>
        )}
      </div>
      {data.documents.failed > 0 && (
        <Link to="/documents?status=failed" className="mt-6 flex items-center gap-2 rounded-lg border border-warn/30 bg-warn/10 px-4 py-3 text-sm text-warn">
          <AlertTriangle className="size-4" /> {data.documents.failed} Dokument(e) konnten nicht verarbeitet werden – ansehen
        </Link>
      )}
      {data.documents.processing > 0 && (
        <p className="mt-4 flex items-center gap-2 text-sm text-muted">
          <Loader2 className="size-4 animate-spin" /> {data.documents.processing} Dokument(e) werden gerade gelesen …
        </p>
      )}
    </>
  )
}

function Stat({ icon, label, value, hint, to, tone }: { icon: React.ReactNode; label: string; value: string; hint?: string; to?: string; tone?: 'warn' }) {
  const body = (
    <Card className={cx('h-full px-4 py-3.5 transition-colors', to && 'hover:border-muted/40')}>
      <div className="flex items-center gap-2 text-xs text-muted">
        {icon}
        {label}
      </div>
      <div className={cx('mt-1.5 text-2xl font-semibold tabular-nums', tone === 'warn' && 'text-warn')}>{value}</div>
      {hint && <div className="mt-0.5 truncate text-xs text-muted">{hint}</div>}
    </Card>
  )
  return to ? <Link to={to}>{body}</Link> : body
}

export function DateTile({ date, urgent }: { date: string; urgent?: boolean }) {
  const d = new Date(date + 'T00:00:00')
  return (
    <div className={cx('grid w-12 shrink-0 place-items-center rounded-lg border py-1 text-center', urgent ? 'border-warn/40 bg-warn/10' : 'border-line bg-surface-2')}>
      <div className={cx('text-[10px] font-semibold uppercase', urgent ? 'text-warn' : 'text-muted')}>{d.toLocaleDateString('de-DE', { month: 'short' }).replace('.', '')}</div>
      <div className="text-lg font-semibold leading-none tabular-nums">{d.getDate()}</div>
    </div>
  )
}

const NOTICE_ICON = {
  missing: <FileQuestion className="size-4 text-warn" />,
  price: <TrendingUp className="size-4 text-bad" />,
  similar: <CopyIcon className="size-4 text-accent" />,
}

/** Hinweise: fehlende Dokumente, Preiserhöhungen, doppelte Scans */
function Notices() {
  const { space, revision, spaces } = useApp()
  const toast = useToast()
  const [items, setItems] = useState<Notice[]>([])
  useEffect(() => {
    api<{ notices: Notice[] }>('/notices' + (space ? `?space=${space}` : ''))
      .then((r) => setItems(r.notices))
      .catch(() => setItems([]))
  }, [space, revision])
  if (items.length === 0) return null
  const dismiss = async (n: Notice) => {
    try {
      await api('/notices/dismiss', { body: { key: n.key, space_id: n.space_id } })
      setItems((list) => list.filter((x) => x.key !== n.key))
    } catch (e) {
      toast.error(e)
    }
  }
  return (
    <Card className="mb-6">
      <CardHeader title="Hinweise" subtitle="Von NexoraVault bemerkt – abschaltbar unter Einstellungen → Funktionen" />
      <ul className="divide-y divide-line">
        {items.slice(0, 6).map((n) => {
          const canEdit = spaces.find((s) => s.id === n.space_id)?.role !== 'viewer'
          return (
            <li key={n.key} className="flex items-start gap-3 px-5 py-3">
              <span className="mt-0.5">{NOTICE_ICON[n.kind]}</span>
              <Link to={`/documents/${n.document_id}`} className="min-w-0 flex-1 hover:text-accent">
                <span className="block text-sm font-medium">{n.title}</span>
                <span className="block text-xs text-muted">{n.detail}</span>
              </Link>
              {canEdit && (
                <button onClick={() => dismiss(n)} title={n.kind === 'similar' ? 'Kein Duplikat – ausblenden' : 'Ausblenden'} className="rounded p-1 text-muted hover:bg-surface-2 hover:text-fg">
                  <X className="size-4" />
                </button>
              )}
            </li>
          )
        })}
      </ul>
      {items.length > 6 && <p className="border-t border-line px-5 py-2 text-xs text-muted">… und {items.length - 6} weitere</p>}
    </Card>
  )
}

/** Gespeicherte Ansichten mit den neuesten Dokumenten (wie die Dashboard-Ansichten in Paperless) */
function ViewCards() {
  const views = useViews().filter((v) => v.on_overview)
  if (!views.length) return null
  return (
    <div className={cx('mb-6 grid grid-cols-1 gap-6', views.length > 1 && 'lg:grid-cols-2')}>
      {views.map((v) => (
        <ViewCard key={v.id} view={v} />
      ))}
    </div>
  )
}

function ViewCard({ view }: { view: SavedView }) {
  const { space, revision } = useApp()
  const [data, setData] = useState<{ total: number; items: DocRow[] } | null>(null)
  useEffect(() => {
    const p = new URLSearchParams(view.query)
    if (space) p.set('space', space)
    p.set('per_page', '5')
    api<{ total: number; items: DocRow[] }>('/documents?' + p.toString())
      .then(setData)
      .catch(() => setData({ total: 0, items: [] }))
  }, [view.query, space, revision])
  const link = `/documents?${view.query}${view.query ? '&' : ''}view=${view.id}`
  return (
    <Card>
      <CardHeader
        title={view.name}
        subtitle={data ? `${data.total} ${data.total === 1 ? 'Dokument' : 'Dokumente'}` : undefined}
        actions={
          <Link to={link} className="flex items-center gap-1 text-sm text-muted hover:text-fg">
            Alle <ArrowRight className="size-3.5" />
          </Link>
        }
      />
      {!data ? (
        <div className="h-24" />
      ) : data.items.length === 0 ? (
        <p className="px-5 py-6 text-sm text-muted">Nichts – alles erledigt.</p>
      ) : (
        <ul className="divide-y divide-line">
          {data.items.map((d) => (
            <li key={d.id}>
              <Link to={`/documents/${d.id}`} className="flex items-center gap-3 px-5 py-2.5 hover:bg-surface-2/50">
                <DocThumb id={d.id} hasThumb={d.has_thumb} mime={d.mime} className="h-10 w-8 shrink-0" />
                <div className="min-w-0 flex-1">
                  <div className="truncate text-sm font-medium">{d.title}</div>
                  <div className="truncate text-xs text-muted">{[d.correspondent, d.doc_type].filter(Boolean).join(' · ') || d.original_name}</div>
                </div>
                <span className="shrink-0 text-xs tabular-nums text-muted">{fmtDate(d.doc_date)}</span>
              </Link>
            </li>
          ))}
        </ul>
      )}
    </Card>
  )
}
