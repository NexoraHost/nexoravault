import { useEffect, useRef, useState } from 'react'
import { Link, useNavigate, useParams } from 'react-router'
import { Eye, FileText, Files, Pencil, Plus, Search, Send, Trash2, Upload } from 'lucide-react'
import { api, postBuffer, spaceLabel, type SignTemplate } from '../api'
import { useApp } from '../app'
import ContractTabs from '../components/ContractTabs'
import PdfView from '../components/PdfView'
import SignDialog, { type SignTarget } from '../components/SignDialog'
import SignOff from '../components/SignOff'
import { draftKeyOf } from '../drafts'
import { useFeatures } from '../features'
import { Badge, Button, Card, confirmAction, Empty, Field, Input, Loading, Modal, PageHeader, Select, Textarea, useToast } from '../ui'

const DAYS = [3, 7, 14, 30, 60, 90]

/** Feste Verträge: einmal anlegen, immer wieder verschicken */
export default function Templates() {
  const { space, spaces } = useApp()
  const feats = useFeatures()
  const toast = useToast()
  const nav = useNavigate()
  const [list, setList] = useState<SignTemplate[] | null>(null)
  const [q, setQ] = useState('')
  const [send, setSend] = useState<SignTarget | null>(null)
  const [view, setView] = useState<SignTemplate | null>(null)
  const on = feats?.features.sign

  const load = () =>
    api<SignTemplate[]>(`/sign-templates?${new URLSearchParams({ q: q.trim(), space: space ?? '' })}`)
      .then(setList)
      .catch((e) => (toast.error(e), setList((l) => l ?? [])))
  useEffect(() => {
    if (!on) return
    const t = setTimeout(load, q ? 200 : 0)
    return () => clearTimeout(t)
  }, [on, q, space]) // eslint-disable-line react-hooks/exhaustive-deps

  if (!feats) return <Loading />
  if (!on) return <SignOff />
  if (!list) return <Loading />
  const remove = async (t: SignTemplate) => {
    if (!confirmAction(`Vorlage „${t.title}“ löschen? Schon verschickte und unterschriebene Verträge bleiben.`)) return
    try {
      await api(`/sign-templates/${t.id}`, { method: 'DELETE' })
      toast.ok('Vorlage gelöscht')
    } catch (e) {
      toast.error(e)
    }
    load()
  }
  const add = spaces.some((s) => s.role !== 'viewer') && (
    <Link to="/contracts/templates/new">
      <Button icon={<Plus className="size-4" />}>Vorlage anlegen</Button>
    </Link>
  )
  return (
    <>
      <PageHeader title="Vorlagen" subtitle="Feste Verträge, die du immer wieder verschickst" actions={add} />
      <ContractTabs />
      {(list.length > 0 || q) && (
        <div className="relative mb-4">
          <Search className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted" />
          <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Vorlagen durchsuchen …" aria-label="Vorlagen durchsuchen" className="pl-9" />
        </div>
      )}
      <Card className="divide-y divide-line overflow-hidden">
        {list.length === 0 &&
          (q ? (
            <p className="px-5 py-8 text-center text-sm text-muted">Nichts gefunden für „{q}“</p>
          ) : (
            <Empty icon={<Files className="size-5" />} title="Noch keine Vorlagen" text="Schreibe einen Vertrag mit Feldern wie Name oder Preis – oder lade ein fertiges PDF hoch. Danach verschickst du ihn mit wenigen Klicks an jeden neuen Kunden." action={add} />
          ))}
        {list.map((t) => (
          <div key={t.id} className="flex flex-col gap-3 px-4 py-3.5 sm:flex-row sm:items-center sm:px-5">
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-2">
                <span className="font-medium break-words">{t.title}</span>
                <Badge>{t.kind === 'pdf' ? 'PDF' : 'Text'}</Badge>
              </div>
              <div className="mt-0.5 text-sm text-muted">
                {[t.sent ? `${t.sent}-mal verschickt` : 'noch nie verschickt', t.fields.length > 0 && `zum Ausfüllen: ${t.fields.join(', ')}`, !space && spaces.length > 1 && spaces.find((s) => s.id === t.space_id)?.name].filter(Boolean).join(' · ')}
              </div>
            </div>
            <div className="flex flex-wrap items-center gap-1.5">
              <Button icon={<Send className="size-4" />} onClick={() => setSend({ id: t.id, title: t.title, template: t })}>
                Verschicken
              </Button>
              <Button variant="ghost" className="px-2.5" icon={<Eye className="size-4" />} onClick={() => setView(t)} aria-label={`${t.title} ansehen`} title="Ansehen" />
              <Button variant="ghost" className="px-2.5" icon={<Pencil className="size-4" />} onClick={() => nav(`/contracts/templates/${t.id}`)} aria-label={`${t.title} bearbeiten`} title="Bearbeiten" />
              <Button variant="ghost" className="px-2.5" icon={<Trash2 className="size-4" />} onClick={() => remove(t)} aria-label={`${t.title} löschen`} title="Löschen" />
            </div>
          </div>
        ))}
      </Card>
      <SignDialog doc={send} onClose={() => setSend(null)} onSent={(id) => nav(`/contracts/signatures?id=${id}`)} />
      <Modal open={!!view} onClose={() => setView(null)} wide title={view?.title ?? ''}>
        {view && <TemplatePreview kind={view.kind} id={view.id} title={view.title} body={view.body} />}
      </Modal>
    </>
  )
}

/** Vertrag so zeigen, wie ihn der Empfänger sieht. Leere Felder stehen in eckigen Klammern. */
export function TemplatePreview({ kind, id, title, body, values, people }: { kind: 'text' | 'pdf'; id?: string; title: string; body: string; values?: Record<string, string>; people?: { name: string; email: string }[] }) {
  const toast = useToast()
  const [data, setData] = useState<ArrayBuffer | null>(null)
  const [failed, setFailed] = useState(false)
  useEffect(() => {
    if (kind === 'text')
      postBuffer('/sign-templates/preview', { title, body, values: values ?? {}, people: people ?? [] })
        .then(setData)
        .catch((e) => (toast.error(e), setFailed(true)))
  }, []) // eslint-disable-line react-hooks/exhaustive-deps
  if (kind === 'pdf') return <PdfView url={`/api/sign-templates/${id}/file`} />
  if (failed) return <p className="py-6 text-center text-sm text-muted">Die Vorschau konnte nicht erstellt werden.</p>
  return data ? <PdfView url={data} /> : <Loading />
}

const EXAMPLE = `Vertrag zwischen {{Absender}} (Anbieter) und
{{Name}}, {{Anschrift}} (Kunde).

§ 1 Leistung
Der Anbieter stellt dem Kunden folgenden Server bereit: {{Server}}.

§ 2 Preis und Zahlung
Der Preis beträgt {{Preis im Monat}} € im Monat und ist jeweils im Voraus zu zahlen.

§ 3 Laufzeit und Kündigung
- Beginn: {{Beginn}}
- Mindestlaufzeit: {{Mindestlaufzeit}}
- Kündigungsfrist: {{Kündigungsfrist}}

§ 4 Weitere Vereinbarungen
…

Datum: {{Datum}}`

/** Vorlage anlegen oder bearbeiten – eigene Seite, damit kein Text durch einen Klick daneben verschwindet */
export function TemplateEdit() {
  const { id } = useParams()
  const { me, spaces, targetSpace } = useApp()
  const feats = useFeatures()
  const toast = useToast()
  const nav = useNavigate()
  const writable = spaces.filter((s) => s.role !== 'viewer')
  const [kind, setKind] = useState<'text' | 'pdf'>('text')
  const [form, setForm] = useState({ space_id: '', title: '', body: '', message: '', days: 14 })
  const [saved, setSaved] = useState(JSON.stringify(form))
  const [file, setFile] = useState<File | null>(null)
  const [ready, setReady] = useState(!id)
  const [busy, setBusy] = useState(false)
  const [preview, setPreview] = useState(false)
  const text = useRef<HTMLTextAreaElement>(null)
  const pick = useRef<HTMLInputElement>(null)
  const set = (p: Partial<typeof form>) => setForm((f) => ({ ...f, ...p }))
  // Am Handy ist „Zurück“ schnell getippt: Angefangenes bleibt in diesem Tab erhalten
  const draftKey = draftKeyOf(me.id, id)
  const restore = (base: typeof form) => {
    try {
      const d = JSON.parse(sessionStorage.getItem(draftKey) ?? 'null') as typeof form | null
      if (d && JSON.stringify(d) !== JSON.stringify(base)) {
        toast.ok('Angefangener Text wiederhergestellt')
        return { ...base, ...d }
      }
    } catch {
      /* kein Speicher → ohne Entwurf */
    }
    return base
  }
  const forget = () => {
    try {
      sessionStorage.removeItem(draftKey)
    } catch {
      /* egal */
    }
  }
  const dirty = ready && (JSON.stringify(form) !== saved || !!file)

  useEffect(() => {
    if (!id) return setForm(restore)
    api<SignTemplate[]>('/sign-templates')
      .then((l) => {
        const t = l.find((x) => x.id === id)
        if (!t) return nav('/contracts/templates', { replace: true })
        const f = { space_id: t.space_id, title: t.title, body: t.body, message: t.message, days: t.days }
        setKind(t.kind)
        setForm(restore(f))
        setSaved(JSON.stringify(f))
        setReady(true)
      })
      .catch((e) => (toast.error(e), nav('/contracts/templates', { replace: true })))
  }, [id]) // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (!ready || JSON.stringify(form) === saved) return
    try {
      sessionStorage.setItem(draftKey, JSON.stringify(form))
    } catch {
      /* egal */
    }
  }, [form, ready]) // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (!dirty) return
    const warn = (e: BeforeUnloadEvent) => e.preventDefault()
    window.addEventListener('beforeunload', warn)
    return () => window.removeEventListener('beforeunload', warn)
  }, [dirty])

  if (!feats || !ready) return <Loading />
  if (!feats.features.sign) return <SignOff />

  const insert = (snippet: string) => {
    const el = text.current
    const [from, to] = el ? [el.selectionStart, el.selectionEnd] : [form.body.length, form.body.length]
    set({ body: form.body.slice(0, from) + snippet + form.body.slice(to) })
    requestAnimationFrame(() => {
      el?.focus()
      el?.setSelectionRange(from + snippet.length, from + snippet.length)
    })
  }
  const own = () => {
    const name = window.prompt('Wie heißt das Feld? Zum Beispiel: Preis, Kundennummer, Anschrift')?.replace(/[{}\n]/g, '').trim().slice(0, 60)
    if (name) insert(`{{${name}}}`)
  }
  const space_id = form.space_id || targetSpace?.id || ''
  const submit = async (e: React.FormEvent) => {
    e.preventDefault()
    if (!id && kind === 'pdf' && !file) return toast.error('Bitte ein PDF wählen')
    setBusy(true)
    try {
      if (id) await api(`/sign-templates/${id}`, { method: 'PUT', body: form })
      else if (kind === 'text') await api('/sign-templates', { body: { ...form, space_id } })
      else {
        // Die Datei zuletzt: Der Server prüft vorher alles andere
        const data = new FormData()
        data.append('space_id', space_id)
        data.append('title', form.title)
        data.append('message', form.message)
        data.append('days', String(form.days))
        data.append('file', file!)
        await api('/sign-templates/pdf', { form: data })
      }
      forget()
      toast.ok('Vorlage gespeichert')
      nav('/contracts/templates')
    } catch (err) {
      toast.error(err)
    } finally {
      setBusy(false)
    }
  }
  return (
    <>
      <PageHeader title={id ? 'Vorlage bearbeiten' : 'Vorlage anlegen'} subtitle={id ? 'Schon verschickte Verträge ändern sich dadurch nicht' : undefined} />
      <form onSubmit={submit} className="max-w-3xl space-y-5">
        {!id && (
          <div className="grid gap-3 sm:grid-cols-2">
            {(
              [
                ['text', FileText, 'Text schreiben', 'Mit Feldern wie Name oder Preis, die du beim Verschicken ausfüllst.'],
                ['pdf', Upload, 'PDF hochladen', 'Dein fertiger Vertrag, für alle genau gleich.'],
              ] as const
            ).map(([k, Icon, label, hint]) => (
              <button key={k} type="button" onClick={() => setKind(k)} aria-pressed={kind === k} className={`flex items-start gap-3 rounded-xl border p-4 text-left ${kind === k ? 'border-accent bg-accent/5' : 'border-line hover:bg-surface-2/50'}`}>
                <Icon className="mt-0.5 size-5 shrink-0 text-accent" />
                <span>
                  <span className="block text-sm font-medium">{label}</span>
                  <span className="mt-0.5 block text-xs text-muted">{hint}</span>
                </span>
              </button>
            ))}
          </div>
        )}
        <Field label="Name des Vertrags" hint="Steht beim Text als Überschrift im Vertrag und in den E-Mails.">
          <Input value={form.title} onChange={(e) => set({ title: e.target.value })} required minLength={2} maxLength={120} placeholder="z. B. Serververtrag" />
        </Field>
        {!id && (writable.length > 1 || !space_id || writable.some((s) => s.invited)) && (
          <Field label="Bereich">
            <Select value={space_id} onChange={(e) => set({ space_id: e.target.value })} required>
              {!space_id && (
                <option value="" disabled>
                  Bitte wählen
                </option>
              )}
              {writable.map((s) => (
                <option key={s.id} value={s.id}>
                  {spaceLabel(s)}
                </option>
              ))}
            </Select>
          </Field>
        )}
        {kind === 'text' ? (
          <div>
            <label htmlFor="tpl-body" className="mb-1.5 block text-sm font-medium">
              Vertragstext
            </label>
            <div className="mb-2 flex flex-wrap items-center gap-1.5 text-xs">
              <span className="text-muted">Feld einfügen:</span>
              {['Name', 'E-Mail', 'Datum', 'Absender'].map((f) => (
                <button key={f} type="button" onClick={() => insert(`{{${f}}}`)} className="rounded-md border border-line px-2 py-1 hover:bg-surface-2">
                  {f}
                </button>
              ))}
              <button type="button" onClick={own} className="rounded-md border border-accent/50 bg-accent/10 px-2 py-1 font-medium hover:bg-accent/20">
                + Eigenes Feld
              </button>
            </div>
            <Textarea id="tpl-body" ref={text} rows={18} value={form.body} onChange={(e) => set({ body: e.target.value })} required maxLength={100000} className="leading-relaxed" placeholder="Vertragstext hier schreiben oder einfügen …" />
            {!form.body && (
              <button type="button" onClick={() => set({ body: EXAMPLE, title: form.title || 'Serververtrag' })} className="mt-1.5 text-xs text-accent hover:underline">
                Mit einem Gerüst beginnen
              </button>
            )}
            <p className="mt-1.5 text-xs text-muted">
              Name, E-Mail, Datum und Absender füllen sich von selbst aus. Alle anderen Felder fragt NexoraVault beim Verschicken ab. Bei mehreren Personen: {'{{Name 2}}'}. Zeilen mit „§“ oder „#“ am Anfang werden zur Überschrift, mit „-“ zur Aufzählung. Platz für Unterschriften brauchst du nicht – die kommen auf ein eigenes Blatt am Ende.
            </p>
            {form.body.startsWith('Vertrag zwischen {{Absender}}') && <p className="mt-1.5 text-xs text-muted">Das Gerüst zeigt nur den Aufbau und ist kein geprüfter Vertrag. Lass deinen Text am besten einmal rechtlich prüfen.</p>}
          </div>
        ) : id ? (
          <p className="text-sm text-muted">Das PDF selbst bleibt, wie es ist. Für eine neue Fassung legst du eine neue Vorlage an und löschst diese.</p>
        ) : (
          <div>
            <input
              ref={pick}
              type="file"
              hidden
              accept="application/pdf"
              onChange={(e) => {
                const f = e.target.files?.[0]
                e.target.value = ''
                if (!f) return
                setFile(f)
                if (!form.title) set({ title: f.name.replace(/\.pdf$/i, '').slice(0, 120) })
              }}
            />
            <Button type="button" variant="secondary" icon={<Upload className="size-4" />} onClick={() => pick.current?.click()}>
              {file ? 'Anderes PDF wählen' : 'PDF wählen'}
            </Button>
            {file && <span className="ml-3 text-sm break-all">{file.name}</span>}
            <p className="mt-1.5 text-xs text-muted">Höchstens 20 MB. Word-Dateien vorher als PDF speichern.</p>
          </div>
        )}
        <div className="grid gap-3 sm:grid-cols-[1fr_140px]">
          <Field label="Nachricht an den Empfänger (freiwillig)" hint="Vorschlag beim Verschicken, dort noch änderbar.">
            <Textarea rows={2} maxLength={2000} value={form.message} onChange={(e) => set({ message: e.target.value })} />
          </Field>
          <Field label="Gültig für">
            <Select value={form.days} onChange={(e) => set({ days: Number(e.target.value) })}>
              {DAYS.map((n) => (
                <option key={n} value={n}>
                  {n} Tage
                </option>
              ))}
            </Select>
          </Field>
        </div>
        <div className="flex flex-wrap gap-2">
          <Button type="submit" loading={busy}>
            Speichern
          </Button>
          {(kind === 'text' ? form.body.trim() : id) && (
            <Button type="button" variant="secondary" icon={<Eye className="size-4" />} onClick={() => setPreview(true)}>
              Vorschau
            </Button>
          )}
          <Button type="button" variant="ghost" onClick={() => (!dirty || confirmAction('Änderungen verwerfen?')) && (forget(), nav('/contracts/templates'))}>
            Abbrechen
          </Button>
        </div>
      </form>
      <Modal open={preview} onClose={() => setPreview(false)} wide title="Vorschau">
        <TemplatePreview kind={kind} id={id} title={form.title} body={form.body} />
      </Modal>
    </>
  )
}
