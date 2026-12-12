import { useEffect, useState } from 'react'
import { Link } from 'react-router'
import { ArrowLeft, RotateCcw, Trash2 } from 'lucide-react'
import { api } from '../api'
import { useApp } from '../app'
import { fmtDate, fmtDateTime, fmtSize } from '../format'
import { Button, Card, confirmAction, Empty, Loading, PageHeader, useToast } from '../ui'

type TrashItem = {
  id: string
  title: string
  original_name: string
  mime: string
  size: number
  doc_date: string | null
  trashed_from: string
  space_name: string
  trashed_at: string
  trashed_by: string | null
  expires_at: string
  trashed_reason: string
}

export default function Trash() {
  const { spaces, bump, revision } = useApp()
  const [items, setItems] = useState<TrashItem[] | null>(null)
  const [busy, setBusy] = useState('')
  const toast = useToast()

  const load = () =>
    api<TrashItem[]>('/trash')
      .then(setItems)
      .catch((e) => {
        toast.error(e)
        setItems([])
      })
  useEffect(() => {
    load()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [revision])

  const restore = async (d: TrashItem) => {
    setBusy(d.id)
    try {
      await api(`/trash/${d.id}/restore`, { method: 'POST' })
      toast.ok(`„${d.title}“ ist wieder da`)
      bump()
    } catch (e) {
      toast.error(e)
    } finally {
      setBusy('')
    }
  }
  const purge = async (d: TrashItem) => {
    if (!confirmAction(`„${d.title}“ endgültig löschen? Das lässt sich nicht rückgängig machen.`)) return
    setBusy(d.id)
    try {
      await api(`/trash/${d.id}`, { method: 'DELETE' })
      toast.ok('Endgültig gelöscht')
      load()
    } catch (e) {
      toast.error(e)
    } finally {
      setBusy('')
    }
  }
  const empty = async () => {
    if (!items?.length || !confirmAction(`Papierkorb leeren? ${items.length} Dokumente werden endgültig gelöscht.`)) return
    setBusy('all')
    try {
      await api('/trash/empty', { method: 'POST' })
      toast.ok('Papierkorb geleert')
      load()
    } catch (e) {
      toast.error(e)
    } finally {
      setBusy('')
    }
  }

  if (!items) return <Loading />
  return (
    <>
      <Link to="/documents" className="mb-3 inline-flex items-center gap-1.5 text-sm text-muted hover:text-fg">
        <ArrowLeft className="size-4" /> Dokumente
      </Link>
      <PageHeader
        title="Papierkorb"
        subtitle="Gelöschte Dokumente bleiben hier 30 Tage, dann werden sie endgültig entfernt."
        actions={
          items.length > 0 && (
            <Button variant="danger" icon={<Trash2 className="size-4" />} loading={busy === 'all'} onClick={empty}>
              Papierkorb leeren
            </Button>
          )
        }
      />
      <Card>
        {items.length === 0 ? (
          <Empty icon={<Trash2 className="size-5" />} title="Der Papierkorb ist leer" text="Was du löschst, landet zuerst hier – so kannst du es 30 Tage lang zurückholen." />
        ) : (
          <ul className="divide-y divide-line">
            {items.map((d) => (
              <li key={d.id} className="flex flex-wrap items-center gap-3 px-5 py-3">
                <div className="min-w-0 flex-1">
                  <div className="truncate font-medium">{d.title}</div>
                  <div className="mt-0.5 text-xs text-muted">
                    {spaces.length > 1 && <>{d.space_name} · </>}
                    {d.doc_date && <>{fmtDate(d.doc_date)} · </>}
                    {fmtSize(d.size)} · gelöscht {fmtDateTime(d.trashed_at)}
                    {!d.trashed_reason && d.trashed_by && <> von {d.trashed_by}</>} · weg ab {fmtDate(d.expires_at)}
                  </div>
                  {d.trashed_reason && (
                    <div className="mt-0.5 text-xs text-accent">Automatisch aussortiert: {d.trashed_reason}</div>
                  )}
                </div>
                <div className="flex gap-2">
                  <Button variant="secondary" icon={<RotateCcw className="size-4" />} loading={busy === d.id} disabled={!!busy} onClick={() => restore(d)}>
                    Wiederherstellen
                  </Button>
                  <Button variant="ghost" icon={<Trash2 className="size-4" />} disabled={!!busy} onClick={() => purge(d)} aria-label="Endgültig löschen" title="Endgültig löschen" />
                </div>
              </li>
            ))}
          </ul>
        )}
      </Card>
    </>
  )
}
