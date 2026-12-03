import { useEffect, useState } from 'react'
import { Link, useNavigate, useParams } from 'react-router'
import { ArrowLeft, CalendarPlus, Copy, Copy as CopyIcon, Download, ExternalLink, FileText, Handshake, Moon, RefreshCw, Sparkles, Trash2 } from 'lucide-react'
import { api, type Deadline, type DocDetail, type Extracted } from '../api'
import { invalidateMeta, useApp, useMeta } from '../app'
import { fmtDate, fmtMoney, fmtSize } from '../format'
import PdfView from '../components/PdfView'
import { MetaSelect, TagPicker } from '../components/Pickers'
import { Badge, Button, Card, CardHeader, confirmAction, Field, Input, Loading, Select, Textarea, useToast } from '../ui'
import { StatusBadge } from './Documents'
import { DeadlineModal } from './Deadlines'

const SOURCES: Record<string, string> = { upload: 'Hochgeladen', mobile: 'Mit dem Handy gescannt', paperless: 'Aus Paperless übernommen', mail: 'Per E-Mail' }

export default function DocumentView() {
  const { id } = useParams()
  const nav = useNavigate()
  const { spaces, bump } = useApp()
  const toast = useToast()
  const [data, setData] = useState<DocDetail | null>(null)
  const [form, setForm] = useState({ title: '', doc_date: '', correspondent_id: null as string | null, doc_type_id: null as string | null, storage_path_id: null as string | null, tag_ids: [] as string[], notes: '', space_id: '' })
  const [dirty, setDirty] = useState(false)
  const [saving, setSaving] = useState(false)
  const [showText, setShowText] = useState(false)
  const [deadline, setDeadline] = useState<Partial<Deadline> | null>(null)
  const { meta, reload: reloadMeta } = useMeta(data?.document.space_id)

  const load = async () => {
    try {
      const d = await api<DocDetail>(`/documents/${id}`)
      setData(d)
      setForm({ title: d.document.title, doc_date: d.document.doc_date ?? '', correspondent_id: d.document.correspondent_id, doc_type_id: d.document.doc_type_id, storage_path_id: d.document.storage_path_id, tag_ids: d.tag_ids, notes: d.document.notes, space_id: d.document.space_id })
      setDirty(false)
    } catch (e) {
      toast.error(e)
      nav('/documents', { replace: true })
    }
  }
  useEffect(() => {
    load()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [id])

  // Während der Verarbeitung nachladen (Text, Datum, Vorschau kommen nach)
  const processing = data && (data.document.status === 'pending' || data.document.status === 'processing')
  useEffect(() => {
    if (!processing || dirty) return
    const t = setInterval(load, 2500)
    return () => clearInterval(t)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [processing, dirty])

  if (!data) return <Loading />
  const doc = data.document
  const canEdit = data.role !== 'viewer'
  const set = <K extends keyof typeof form>(k: K, v: (typeof form)[K]) => {
    setForm((f) => ({ ...f, [k]: v }))
    setDirty(true)
  }
  const fileUrl = `/api/documents/${doc.id}/file${doc.has_archive ? '?variant=archive' : ''}`
  const isPdf = doc.mime === 'application/pdf' || doc.has_archive
  const isImage = doc.mime.startsWith('image/') && !doc.mime.includes('svg')

  const save = async () => {
    setSaving(true)
    try {
      await api(`/documents/${doc.id}`, { method: 'PUT', body: { ...form, doc_date: form.doc_date || null } })
      if (form.space_id !== doc.space_id) invalidateMeta()
      toast.ok('Gespeichert')
      bump()
      await load()
    } catch (e) {
      toast.error(e)
    } finally {
      setSaving(false)
    }
  }

  const remove = async () => {
    if (!confirmAction(`„${doc.title}“ endgültig löschen?`)) return
    try {
      await api(`/documents/${doc.id}`, { method: 'DELETE' })
      toast.ok('Gelöscht')
      bump()
      nav('/documents')
    } catch (e) {
      toast.error(e)
    }
  }

  const reprocess = async () => {
    try {
      await api(`/documents/${doc.id}/reprocess`, { method: 'POST' })
      toast.ok('Wird neu gelesen')
      load()
    } catch (e) {
      toast.error(e)
    }
  }

  const correspondentName = meta?.correspondents.find((c) => c.id === form.correspondent_id)?.name ?? ''
  const editable = spaces.filter((s) => s.role !== 'viewer')
  const ex = data.extracted
  const contractUrl = () => {
    const p = new URLSearchParams({ space: doc.space_id, doc: doc.id, provider: correspondentName, title: form.title })
    if (ex?.amount_cents) p.set('amount', (ex.amount_cents / 100).toFixed(2).replace('.', ','))
    if (ex?.contract_number) p.set('contract_number', ex.contract_number)
    if (ex?.customer_number) p.set('customer_number', ex.customer_number)
    if (ex?.start_date) p.set('start_date', ex.start_date)
    if (ex?.term_months) p.set('term', String(ex.term_months))
    if (ex?.renewal_months) {
      p.set('renewal', 'renew')
      p.set('renewal_months', String(ex.renewal_months))
    } else if (ex?.renewal_open) p.set('renewal', 'open')
    if (ex?.notice_value) {
      p.set('notice_value', String(ex.notice_value))
      p.set('notice_unit', ex.notice_unit ?? 'months')
    }
    return `/contracts/new?${p}`
  }
  const notSimilar = async () => {
    try {
      await api('/notices/dismiss', { body: { key: `similar:${doc.id}`, space_id: doc.space_id } })
      load()
    } catch (e) {
      toast.error(e)
    }
  }

  return (
    <>
      <div className="mb-4 flex flex-wrap items-center justify-between gap-3">
        <button onClick={() => nav(-1)} className="flex items-center gap-1.5 text-sm text-muted hover:text-fg">
          <ArrowLeft className="size-4" /> Zurück
        </button>
        <div className="flex flex-wrap gap-2">
          <a href={`/api/documents/${doc.id}/file?download=1`} className="inline-flex items-center gap-2 rounded-lg border border-line bg-surface-2 px-3.5 py-2 text-sm font-medium hover:border-muted/40">
            <Download className="size-4" /> Original
          </a>
          {doc.has_archive && (
            <a href={`/api/documents/${doc.id}/file?variant=archive&download=1`} className="inline-flex items-center gap-2 rounded-lg border border-line bg-surface-2 px-3.5 py-2 text-sm font-medium hover:border-muted/40" title="PDF mit erkanntem Text – durchsuchbar und kopierbar">
              <Download className="size-4" /> Durchsuchbares PDF
            </a>
          )}
          {canEdit && (
            <Button variant="danger" icon={<Trash2 className="size-4" />} onClick={remove}>
              Löschen
            </Button>
          )}
        </div>
      </div>

      <div className="grid grid-cols-1 gap-6 lg:grid-cols-[minmax(0,1fr)_400px]">
        <Card className="min-h-[300px] p-3 sm:p-4">
          {isPdf ? (
            <PdfView url={fileUrl} />
          ) : isImage ? (
            <img src={`/api/documents/${doc.id}/file`} alt={doc.title} className="mx-auto max-h-[80vh] rounded-md" />
          ) : doc.mime.startsWith('text/') ? (
            <pre className="max-h-[80vh] overflow-auto whitespace-pre-wrap p-2 text-sm">{doc.content}</pre>
          ) : (
            <div className="flex flex-col items-center gap-3 py-20 text-center text-sm text-muted">
              <FileText className="size-10" />
              Für diesen Dateityp gibt es keine Vorschau.
              <a href={`/api/documents/${doc.id}/file?download=1`} className="text-accent">
                Herunterladen
              </a>
            </div>
          )}
          {isPdf && (
            <a href={fileUrl} target="_blank" rel="noopener" className="mt-2 inline-flex items-center gap-1.5 text-xs text-muted hover:text-fg">
              <ExternalLink className="size-3.5" /> In neuem Tab öffnen
            </a>
          )}
        </Card>

        <div className="space-y-5">
          {data.similar && (
            <div className="flex items-start gap-3 rounded-xl border border-accent/30 bg-accent/5 px-4 py-3 text-sm">
              <CopyIcon className="mt-0.5 size-4 shrink-0 text-accent" />
              <div className="min-w-0 flex-1">
                <p className="font-medium">Doppelt eingescannt?</p>
                <p className="text-muted">
                  Sieht fast genauso aus wie{' '}
                  <Link to={`/documents/${data.similar.id}`} className="text-accent underline">
                    „{data.similar.title}“
                  </Link>
                  {data.similar.doc_date && ` vom ${fmtDate(data.similar.doc_date)}`}.
                </p>
              </div>
              {canEdit && (
                <Button variant="ghost" onClick={notSimilar}>
                  Kein Duplikat
                </Button>
              )}
            </div>
          )}
          <Card>
            <CardHeader title="Angaben" actions={<StatusBadge status={doc.status} />} />
            {doc.needs_ocr && (
              <p className="mx-5 mt-4 flex items-center gap-2 rounded-lg bg-surface-2 px-3 py-2 text-xs text-muted">
                <Moon className="size-3.5 shrink-0" /> Sparmodus: Die Texterkennung läuft heute Nacht, danach wird das Dokument automatisch zugeordnet.
              </p>
            )}
            <div className="space-y-4 px-5 py-4">
              <Field label="Titel">
                <Input value={form.title} onChange={(e) => set('title', e.target.value)} disabled={!canEdit} />
              </Field>
              <div className="grid grid-cols-2 gap-3">
                <Field label="Datum">
                  <Input type="date" value={form.doc_date} onChange={(e) => set('doc_date', e.target.value)} disabled={!canEdit} />
                </Field>
                <Field label="Art">
                  <MetaSelect spaceId={doc.space_id} kind="types" items={meta?.types ?? []} value={form.doc_type_id} onChange={(v) => set('doc_type_id', v)} onCreated={reloadMeta} placeholder="–" disabled={!canEdit} />
                </Field>
              </div>
              <Field label="Absender">
                <MetaSelect spaceId={doc.space_id} kind="correspondents" items={meta?.correspondents ?? []} value={form.correspondent_id} onChange={(v) => set('correspondent_id', v)} onCreated={reloadMeta} placeholder="Unbekannt" disabled={!canEdit} />
              </Field>
              <Field label="Schlagwörter">
                <TagPicker spaceId={doc.space_id} tags={meta?.tags ?? []} value={form.tag_ids} onChange={(v) => set('tag_ids', v)} onCreated={reloadMeta} disabled={!canEdit} />
              </Field>
              {((meta?.paths.length ?? 0) > 0 || data.mirror_path) && (
                <Field label="Speicherpfad" hint={data.mirror_path ? <span className="break-all">Im Ablage-Ordner: {data.mirror_path}</span> : 'Legt fest, wo die Datei im Ablage-Ordner liegt'}>
                  <MetaSelect spaceId={doc.space_id} kind="paths" items={meta?.paths ?? []} value={form.storage_path_id} onChange={(v) => set('storage_path_id', v)} onCreated={reloadMeta} placeholder="Standard des Bereichs" disabled={!canEdit} />
                </Field>
              )}
              <Field label="Notiz">
                <Textarea rows={3} value={form.notes} onChange={(e) => set('notes', e.target.value)} disabled={!canEdit} placeholder="z. B. „Original liegt im Ordner Versicherungen“" />
              </Field>
              {editable.length > 1 && canEdit && (
                <Field label="Bereich" hint="Verschieben z. B. von „Privat“ nach „Familie“">
                  <Select value={form.space_id} onChange={(e) => set('space_id', e.target.value)}>
                    {editable.map((s) => (
                      <option key={s.id} value={s.id}>
                        {s.name}
                      </option>
                    ))}
                  </Select>
                </Field>
              )}
              {canEdit && (
                <Button onClick={save} loading={saving} disabled={!dirty} className="w-full">
                  Speichern
                </Button>
              )}
            </div>
          </Card>

          <Card>
            <CardHeader title="Verknüpft" />
            <div className="space-y-2 px-5 py-4 text-sm">
              {data.contracts.map((c) => (
                <Link key={c.id} to={`/contracts/${c.id}`} className="flex items-center gap-2 hover:text-accent">
                  <Handshake className="size-4 text-muted" /> {c.title}
                </Link>
              ))}
              {data.deadlines.map((f) => (
                <Link key={f.id} to={`/deadlines/${f.id}`} className="flex items-center gap-2 hover:text-accent">
                  <CalendarPlus className="size-4 text-muted" /> {f.title} · {fmtDate(f.due_date)} {f.done_at && <Badge tone="ok">erledigt</Badge>}
                </Link>
              ))}
              {canEdit && (
                <div className="flex flex-wrap gap-2 pt-1">
                  <Button variant="secondary" icon={<CalendarPlus className="size-4" />} onClick={() => setDeadline({ space_id: doc.space_id, document_id: doc.id, title: form.title })}>
                    Frist eintragen
                  </Button>
                  <Button variant="secondary" icon={<Handshake className="size-4" />} onClick={() => nav(contractUrl())}>
                    Als Vertrag anlegen
                  </Button>
                </div>
              )}
            </div>
          </Card>

          {ex && (
            <Recognized
              ex={ex}
              canEdit={canEdit}
              onDeadline={() =>
                setDeadline({
                  space_id: doc.space_id,
                  document_id: doc.id,
                  title: `Zahlung: ${correspondentName || form.title}`,
                  kind: 'payment',
                  due_date: ex.due_date,
                  remind_days: 3,
                  notes: [ex.amount_cents ? fmtMoney(ex.amount_cents) : '', ex.iban ? `IBAN ${ex.iban}` : '', ex.invoice_number ? `Rechnung ${ex.invoice_number}` : ''].filter(Boolean).join(' · '),
                })
              }
              onContract={() => nav(contractUrl())}
            />
          )}

          <Card>
            <CardHeader
              title="Erkannter Text"
              actions={
                <div className="flex gap-1">
                  {canEdit && doc.status !== 'processing' && (
                    <Button variant="ghost" icon={<RefreshCw className="size-4" />} onClick={reprocess} title="Text neu erkennen">
                      Neu lesen
                    </Button>
                  )}
                  <Button variant="ghost" onClick={() => setShowText(!showText)}>
                    {showText ? 'Ausblenden' : 'Anzeigen'}
                  </Button>
                </div>
              }
            />
            {doc.status === 'failed' && <p className="mx-5 mt-4 rounded-lg bg-bad/10 px-3 py-2 text-sm text-bad">{doc.error || 'Verarbeitung fehlgeschlagen'}</p>}
            {showText && <pre className="max-h-96 overflow-auto whitespace-pre-wrap px-5 py-4 text-xs leading-relaxed text-muted">{doc.content || 'Kein Text erkannt.'}</pre>}
            <dl className="grid grid-cols-2 gap-x-4 gap-y-1 border-t border-line px-5 py-3 text-xs text-muted">
              <dt>Datei</dt>
              <dd className="truncate text-right" title={doc.original_name}>
                {doc.original_name}
              </dd>
              <dt>Größe</dt>
              <dd className="text-right">{fmtSize(doc.size)}</dd>
              <dt>Hinzugefügt</dt>
              <dd className="text-right">{fmtDate(doc.added_at)}</dd>
              <dt>Herkunft</dt>
              <dd className="text-right">{SOURCES[doc.source] ?? doc.source}</dd>
            </dl>
          </Card>
        </div>
      </div>
      <DeadlineModal
        open={!!deadline}
        onClose={() => setDeadline(null)}
        initial={deadline ?? {}}
        onSaved={() => {
          setDeadline(null)
          load()
        }}
      />
    </>
  )
}

const UNIT: Record<string, [string, string]> = { days: ['Tag', 'Tage'], weeks: ['Woche', 'Wochen'], months: ['Monat', 'Monate'] }
const months = (n: number) => (n % 12 === 0 ? `${n / 12} ${n === 12 ? 'Jahr' : 'Jahre'}` : `${n} ${n === 1 ? 'Monat' : 'Monate'}`)

/** Automatisch erkannte Angaben mit Vorschlägen per Klick */
function Recognized({ ex, canEdit, onDeadline, onContract }: { ex: Extracted; canEdit: boolean; onDeadline: () => void; onContract: () => void }) {
  const toast = useToast()
  const rows: [string, React.ReactNode][] = []
  if (ex.amount_cents) rows.push([ex.amount_label || 'Betrag', fmtMoney(ex.amount_cents)])
  if (ex.due_date) rows.push(['Fällig am', fmtDate(ex.due_date)])
  if (ex.iban)
    rows.push([
      'IBAN',
      <button key="iban" className="inline-flex items-center gap-1 font-mono hover:text-accent" title="Kopieren" onClick={() => navigator.clipboard.writeText(ex.iban!.replace(/ /g, '')).then(() => toast.ok('IBAN kopiert'))}>
        {ex.iban} <Copy className="size-3" />
      </button>,
    ])
  if (ex.invoice_number) rows.push(['Rechnungsnummer', ex.invoice_number])
  if (ex.customer_number) rows.push(['Kundennummer', ex.customer_number])
  if (ex.contract_number) rows.push(['Vertragsnummer', ex.contract_number])
  if (ex.start_date) rows.push(['Beginn', fmtDate(ex.start_date)])
  if (ex.term_months) rows.push(['Laufzeit', months(ex.term_months)])
  if (ex.notice_value) rows.push(['Kündigungsfrist', `${ex.notice_value} ${UNIT[ex.notice_unit ?? 'months'][ex.notice_value === 1 ? 0 : 1]}`])
  if (ex.renewal_months) rows.push(['Verlängerung', `um ${months(ex.renewal_months)}`])
  else if (ex.renewal_open) rows.push(['Danach', 'jederzeit kündbar'])
  if (rows.length === 0) return null
  const contractish = ex.kind === 'contract'
  return (
    <Card>
      <CardHeader title={<span className="flex items-center gap-2"><Sparkles className="size-4 text-accent" /> Erkannt</span>} subtitle="Automatisch aus dem Text gelesen – bitte kurz prüfen" />
      <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1.5 px-5 py-4 text-sm">
        {rows.map(([k, v]) => (
          <div key={k} className="contents">
            <dt className="text-muted">{k}</dt>
            <dd className="truncate text-right">{v}</dd>
          </div>
        ))}
      </dl>
      {canEdit && (ex.due_date || contractish) && (
        <div className="flex flex-wrap gap-2 border-t border-line px-5 py-3">
          {ex.due_date && (
            <Button variant="secondary" icon={<CalendarPlus className="size-4" />} onClick={onDeadline}>
              Zahlung als Frist eintragen
            </Button>
          )}
          {contractish && (
            <Button variant="secondary" icon={<Handshake className="size-4" />} onClick={onContract}>
              Vertrag mit diesen Angaben anlegen
            </Button>
          )}
        </div>
      )}
    </Card>
  )
}
