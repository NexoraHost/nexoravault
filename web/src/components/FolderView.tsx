import { lazy, Suspense, useEffect, useState } from 'react'
import { Link, useSearchParams } from 'react-router'
import { ChevronRight, FolderClosed, FolderTree, Loader2 } from 'lucide-react'
import { api } from '../api'
import { useApp } from '../app'
import { fmtDate } from '../format'
import { Button, Empty, Loading, Modal, useToast } from '../ui'
import { DocThumb } from '../pages/Documents'
// Erst beim Öffnen des Dialogs laden – sonst zieht die Dokumentenliste die ganzen Einstellungen mit
const PathTemplate = lazy(() => import('../pages/Settings').then((m) => ({ default: m.PathTemplate })))

type Folder = { key: string; name: string; count: number }
type FDoc = { id: string; title: string; correspondent: string | null; doc_type: string | null; doc_date: string | null; added_at: string; mime: string; has_thumb: boolean; status: string; space_name: string }
type Result = { path: { key: string; name: string }[]; folders: Folder[]; documents: FDoc[]; missing?: boolean }

/** Ordner-Ansicht: Dokumente sortieren sich selbst (z. B. Absender › Jahr) – nichts wird verschoben */
export default function FolderView() {
  const { space, spaces, revision, reloadSpaces } = useApp()
  const [params, setParams] = useSearchParams()
  const path = params.get('ordner') ?? ''
  const [data, setData] = useState<Result | null>(null)
  const [editing, setEditing] = useState(false)

  useEffect(() => {
    let stop = false
    const q = new URLSearchParams()
    if (space) q.set('space', space)
    if (path) q.set('path', path)
    api<Result>(`/folders?${q}`)
      .then((r) => !stop && setData(r))
      .catch(() => !stop && setData({ path: [], folders: [], documents: [] }))
    return () => {
      stop = true
    }
  }, [space, path, revision])

  const go = (p: string) => {
    const next = new URLSearchParams(params)
    next.set('ordner', p)
    setParams(next)
  }
  const keys = path.split('/').filter(Boolean)
  const multi = !space && spaces.length > 1
  // Welcher Bereich wird gerade angesehen? (Für „Ordner-Aufbau ändern“)
  const current = spaces.find((s) => s.id === (space ?? (multi ? keys[0] : spaces[0]?.id)))
  const canLayout = current?.role === 'owner'

  if (!data) return <Loading />
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <nav className="flex min-w-0 flex-wrap items-center gap-1 text-sm">
          <button onClick={() => go('')} className={keys.length ? 'rounded-md px-1.5 py-1 text-muted hover:bg-surface-2 hover:text-fg' : 'px-1.5 py-1 font-medium'}>
            Alle Ordner
          </button>
          {data.path.map((p, i) => (
            <span key={i} className="flex min-w-0 items-center gap-1">
              <ChevronRight className="size-4 shrink-0 text-muted" />
              <button
                onClick={() => go(keys.slice(0, i + 1).join('/'))}
                className={i === data.path.length - 1 ? 'truncate px-1.5 py-1 font-medium' : 'truncate rounded-md px-1.5 py-1 text-muted hover:bg-surface-2 hover:text-fg'}
              >
                {p.name}
              </button>
            </span>
          ))}
        </nav>
        {canLayout && current && (!multi || keys.length > 0) && (
          <Button variant="ghost" icon={<FolderTree className="size-4" />} onClick={() => setEditing(true)}>
            Ordner-Aufbau
          </Button>
        )}
      </div>

      {data.missing ? (
        <Empty icon={<FolderClosed className="size-6" />} title="Diesen Ordner gibt es nicht mehr" action={<Button onClick={() => go('')}>Zu allen Ordnern</Button>} />
      ) : data.folders.length === 0 && data.documents.length === 0 ? (
        <Empty icon={<FolderClosed className="size-6" />} title="Noch keine Dokumente" text="Lade Dokumente hoch – sie sortieren sich hier von selbst in Ordner." />
      ) : null}

      {data.folders.length > 0 && (
        <div className="grid grid-cols-2 gap-2 sm:grid-cols-3 lg:grid-cols-4">
          {data.folders.map((f) => (
            <button
              key={f.key}
              onClick={() => go([...keys, f.key].join('/'))}
              className="flex min-w-0 items-center gap-3 rounded-xl border border-line bg-surface px-3.5 py-3 text-left transition-colors hover:border-accent/60 hover:bg-surface-2"
            >
              <FolderClosed className="size-6 shrink-0 text-accent" />
              <span className="min-w-0 flex-1">
                <span className="block truncate text-sm font-medium">{f.name === '_' ? '(ohne Namen)' : f.name}</span>
                <span className="block text-xs text-muted">
                  {f.count} {f.count === 1 ? 'Dokument' : 'Dokumente'}
                </span>
              </span>
            </button>
          ))}
        </div>
      )}

      {data.documents.length > 0 && (
        <div className="divide-y divide-line overflow-hidden rounded-xl border border-line bg-surface">
          {data.documents.map((d) => (
            <Link key={d.id} to={`/documents/${d.id}`} className="flex items-center gap-3 px-3.5 py-2.5 hover:bg-surface-2">
              <DocThumb id={d.id} hasThumb={d.has_thumb} mime={d.mime} className="h-12 w-9 shrink-0" />
              <span className="min-w-0 flex-1">
                <span className="block truncate text-sm font-medium">{d.title}</span>
                <span className="block truncate text-xs text-muted">{[d.correspondent, d.doc_type, fmtDate(d.doc_date ?? d.added_at)].filter(Boolean).join(' · ')}</span>
              </span>
              {d.status !== 'done' && d.status !== 'failed' && <Loader2 className="size-4 shrink-0 animate-spin text-muted" />}
            </Link>
          ))}
        </div>
      )}

      {editing && current && (
        <LayoutModal
          spaceId={current.id}
          spaceName={current.name}
          value={current.mirror_template}
          onClose={() => setEditing(false)}
          onSaved={async () => {
            setEditing(false)
            await reloadSpaces()
            go(multi ? current.id : '')
          }}
        />
      )}
    </div>
  )
}

function LayoutModal({ spaceId, spaceName, value, onClose, onSaved }: { spaceId: string; spaceName: string; value: string; onClose: () => void; onSaved: () => void }) {
  const [template, setTemplate] = useState(value)
  const [busy, setBusy] = useState(false)
  const toast = useToast()
  const save = async () => {
    setBusy(true)
    try {
      await api(`/spaces/${spaceId}/folders`, { method: 'PUT', body: { template } })
      toast.ok('Ordner neu sortiert')
      onSaved()
    } catch (e) {
      toast.error(e)
    } finally {
      setBusy(false)
    }
  }
  return (
    <Modal
      open
      onClose={onClose}
      title={`Ordner-Aufbau – ${spaceName}`}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Abbrechen
          </Button>
          <Button onClick={save} loading={busy} disabled={template === value}>
            Speichern
          </Button>
        </>
      }
    >
      <p className="mb-4 text-sm text-muted">Wie sollen sich die Dokumente in Ordner sortieren? Es wird nichts verschoben – nur anders angezeigt. Ändern geht jederzeit.</p>
      <Suspense fallback={<Loader2 className="size-4 animate-spin text-muted" />}>
        <PathTemplate value={template} onChange={setTemplate} noFile />
      </Suspense>
    </Modal>
  )
}
