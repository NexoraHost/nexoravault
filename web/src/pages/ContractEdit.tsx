import { copyText } from '../clipboard'
import { useEffect, useState } from 'react'
import { Link, useNavigate, useParams, useSearchParams } from 'react-router'
import { ArrowLeft, Ban, Copy, FileText, Mail, Plus, Printer, Search, Trash2, X } from 'lucide-react'
import { api, downloadPost, spaceLabel, type Contract, type DocRow } from '../api'
import { useFeatures } from '../features'
import { useApp } from '../app'
import { CATEGORIES, fmtDate, fmtMoney, INTERVALS } from '../format'
import { Badge, Button, Card, CardHeader, confirmAction, Field, Input, Loading, Modal, Select, Textarea, useToast } from '../ui'
import { statusText } from './Contracts'
import { DocThumb } from './Documents'

type Form = Omit<Contract, 'id' | 'status' | 'monthly_cents' | 'role' | 'documents'> & { document_ids: string[]; amount: string }

const empty = (space: string): Form => ({
  space_id: space,
  title: '',
  provider: '',
  provider_address: '',
  category: 'sonstiges',
  contract_number: '',
  customer_number: '',
  amount_cents: 0,
  amount: '',
  billing_interval: 'monthly',
  start_date: '',
  initial_term_months: 0,
  renewal_mode: 'open',
  renewal_months: 12,
  notice_value: 1,
  notice_unit: 'months',
  cancelled_on: '',
  ends_on: '',
  remind_days: 14,
  notes: '',
  document_ids: [],
})

export default function ContractEdit() {
  const { id } = useParams()
  const [params] = useSearchParams()
  const nav = useNavigate()
  const toast = useToast()
  const { spaces, targetSpace, bump } = useApp()
  const isNew = !id
  const [contract, setContract] = useState<Contract | null>(null)
  const [form, setForm] = useState<Form | null>(null)
  const [docs, setDocs] = useState<{ id: string; title: string; has_thumb: boolean; doc_date: string | null }[]>([])
  const [saving, setSaving] = useState(false)
  const [letter, setLetter] = useState<{ text: string; missing_sender: boolean } | null>(null)
  const [picker, setPicker] = useState(false)

  useEffect(() => {
    if (isNew) {
      const f = empty(params.get('space') ?? targetSpace?.id ?? '')
      f.title = params.get('title') ?? ''
      f.provider = params.get('provider') ?? ''
      // Aus dem Dokument erkannte Angaben übernehmen (bitte prüfen)
      const num = (k: string) => {
        const v = Number(params.get(k))
        return Number.isFinite(v) && v > 0 ? v : null
      }
      f.amount = params.get('amount') ?? ''
      const cat = params.get('category')
      if (cat && cat in CATEGORIES) f.category = cat
      const iv = params.get('interval')
      if (iv === 'monthly' || iv === 'quarterly' || iv === 'halfyearly' || iv === 'yearly') f.billing_interval = iv
      f.contract_number = params.get('contract_number') ?? ''
      f.customer_number = params.get('customer_number') ?? ''
      f.start_date = params.get('start_date') ?? ''
      f.initial_term_months = num('term') ?? f.initial_term_months
      const renewal = params.get('renewal')
      if (renewal === 'renew' || renewal === 'open') f.renewal_mode = renewal
      f.renewal_months = num('renewal_months') ?? f.renewal_months
      f.notice_value = num('notice_value') ?? f.notice_value
      const unit = params.get('notice_unit')
      if (unit === 'days' || unit === 'weeks' || unit === 'months') f.notice_unit = unit
      const doc = params.get('doc')
      if (doc) {
        f.document_ids = [doc]
        api<{ document: { id: string; title: string; has_thumb: boolean; doc_date: string | null } }>(`/documents/${doc}`)
          .then((d) => setDocs([d.document]))
          .catch(() => {})
        // Alles, was im Dokument steht, vom Server ausfüllen lassen (auch Anschrift des Anbieters)
        api<Partial<Contract>>(`/documents/${doc}/contract-draft`)
          .then((d) =>
            setForm((prev) => {
              if (!prev) return prev
              const n: Form = { ...prev }
              const text = (k: 'title' | 'provider' | 'provider_address' | 'contract_number' | 'customer_number') => {
                const v = d[k]
                if (typeof v === 'string' && v.trim()) n[k] = v
              }
              ;(['title', 'provider', 'provider_address', 'contract_number', 'customer_number'] as const).forEach(text)
              if (d.category && d.category in CATEGORIES) n.category = d.category
              if (d.amount_cents && d.amount_cents > 0) {
                n.amount = (d.amount_cents / 100).toFixed(2).replace('.', ',')
                if (d.billing_interval) n.billing_interval = d.billing_interval
              }
              if (d.start_date) n.start_date = d.start_date
              if (d.initial_term_months) n.initial_term_months = d.initial_term_months
              if (d.renewal_mode) n.renewal_mode = d.renewal_mode
              if (d.renewal_months) n.renewal_months = d.renewal_months
              if (d.notice_value) n.notice_value = d.notice_value
              if (d.notice_unit) n.notice_unit = d.notice_unit
              return n
            }),
          )
          .catch(() => {})
      }
      setForm(f)
      return
    }
    api<Contract>(`/contracts/${id}`)
      .then((c) => {
        setContract(c)
        setDocs(c.documents ?? [])
        setForm({
          ...c,
          start_date: c.start_date ?? '',
          cancelled_on: c.cancelled_on ?? '',
          ends_on: c.ends_on ?? '',
          amount: c.amount_cents ? (c.amount_cents / 100).toFixed(2).replace('.', ',') : '',
          document_ids: (c.documents ?? []).map((d) => d.id),
        })
      })
      .catch((e) => {
        toast.error(e)
        nav('/contracts', { replace: true })
      })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [id])

  if (!form) return <Loading />
  const canEdit = isNew || contract?.role !== 'viewer'
  const set = <K extends keyof Form>(k: K, v: Form[K]) => setForm((f) => (f ? { ...f, [k]: v } : f))
  // Versicherung gewählt und Laufzeit noch nicht ausgefüllt → übliche Bedingungen vorschlagen
  const setCategory = (c: string) =>
    setForm((f) => {
      if (!f) return f
      const next = { ...f, category: c }
      if (c === 'versicherung' && f.renewal_mode === 'open' && f.initial_term_months === 0) {
        Object.assign(next, { renewal_mode: 'renew', renewal_months: 12, initial_term_months: 12, notice_value: 3, notice_unit: 'months', billing_interval: f.amount ? f.billing_interval : 'yearly' })
      }
      return next
    })

  const payload = (f: Form) => {
    const amount = Math.round(parseFloat((f.amount || '0').replace(/\./g, '').replace(',', '.')) * 100)
    const { amount: _a, ...rest } = f
    void _a
    return { ...rest, amount_cents: Number.isFinite(amount) ? amount : 0, start_date: f.start_date || null, cancelled_on: f.cancelled_on || null, ends_on: f.ends_on || null }
  }

  const save = async (f: Form = form) => {
    setSaving(true)
    try {
      if (isNew) {
        const { id: newId } = await api<{ id: string }>('/contracts', { body: payload(f) })
        toast.ok('Vertrag angelegt')
        bump()
        nav(`/contracts/${newId}`, { replace: true })
      } else {
        await api(`/contracts/${id}`, { method: 'PUT', body: payload(f) })
        const c = await api<Contract>(`/contracts/${id}`)
        setContract(c)
        toast.ok('Gespeichert')
        bump()
      }
    } catch (e) {
      toast.error(e)
    } finally {
      setSaving(false)
    }
  }

  const remove = async () => {
    if (!confirmAction(`Vertrag „${form.title}“ löschen? Verknüpfte Dokumente bleiben erhalten.`)) return
    try {
      await api(`/contracts/${id}`, { method: 'DELETE' })
      bump()
      nav('/contracts')
    } catch (e) {
      toast.error(e)
    }
  }

  const markCancelled = async () => {
    const today = new Date().toISOString().slice(0, 10)
    const f = { ...form, cancelled_on: today }
    setForm(f)
    await save(f)
  }

  const openLetter = async () => {
    try {
      setLetter(await api(`/contracts/${id}/letter`))
    } catch (e) {
      toast.error(e)
    }
  }

  const editable = spaces.filter((s) => s.role !== 'viewer')
  const st = contract ? statusText(contract) : null

  return (
    <>
      <div className="mb-4 flex flex-wrap items-center justify-between gap-3">
        <Link to="/contracts" className="flex items-center gap-1.5 text-sm text-muted hover:text-fg">
          <ArrowLeft className="size-4" /> Verträge
        </Link>
        {!isNew && canEdit && (
          <Button variant="danger" icon={<Trash2 className="size-4" />} onClick={remove}>
            Löschen
          </Button>
        )}
      </div>
      <h1 className="mb-1 text-2xl font-semibold">{isNew ? 'Neuer Vertrag' : form.title}</h1>
      {contract && (
        <p className="mb-6 text-sm text-muted">
          {[contract.provider, CATEGORIES[contract.category]].filter(Boolean).join(' · ')}
          {contract.monthly_cents > 0 && ` · ${fmtMoney(contract.monthly_cents)} pro Monat`}
        </p>
      )}

      {contract && st && (
        <Card className="mb-6 flex flex-wrap items-center gap-4 px-5 py-4">
          <div className="min-w-0 flex-1">
            <div className="text-sm text-muted">Status</div>
            <div className="mt-0.5 font-semibold">
              <Badge tone={st.tone} className="text-sm">
                {st.text}
              </Badge>
            </div>
            {contract.status.state === 'active' && !contract.status.anytime && contract.renewal_mode === 'renew' && contract.status.earliest_end && (
              <p className="mt-2 text-sm text-muted">
                Kündigst du bis {fmtDate(contract.status.cancel_by)}, endet der Vertrag am {fmtDate(contract.status.earliest_end)}. Sonst verlängert er sich um {contract.renewal_months} Monate.
              </p>
            )}
            {contract.status.state === 'unknown' && <p className="mt-2 text-sm text-muted">Trag Beginn und Laufzeit ein, dann berechnet NexoraVault die Kündigungsfrist.</p>}
          </div>
          {contract.status.state === 'active' && (
            <div className="flex flex-wrap gap-2">
              <Button variant="secondary" icon={<FileText className="size-4" />} onClick={openLetter}>
                Kündigungsschreiben
              </Button>
              {canEdit && (
                <Button variant="secondary" icon={<Ban className="size-4" />} onClick={markCancelled}>
                  Als gekündigt markieren
                </Button>
              )}
            </div>
          )}
        </Card>
      )}

      <form
        onSubmit={(e) => {
          e.preventDefault()
          save()
        }}
        className="grid grid-cols-1 gap-6 lg:grid-cols-2"
      >
        <Card className="self-start">
          <CardHeader title="Vertrag" />
          <div className="space-y-4 px-5 py-4">
            <Field label="Bezeichnung">
              <Input value={form.title} onChange={(e) => set('title', e.target.value)} placeholder="z. B. Handyvertrag, Hausratversicherung" required disabled={!canEdit} />
            </Field>
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <Field label="Anbieter">
                <Input value={form.provider} onChange={(e) => set('provider', e.target.value)} placeholder="z. B. Telekom" disabled={!canEdit} />
              </Field>
              <Field label="Kategorie">
                <Select value={form.category} onChange={(e) => setCategory(e.target.value)} disabled={!canEdit}>
                  {Object.entries(CATEGORIES).map(([k, v]) => (
                    <option key={k} value={k}>
                      {v}
                    </option>
                  ))}
                </Select>
              </Field>
            </div>
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <Field label="Vertragsnummer">
                <Input value={form.contract_number} onChange={(e) => set('contract_number', e.target.value)} disabled={!canEdit} />
              </Field>
              <Field label="Kundennummer">
                <Input value={form.customer_number} onChange={(e) => set('customer_number', e.target.value)} disabled={!canEdit} />
              </Field>
            </div>
            <Field label="Anschrift des Anbieters" hint="Für das Kündigungsschreiben">
              <Textarea rows={3} value={form.provider_address} onChange={(e) => set('provider_address', e.target.value)} placeholder={'Kundenservice\nPostfach 1234\n12345 Musterstadt'} disabled={!canEdit} />
            </Field>
            <div className="grid grid-cols-2 gap-3">
              <Field label="Betrag (€)">
                <Input inputMode="decimal" value={form.amount} onChange={(e) => set('amount', e.target.value)} placeholder="39,99" disabled={!canEdit} />
              </Field>
              <Field label="Zahlung">
                <Select value={form.billing_interval} onChange={(e) => set('billing_interval', e.target.value as Form['billing_interval'])} disabled={!canEdit}>
                  {Object.entries(INTERVALS).map(([k, v]) => (
                    <option key={k} value={k}>
                      {v}
                    </option>
                  ))}
                </Select>
              </Field>
            </div>
            {(editable.length > 1 || !form.space_id || editable.some((s) => s.invited)) && (
              <Field label="Bereich">
                <Select value={form.space_id} onChange={(e) => set('space_id', e.target.value)} disabled={!canEdit} required>
                  {!form.space_id && (
                    <option value="" disabled>
                      Bitte wählen
                    </option>
                  )}
                  {editable.map((s) => (
                    <option key={s.id} value={s.id}>
                      {spaceLabel(s)}
                    </option>
                  ))}
                </Select>
              </Field>
            )}
          </div>
        </Card>

        <div className="space-y-6">
          <Card>
            <CardHeader title="Laufzeit & Kündigung" subtitle="Steht meist im Vertrag oder in den AGB unter „Laufzeit“." />
            <div className="space-y-4 px-5 py-4">
              {form.category === 'versicherung' && (
                <p className="rounded-lg border border-line bg-surface-2/50 px-3 py-2 text-sm text-muted">
                  Versicherungen verlängern sich meist jedes Jahr zur <b className="font-medium text-fg">Hauptfälligkeit</b> und sind bis 3 Monate vorher kündbar. Als Vertragsbeginn den Beginn laut Versicherungsschein eintragen (oder die letzte Hauptfälligkeit) – dann rechnet NexoraVault jedes Jahr die Frist neu.
                </p>
              )}
              <div className="grid grid-cols-2 gap-3">
                <Field label="Vertragsbeginn">
                  <Input type="date" value={form.start_date ?? ''} onChange={(e) => set('start_date', e.target.value)} disabled={!canEdit} />
                </Field>
                <Field label="Mindestlaufzeit" hint="in Monaten, 0 = keine">
                  <Input type="number" min={0} max={600} value={form.initial_term_months} onChange={(e) => set('initial_term_months', Number(e.target.value))} disabled={!canEdit} />
                </Field>
              </div>
              <Field label="Danach">
                <Select value={form.renewal_mode} onChange={(e) => set('renewal_mode', e.target.value as Form['renewal_mode'])} disabled={!canEdit}>
                  <option value="open">jederzeit mit Frist kündbar (üblich bei neuen Verträgen)</option>
                  <option value="renew">verlängert sich automatisch</option>
                  <option value="none">endet automatisch</option>
                </Select>
              </Field>
              {form.renewal_mode === 'renew' && (
                <Field label="Verlängerung um (Monate)">
                  <Input type="number" min={1} max={600} value={form.renewal_months} onChange={(e) => set('renewal_months', Number(e.target.value))} disabled={!canEdit} />
                </Field>
              )}
              {form.renewal_mode === 'none' && (
                <Field label="Endet am" hint="Leer lassen, wenn es sich aus Beginn + Laufzeit ergibt">
                  <Input type="date" value={form.ends_on ?? ''} onChange={(e) => set('ends_on', e.target.value)} disabled={!canEdit} />
                </Field>
              )}
              {form.renewal_mode !== 'none' && (
                <div className="grid grid-cols-2 gap-3">
                  <Field label="Kündigungsfrist">
                    <Input type="number" min={0} max={1000} value={form.notice_value} onChange={(e) => set('notice_value', Number(e.target.value))} disabled={!canEdit} />
                  </Field>
                  <Field label="Einheit">
                    <Select value={form.notice_unit} onChange={(e) => set('notice_unit', e.target.value as Form['notice_unit'])} disabled={!canEdit}>
                      <option value="days">Tage</option>
                      <option value="weeks">Wochen</option>
                      <option value="months">Monate</option>
                    </Select>
                  </Field>
                </div>
              )}
              <div className="grid grid-cols-2 gap-3">
                <Field label="Erinnern" hint="Tage vor der Frist">
                  <Input type="number" min={0} max={365} value={form.remind_days} onChange={(e) => set('remind_days', Number(e.target.value))} disabled={!canEdit} />
                </Field>
                <Field label="Gekündigt am" hint="Leer = läuft">
                  <Input type="date" value={form.cancelled_on ?? ''} onChange={(e) => set('cancelled_on', e.target.value)} disabled={!canEdit} />
                </Field>
              </div>
              <p className="text-xs text-muted">Die Berechnung ist eine Hilfe ohne Gewähr – maßgeblich ist dein Vertrag.</p>
            </div>
          </Card>

          <Card>
            <CardHeader
              title="Dokumente"
              actions={
                canEdit && (
                  <Button variant="ghost" icon={<Plus className="size-4" />} onClick={() => setPicker(true)}>
                    Verknüpfen
                  </Button>
                )
              }
            />
            <div className="space-y-2 px-5 py-4">
              {docs.length === 0 && <p className="text-sm text-muted">Verknüpfe Vertrag, AGB und Rechnungen – dann hast du alles beisammen.</p>}
              {docs.map((d) => (
                <div key={d.id} className="flex items-center gap-3">
                  <DocThumb id={d.id} hasThumb={d.has_thumb} mime="application/pdf" className="h-12 w-9 shrink-0" />
                  <Link to={`/documents/${d.id}`} className="min-w-0 flex-1 truncate text-sm hover:text-accent">
                    {d.title}
                    <span className="block text-xs text-muted">{fmtDate(d.doc_date)}</span>
                  </Link>
                  {canEdit && (
                    <button
                      type="button"
                      onClick={() => {
                        setDocs(docs.filter((x) => x.id !== d.id))
                        set('document_ids', form.document_ids.filter((x) => x !== d.id))
                      }}
                      className="p-1 text-muted hover:text-bad"
                      aria-label="Verknüpfung lösen"
                    >
                      <X className="size-4" />
                    </button>
                  )}
                </div>
              ))}
            </div>
          </Card>

          <Card>
            <CardHeader title="Notizen" />
            <div className="px-5 py-4">
              <Textarea rows={3} value={form.notes} onChange={(e) => set('notes', e.target.value)} placeholder="z. B. Tarif, Kundenportal, Ansprechpartner" disabled={!canEdit} />
            </div>
          </Card>
        </div>

        {canEdit && (
          <div className="sticky bottom-20 z-20 flex items-center justify-end gap-3 rounded-xl border border-line bg-surface/95 px-4 py-3 shadow-xl backdrop-blur md:bottom-4 lg:col-span-2">
            <span className="mr-auto hidden text-sm text-muted sm:block">{isNew ? 'Noch nicht gespeichert' : 'Änderungen werden erst beim Speichern übernommen'}</span>
            <Button type="submit" loading={saving}>
              {isNew ? 'Vertrag anlegen' : 'Änderungen speichern'}
            </Button>
          </div>
        )}
      </form>

      <LetterModal letter={letter} onClose={() => setLetter(null)} provider={form.provider} contractId={id} />
      <DocPicker
        open={picker}
        spaceId={form.space_id}
        onClose={() => setPicker(false)}
        onPick={(d) => {
          if (!form.document_ids.includes(d.id)) {
            setDocs([...docs, d])
            set('document_ids', [...form.document_ids, d.id])
          }
          setPicker(false)
        }}
      />
    </>
  )
}

function LetterModal({ letter, onClose, provider, contractId }: { letter: { text: string; missing_sender: boolean } | null; onClose: () => void; provider: string; contractId?: string }) {
  const toast = useToast()
  const feats = useFeatures()
  const [text, setText] = useState('')
  useEffect(() => setText(letter?.text ?? ''), [letter])
  const print = () => {
    const w = window.open('', '_blank')
    if (!w) return
    const pre = w.document.createElement('pre')
    pre.textContent = text
    pre.style.cssText = 'font: 12pt/1.5 Arial, sans-serif; white-space: pre-wrap; margin: 2.5cm 2cm;'
    w.document.title = `Kündigung ${provider}`
    w.document.body.appendChild(pre)
    w.print()
  }
  return (
    <Modal
      open={!!letter}
      onClose={onClose}
      title="Kündigungsschreiben"
      wide
      footer={
        <>
          <a href={`mailto:?subject=${encodeURIComponent('Kündigung')}&body=${encodeURIComponent(text)}`} className="inline-flex items-center gap-2 rounded-lg border border-line bg-surface-2 px-3.5 py-2 text-sm font-medium">
            <Mail className="size-4" /> Als E-Mail
          </a>
          <Button variant="secondary" icon={<Printer className="size-4" />} onClick={print}>
            Drucken
          </Button>
          {feats?.features.letter_pdf && contractId && (
            <Button
              variant="secondary"
              icon={<FileText className="size-4" />}
              onClick={() => downloadPost(`/contracts/${contractId}/letter.pdf`, { text }, 'Kuendigung.pdf').catch(toast.error)}
            >
              PDF
            </Button>
          )}
          <Button
            icon={<Copy className="size-4" />}
            onClick={() => {
              copyText(text).then(() => toast.ok('Kopiert')).catch(toast.error)
            }}
          >
            Kopieren
          </Button>
        </>
      }
    >
      {letter?.missing_sender && (
        <p className="mb-3 rounded-lg bg-warn/10 px-3 py-2 text-sm text-warn">
          Tipp: Trag unter <Link to="/settings" className="underline">Einstellungen → Mein Konto</Link> deinen Namen und deine Anschrift ein, dann steht beides automatisch im Schreiben.
        </p>
      )}
      <Textarea rows={20} value={text} onChange={(e) => setText(e.target.value)} className="font-mono text-xs" />
      <p className="mt-2 text-xs text-muted">Am sichersten per Einschreiben, Fax oder über den Kündigungsbutton auf der Website des Anbieters. Bewahre den Nachweis auf – am besten gleich hier als Dokument.</p>
    </Modal>
  )
}

export function DocPicker({ open, spaceId, onClose, onPick }: { open: boolean; spaceId: string; onClose: () => void; onPick: (d: { id: string; title: string; has_thumb: boolean; doc_date: string | null }) => void }) {
  const [q, setQ] = useState('')
  const [items, setItems] = useState<DocRow[]>([])
  useEffect(() => {
    if (!open) return
    const t = setTimeout(() => {
      api<{ items: DocRow[] }>(`/documents?space=${spaceId}&per_page=20${q ? `&q=${encodeURIComponent(q)}` : ''}`)
        .then((r) => setItems(r.items))
        .catch(() => {})
    }, 200)
    return () => clearTimeout(t)
  }, [open, q, spaceId])
  return (
    <Modal open={open} onClose={onClose} title="Dokument verknüpfen">
      <div className="relative mb-3">
        <Search className="pointer-events-none absolute left-3 top-1/2 size-4 -translate-y-1/2 text-muted" />
        <Input autoFocus value={q} onChange={(e) => setQ(e.target.value)} placeholder="Suchen …" className="pl-9" />
      </div>
      <div className="divide-y divide-line">
        {items.map((d) => (
          <button key={d.id} type="button" onClick={() => onPick(d)} className="flex w-full items-center gap-3 py-2 text-left hover:text-accent">
            <DocThumb id={d.id} hasThumb={d.has_thumb} mime={d.mime} className="h-12 w-9 shrink-0" />
            <span className="min-w-0 flex-1 truncate text-sm">
              {d.title}
              <span className="block text-xs text-muted">{[fmtDate(d.doc_date), d.correspondent].filter(Boolean).join(' · ')}</span>
            </span>
          </button>
        ))}
        {items.length === 0 && <p className="py-6 text-center text-sm text-muted">Keine Dokumente gefunden</p>}
      </div>
    </Modal>
  )
}
