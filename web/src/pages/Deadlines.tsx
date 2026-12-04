import { useEffect, useMemo, useState } from 'react'
import { Link, useNavigate, useParams } from 'react-router'
import { CalendarCheck2, CalendarClock, CalendarPlus, Check, FileText, Handshake, Plus } from 'lucide-react'
import { api, type Contract, type Deadline } from '../api'
import { useApp } from '../app'
import { daysUntil, DEADLINE_KINDS, fmtDate, relDays } from '../format'
import { Badge, Button, Card, confirmAction, cx, Empty, Field, Input, Loading, Modal, PageHeader, Select, Textarea, useToast } from '../ui'
import { DateTile } from './Overview'

interface Item {
  key: string
  kind: 'deadline' | 'contract'
  id: string
  title: string
  date: string
  detail?: string
  done?: boolean
  deadline?: Deadline
}

export default function Deadlines() {
  const { id } = useParams()
  const nav = useNavigate()
  const { space, revision, targetSpace, bump } = useApp()
  const [deadlines, setDeadlines] = useState<Deadline[] | null>(null)
  const [contracts, setContracts] = useState<Contract[]>([])
  const [showDone, setShowDone] = useState(false)
  const [edit, setEdit] = useState<Partial<Deadline> | null>(null)
  const toast = useToast()

  const load = () => {
    const qs = space ? `space=${space}` : ''
    Promise.all([api<Deadline[]>(`/deadlines?${qs}&done=true`), api<Contract[]>(`/contracts?${qs}`)])
      .then(([d, c]) => {
        setDeadlines(d)
        setContracts(c)
      })
      .catch(toast.error)
  }
  useEffect(load, [space, revision]) // eslint-disable-line react-hooks/exhaustive-deps

  // Direktlink /deadlines/:id öffnet die Frist
  useEffect(() => {
    if (id && deadlines) {
      const d = deadlines.find((x) => x.id === id)
      if (d) setEdit(d)
    }
  }, [id, deadlines])

  const items = useMemo(() => {
    const out: Item[] = []
    for (const d of deadlines ?? []) out.push({ key: 'd' + d.id, kind: 'deadline', id: d.id, title: d.title, date: d.due_date, detail: d.document_title ?? DEADLINE_KINDS[d.kind], done: !!d.done_at, deadline: d })
    for (const c of contracts) {
      const s = c.status
      if (s.state !== 'active' || s.anytime) continue
      if (c.renewal_mode === 'none' && s.earliest_end) out.push({ key: 'c' + c.id, kind: 'contract', id: c.id, title: `Vertragsende: ${c.title}`, date: s.earliest_end, detail: c.provider })
      else if (s.cancel_by) out.push({ key: 'c' + c.id, kind: 'contract', id: c.id, title: `Kündigungsfrist: ${c.title}`, date: s.cancel_by, detail: `sonst Verlängerung · Ende bei Kündigung ${fmtDate(s.earliest_end)}` })
    }
    return out.sort((a, b) => a.date.localeCompare(b.date))
  }, [deadlines, contracts])

  if (!deadlines) return <Loading />
  const open = items.filter((i) => !i.done)
  const groups: [string, Item[]][] = [
    ['Überfällig', open.filter((i) => daysUntil(i.date) < 0)],
    ['Diese Woche', open.filter((i) => daysUntil(i.date) >= 0 && daysUntil(i.date) <= 7)],
    ['Nächste 30 Tage', open.filter((i) => daysUntil(i.date) > 7 && daysUntil(i.date) <= 30)],
    ['Später', open.filter((i) => daysUntil(i.date) > 30)],
  ]
  const done = items.filter((i) => i.done)

  const toggle = async (d: Deadline) => {
    try {
      await api(`/deadlines/${d.id}`, { method: 'PUT', body: { ...d, done: !d.done_at } })
      bump()
    } catch (e) {
      toast.error(e)
    }
  }

  return (
    <>
      <PageHeader
        title="Fristen"
        subtitle="Kündigungsfristen deiner Verträge und eigene Termine – Garantie, TÜV, Rechnungen, Ausweis …"
        actions={
          targetSpace && (
            <Button icon={<Plus className="size-4" />} onClick={() => setEdit({ space_id: targetSpace.id })}>
              Frist eintragen
            </Button>
          )
        }
      />
      <CalendarHint />
      {open.length === 0 && done.length === 0 ? (
        <Card>
          <Empty icon={<CalendarClock className="size-5" />} title="Keine Fristen" text="Trag Termine ein, an die du erinnert werden willst. Kündigungsfristen deiner Verträge erscheinen hier automatisch." />
        </Card>
      ) : (
        <div className="space-y-6">
          {groups
            .filter(([, list]) => list.length)
            .map(([title, list]) => (
              <section key={title}>
                <h2 className={cx('mb-2 text-sm font-semibold', title === 'Überfällig' ? 'text-bad' : 'text-muted')}>{title}</h2>
                <Card className="divide-y divide-line overflow-hidden">
                  {list.map((i) => (
                    <Row key={i.key} item={i} onToggle={toggle} onOpen={() => (i.deadline ? setEdit(i.deadline) : nav(`/contracts/${i.id}`))} />
                  ))}
                </Card>
              </section>
            ))}
          {done.length > 0 && (
            <div>
              <button onClick={() => setShowDone(!showDone)} className="text-sm text-muted hover:text-fg">
                {showDone ? 'Erledigte ausblenden' : `${done.length} erledigte anzeigen`}
              </button>
              {showDone && (
                <Card className="mt-3 divide-y divide-line overflow-hidden opacity-70">
                  {done.map((i) => (
                    <Row key={i.key} item={i} onToggle={toggle} onOpen={() => i.deadline && setEdit(i.deadline)} />
                  ))}
                </Card>
              )}
            </div>
          )}
        </div>
      )}
      <DeadlineModal
        open={!!edit}
        initial={edit ?? {}}
        onClose={() => {
          setEdit(null)
          if (id) nav('/deadlines', { replace: true })
        }}
        onSaved={() => {
          setEdit(null)
          if (id) nav('/deadlines', { replace: true })
          bump()
        }}
      />
    </>
  )
}

function Row({ item, onToggle, onOpen }: { item: Item; onToggle: (d: Deadline) => void; onOpen: () => void }) {
  const d = daysUntil(item.date)
  const calendar = useApp().me.has_calendar
  return (
    <div className="flex items-center gap-3 px-4 py-3 hover:bg-surface-2/40">
      {item.deadline ? (
        <button
          onClick={() => onToggle(item.deadline!)}
          className={cx('grid size-6 shrink-0 place-items-center rounded-full border-2 transition-colors', item.done ? 'border-ok bg-ok text-bg' : 'border-line hover:border-ok')}
          aria-label={item.done ? 'Als offen markieren' : 'Erledigt'}
        >
          {item.done && <Check className="size-3.5" strokeWidth={3} />}
        </button>
      ) : (
        <Handshake className="size-6 shrink-0 p-0.5 text-muted" />
      )}
      <button onClick={onOpen} className="flex min-w-0 flex-1 items-center gap-3 text-left">
        <DateTile date={item.date} urgent={!item.done && d <= 7} />
        <div className="min-w-0 flex-1">
          <div className={cx('truncate font-medium', item.done && 'line-through')}>{item.title}</div>
          {item.detail && <div className="truncate text-sm text-muted">{item.detail}</div>}
        </div>
        {calendar && !item.done && d >= 0 && (item.kind === 'contract' || item.deadline?.in_calendar) && (
          <span title="Steht im Kalender" className="hidden text-ok sm:block">
            <CalendarCheck2 className="size-4" />
          </span>
        )}
        {!item.done && <Badge tone={d < 0 ? 'bad' : d <= 7 ? 'warn' : 'neutral'}>{relDays(item.date)}</Badge>}
      </button>
    </div>
  )
}

function CalendarHint() {
  const { me } = useApp()
  if (me.has_calendar) return null
  return (
    <p className="mb-5 rounded-lg border border-line bg-surface px-4 py-3 text-sm text-muted">
      Alle Fristen auch im Handy-Kalender? <Link to="/settings" className="font-medium text-accent">Kalender-Abo einrichten</Link>
    </p>
  )
}

export function DeadlineModal({ open, initial, onClose, onSaved }: { open: boolean; initial: Partial<Deadline>; onClose: () => void; onSaved: () => void }) {
  const { spaces, me } = useApp()
  const toast = useToast()
  const [form, setForm] = useState({ space_id: '', title: '', kind: 'other' as Deadline['kind'], due_date: '', remind_days: 7, notes: '', document_id: null as string | null, done: false, in_calendar: true })
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    if (open)
      setForm({
        space_id: initial.space_id ?? spaces.find((s) => s.role !== 'viewer')?.id ?? '',
        title: initial.title ?? '',
        kind: initial.kind ?? 'other',
        due_date: initial.due_date ?? '',
        remind_days: initial.remind_days ?? 7,
        notes: initial.notes ?? '',
        document_id: initial.document_id ?? null,
        done: !!initial.done_at,
        in_calendar: initial.in_calendar ?? true,
      })
  }, [open]) // eslint-disable-line react-hooks/exhaustive-deps
  const isNew = !initial.id
  const save = async (e: React.FormEvent) => {
    e.preventDefault()
    setBusy(true)
    try {
      if (isNew) await api('/deadlines', { body: form })
      else await api(`/deadlines/${initial.id}`, { method: 'PUT', body: form })
      toast.ok(isNew ? 'Frist eingetragen' : 'Gespeichert')
      onSaved()
    } catch (err) {
      toast.error(err)
    } finally {
      setBusy(false)
    }
  }
  const remove = async () => {
    if (!confirmAction('Frist löschen?')) return
    try {
      await api(`/deadlines/${initial.id}`, { method: 'DELETE' })
      onSaved()
    } catch (err) {
      toast.error(err)
    }
  }
  const set = <K extends keyof typeof form>(k: K, v: (typeof form)[K]) => setForm((f) => ({ ...f, [k]: v }))
  const editable = spaces.filter((s) => s.role !== 'viewer')
  return (
    <Modal
      open={open}
      onClose={onClose}
      title={isNew ? 'Frist eintragen' : 'Frist bearbeiten'}
      footer={
        <>
          {!isNew && (
            <Button variant="danger" onClick={remove} className="mr-auto">
              Löschen
            </Button>
          )}
          <Button variant="secondary" onClick={onClose}>
            Abbrechen
          </Button>
          <Button type="submit" form="deadline-form" loading={busy}>
            Speichern
          </Button>
        </>
      }
    >
      <form id="deadline-form" onSubmit={save} className="space-y-4">
        <Field label="Was?">
          <Input value={form.title} onChange={(e) => set('title', e.target.value)} placeholder="z. B. Garantie Waschmaschine, TÜV, Rechnung bezahlen" required autoFocus />
        </Field>
        <div className="grid grid-cols-2 gap-3">
          <Field label="Fällig am">
            <Input type="date" value={form.due_date} onChange={(e) => set('due_date', e.target.value)} required />
          </Field>
          <Field label="Art">
            <Select value={form.kind} onChange={(e) => set('kind', e.target.value as Deadline['kind'])}>
              {Object.entries(DEADLINE_KINDS).map(([k, v]) => (
                <option key={k} value={k}>
                  {v}
                </option>
              ))}
            </Select>
          </Field>
        </div>
        <Field label="Erinnern" hint="Tage vorher per E-Mail (und im Kalender-Abo)">
          <Input type="number" min={0} max={365} value={form.remind_days} onChange={(e) => set('remind_days', Number(e.target.value))} />
        </Field>
        {editable.length > 1 && !form.document_id && (
          <Field label="Bereich">
            <Select value={form.space_id} onChange={(e) => set('space_id', e.target.value)}>
              {editable.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.name}
                </option>
              ))}
            </Select>
          </Field>
        )}
        <Field label="Notiz">
          <Textarea rows={2} value={form.notes} onChange={(e) => set('notes', e.target.value)} />
        </Field>
        {form.document_id && (
          <Link to={`/documents/${form.document_id}`} className="flex items-center gap-2 text-sm text-muted hover:text-fg" onClick={onClose}>
            <FileText className="size-4" /> {initial.document_title ?? 'Verknüpftes Dokument'}
          </Link>
        )}
        <div className="rounded-lg border border-line bg-surface-2/40 px-3.5 py-3 text-sm">
          <label className="flex items-center gap-2 font-medium">
            <input type="checkbox" checked={form.in_calendar} onChange={(e) => set('in_calendar', e.target.checked)} className="size-4 accent-[var(--color-accent)]" />
            Im Kalender eintragen
          </label>
          <p className="mt-1 pl-6 text-xs text-muted">
            {!form.in_calendar
              ? 'Die Frist erscheint nicht im Kalender-Abo.'
              : form.due_date && daysUntil(form.due_date) < 0
                ? 'Liegt in der Vergangenheit – im Kalender stehen nur kommende Fristen.'
                : me.has_calendar
                  ? 'Erscheint automatisch in deinem verbundenen Kalender (mit Erinnerung).'
                  : <>Noch kein Kalender verbunden – <Link to="/settings" className="text-accent" onClick={onClose}>jetzt verbinden</Link>{!isNew && ' oder unten einzeln eintragen'}.</>}
          </p>
          {!isNew && form.in_calendar && form.due_date && daysUntil(form.due_date) >= 0 && (
            <a href={`/api/deadlines/${initial.id}/ics`} className="mt-2 ml-6 inline-flex items-center gap-1.5 text-xs font-medium text-accent hover:underline">
              <CalendarPlus className="size-3.5" /> Einzeln in den Kalender (.ics)
            </a>
          )}
        </div>
        {!isNew && (
          <label className="flex items-center gap-2 text-sm">
            <input type="checkbox" checked={form.done} onChange={(e) => set('done', e.target.checked)} className="size-4 accent-[var(--color-accent)]" /> Erledigt
          </label>
        )}
      </form>
    </Modal>
  )
}
