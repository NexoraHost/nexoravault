import { useEffect, useState } from 'react'
import { Link, useNavigate } from 'react-router'
import { CalendarCheck, Eye, FileSignature, FileText, Handshake, Link2, PenLine, X, XCircle } from 'lucide-react'
import { api, type Deadline, type DocDetail, type Suggestion } from '../api'
import PdfView from './PdfView'
import { useApp } from '../app'
import { fmtDate, relDays, daysUntil } from '../format'
import { DeadlineModal } from '../pages/Deadlines'
import { Badge, Button, Card, CardHeader, Loading, Modal, useToast } from '../ui'

const ICON: Record<Suggestion['kind'], React.ReactNode> = {
  task: <CalendarCheck className="size-4 text-accent" />,
  contract: <Handshake className="size-4 text-accent" />,
  contract_link: <Link2 className="size-4 text-muted" />,
  contract_cancel: <XCircle className="size-4 text-warn" />,
}

const ACCEPT: Record<Suggestion['kind'], string> = {
  task: 'Eintragen',
  contract: 'Vertrag anlegen',
  contract_link: 'Verknüpfen',
  contract_cancel: 'Als gekündigt markieren',
}

/** Vertrag vor dem Anlegen anpassen: Formular mit allen erkannten Angaben öffnen */
export function contractDraftUrl(d: Record<string, unknown>): string {
  const p = new URLSearchParams()
  const put = (k: string, v: unknown) => {
    if (v !== null && v !== undefined && v !== '' && v !== 0) p.set(k, String(v))
  }
  put('space', d.space_id)
  put('doc', (d.document_ids as string[] | undefined)?.[0])
  put('title', d.title)
  put('provider', d.provider)
  put('category', d.category)
  put('interval', d.billing_interval)
  if (typeof d.amount_cents === 'number' && d.amount_cents > 0) p.set('amount', (d.amount_cents / 100).toFixed(2).replace('.', ','))
  put('contract_number', d.contract_number)
  put('customer_number', d.customer_number)
  put('start_date', d.start_date)
  put('term', d.initial_term_months)
  if (d.renewal_mode === 'renew' || d.renewal_mode === 'open') p.set('renewal', d.renewal_mode)
  put('renewal_months', d.renewal_months)
  put('notice_value', d.notice_value)
  put('notice_unit', d.notice_unit)
  return `/contracts/new?${p}`
}

/** „Zu erledigen“: was NexoraVault in den Dokumenten gefunden hat – mit einem Klick übernehmen */
export default function Todo() {
  const { space, revision, spaces, bump } = useApp()
  const toast = useToast()
  const nav = useNavigate()
  const [items, setItems] = useState<Suggestion[] | null>(null)
  const [busy, setBusy] = useState('')
  const [all, setAll] = useState(false)
  const [edit, setEdit] = useState<Suggestion | null>(null)
  const [view, setView] = useState<Suggestion | null>(null)

  useEffect(() => {
    api<{ suggestions: Suggestion[] }>('/suggestions' + (space ? `?space=${space}` : ''))
      .then((r) => setItems(r.suggestions))
      .catch(() => setItems([]))
  }, [space, revision])
  if (!items || items.length === 0) return null

  const drop = (s: Suggestion) => setItems((list) => (list ?? []).filter((x) => x.key !== s.key))
  const accept = async (s: Suggestion) => {
    setBusy(s.key)
    try {
      const r = await api<{ contract_id?: string; deadline_id?: string }>('/suggestions/accept', { body: { key: s.key, space_id: s.space_id } })
      drop(s)
      toast.ok(s.kind === 'task' ? 'Eingetragen – steht jetzt bei den Fristen' : s.kind === 'contract' ? 'Vertrag angelegt' : 'Erledigt')
      if (s.kind === 'contract' && r.contract_id) nav(`/contracts/${r.contract_id}`)
      else bump()
    } catch (e) {
      toast.error(e)
    } finally {
      setBusy('')
    }
  }
  const dismiss = async (s: Suggestion) => {
    try {
      await api('/notices/dismiss', { body: { key: s.key, space_id: s.space_id } })
      drop(s)
    } catch (e) {
      toast.error(e)
    }
  }
  const adjust = (s: Suggestion) => {
    if (s.kind === 'contract') nav(contractDraftUrl(s.draft))
    else if (s.kind === 'task') setEdit(s)
    else nav(`/contracts/${s.contract_id}`)
  }
  const shown = all ? items : items.slice(0, 5)

  return (
    <Card className="mb-6">
      <CardHeader
        title={
          <span className="flex items-center gap-2">
            <FileSignature className="size-4 text-accent" /> Zu erledigen
            <Badge tone="accent">{items.length}</Badge>
          </span>
        }
        subtitle="In deinen Dokumenten gefunden – ein Klick trägt es ein. Bitte kurz prüfen."
      />
      <ul className="divide-y divide-line">
        {shown.map((s) => {
          const canEdit = spaces.find((x) => x.id === s.space_id)?.role !== 'viewer'
          const d = s.date ? daysUntil(s.date) : null
          return (
            <li key={s.key} className="flex flex-col gap-2 px-5 py-3 sm:flex-row sm:items-center">
              <div className="flex min-w-0 flex-1 items-start gap-3">
                <span className="mt-0.5">{ICON[s.kind]}</span>
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                    <span className="text-sm font-medium">{s.title}</span>
                    {s.date && s.kind !== 'contract_link' && (
                      <Badge tone={d !== null && d <= 7 ? 'warn' : 'neutral'}>
                        {s.kind === 'contract' ? 'kündbar bis ' : s.kind === 'contract_cancel' ? 'endet ' : ''}
                        {s.kind === 'task' ? relDays(s.date) : fmtDate(s.date)}
                      </Badge>
                    )}
                  </div>
                  <p className="line-clamp-2 text-xs text-muted">{s.detail}</p>
                  <button onClick={() => setView(s)} className="inline-flex items-center gap-1 text-left text-xs text-muted underline-offset-2 hover:text-accent hover:underline">
                    <FileText className="size-3 shrink-0" />
                    {s.document_title}
                    {s.more_documents > 0 && ` und ${s.more_documents} weitere`}
                  </button>
                </div>
              </div>
              {canEdit && (
                <div className="flex shrink-0 items-center gap-1.5 pl-7 sm:pl-0">
                  <Button variant="secondary" className="px-3 py-1.5" icon={<Eye className="size-4" />} onClick={() => setView(s)} title="Dokument ansehen, bevor du entscheidest">
                    Ansehen
                  </Button>
                  <Button className="px-3 py-1.5" loading={busy === s.key} onClick={() => accept(s)}>
                    {ACCEPT[s.kind]}
                  </Button>
                  {(s.kind === 'task' || s.kind === 'contract') && (
                    <Button variant="ghost" className="px-2 py-1.5" icon={<PenLine className="size-4" />} onClick={() => adjust(s)} aria-label="Anpassen" title="Vorher anpassen" />
                  )}
                  <button onClick={() => dismiss(s)} title="Ausblenden – nicht mehr vorschlagen" className="rounded p-1.5 text-muted hover:bg-surface-2 hover:text-fg">
                    <X className="size-4" />
                  </button>
                </div>
              )}
            </li>
          )
        })}
      </ul>
      {items.length > 5 && (
        <button onClick={() => setAll((a) => !a)} className="w-full border-t border-line px-5 py-2 text-left text-xs text-muted hover:text-fg">
          {all ? 'Weniger anzeigen' : `Alle ${items.length} anzeigen`}
        </button>
      )}
      {view && (
        <PreviewModal
          s={view}
          canEdit={spaces.find((x) => x.id === view.space_id)?.role !== 'viewer'}
          busy={busy === view.key}
          onClose={() => setView(null)}
          onAccept={() => {
            setView(null)
            accept(view)
          }}
          onAdjust={() => {
            setView(null)
            adjust(view)
          }}
          onDismiss={() => {
            setView(null)
            dismiss(view)
          }}
        />
      )}
      <DeadlineModal
        open={!!edit}
        initial={(edit?.draft ?? {}) as Partial<Deadline>}
        onClose={() => setEdit(null)}
        onSaved={() => {
          if (edit) drop(edit)
          setEdit(null)
          bump()
        }}
      />
    </Card>
  )
}

/** Vorschau: das Dokument ansehen und direkt entscheiden, ohne die Übersicht zu verlassen */
function PreviewModal({ s, canEdit, busy, onClose, onAccept, onAdjust, onDismiss }: { s: Suggestion; canEdit: boolean; busy: boolean; onClose: () => void; onAccept: () => void; onAdjust: () => void; onDismiss: () => void }) {
  const [data, setData] = useState<DocDetail | null>(null)
  const [failed, setFailed] = useState(false)
  useEffect(() => {
    api<DocDetail>(`/documents/${s.document_id}`)
      .then(setData)
      .catch(() => setFailed(true))
  }, [s.document_id])
  const doc = data?.document
  const isPdf = doc && (doc.mime === 'application/pdf' || doc.has_archive)
  const isImage = doc && doc.mime.startsWith('image/') && !doc.mime.includes('svg')
  return (
    <Modal
      open
      wide
      onClose={onClose}
      title={s.title}
      footer={
        <div className="flex w-full flex-wrap items-center justify-between gap-2">
          <div className="flex gap-2">
            <Link to={`/documents/${s.document_id}`} className="inline-flex items-center gap-1.5 rounded-lg px-2 py-1.5 text-sm text-muted hover:bg-surface-2 hover:text-fg">
              <FileText className="size-4" /> Dokument öffnen
            </Link>
            {s.contract_id && (
              <Link to={`/contracts/${s.contract_id}`} className="inline-flex items-center gap-1.5 rounded-lg px-2 py-1.5 text-sm text-muted hover:bg-surface-2 hover:text-fg">
                <Handshake className="size-4" /> Vertrag ansehen
              </Link>
            )}
          </div>
          {canEdit && (
            <div className="flex gap-2">
              <Button variant="ghost" onClick={onDismiss} title="Nicht mehr vorschlagen">
                Ausblenden
              </Button>
              {(s.kind === 'task' || s.kind === 'contract') && (
                <Button variant="secondary" icon={<PenLine className="size-4" />} onClick={onAdjust}>
                  Anpassen
                </Button>
              )}
              <Button loading={busy} onClick={onAccept}>
                {ACCEPT[s.kind]}
              </Button>
            </div>
          )}
        </div>
      }
    >
      <div className="space-y-3">
        <div className="rounded-lg bg-surface-2 px-3 py-2 text-sm">
          <p className="text-xs font-medium uppercase tracking-wide text-muted">Erkannt</p>
          <p className="mt-0.5">{s.detail || '–'}</p>
          <p className="mt-1 text-xs text-muted">
            aus „{s.document_title}“{s.more_documents > 0 && ` und ${s.more_documents} weiteren Dokumenten`}
          </p>
        </div>
        <div className="h-[60dvh] overflow-auto rounded-lg border border-line">
          {failed ? (
            <p className="p-6 text-center text-sm text-muted">Dokument konnte nicht geladen werden.</p>
          ) : !doc ? (
            <Loading />
          ) : isPdf ? (
            <PdfView url={`/api/documents/${doc.id}/file${doc.has_archive ? '?variant=archive' : ''}`} />
          ) : isImage ? (
            <img src={`/api/documents/${doc.id}/file`} alt={doc.title} className="mx-auto max-h-full" />
          ) : (
            <pre className="whitespace-pre-wrap p-3 text-sm">{doc.content || 'Keine Vorschau verfügbar.'}</pre>
          )}
        </div>
      </div>
    </Modal>
  )
}
