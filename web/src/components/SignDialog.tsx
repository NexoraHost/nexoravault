import { lazy, Suspense, useEffect, useState } from 'react'
import { Eye, Plus, Send, X } from 'lucide-react'
import { api, type SignTemplate } from '../api'
import { useApp } from '../app'
import { Button, Field, Input, Loading, Modal, Select, Textarea, useToast } from '../ui'

type Person = { name: string; email: string; verify: 'email' | 'code' }

const TemplatePreview = lazy(() => import('../pages/Templates').then((m) => ({ default: m.TemplatePreview })))

/** Dokument oder Vorlage */
export type SignTarget = { id: string; title: string; template?: SignTemplate }

/** Dokument oder Vorlage zum Unterschreiben verschicken */
export default function SignDialog({ doc, onClose, onSent }: { doc: SignTarget | null; onClose: () => void; onSent: (id: string) => void }) {
  const { me, status } = useApp()
  const toast = useToast()
  const empty = (): Person => ({ name: '', email: '', verify: status.mail ? 'email' : 'code' })
  const [people, setPeople] = useState<Person[]>([empty()])
  const [message, setMessage] = useState('')
  const [days, setDays] = useState('14')
  const [values, setValues] = useState<Record<string, string>>({})
  const [preview, setPreview] = useState(false)
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    if (doc) {
      setPeople(Array.from({ length: doc.template?.people ?? 1 }, empty))
      setMessage(doc.template?.message ?? '')
      setDays(String(doc.template?.days ?? 14))
      setValues({})
      setPreview(false)
    }
  }, [doc?.id]) // eslint-disable-line react-hooks/exhaustive-deps
  const set = (i: number, p: Partial<Person>) => setPeople((l) => l.map((x, n) => (n === i ? { ...x, ...p } : x)))
  const myName = me.full_name || me.display_name || me.username
  const submit = async (e: React.FormEvent) => {
    e.preventDefault()
    if (!doc) return
    setBusy(true)
    try {
      const r = await api<{ id: string; problems: string[] }>('/signatures', { body: { ...(doc.template ? { template_id: doc.id, values } : { document_id: doc.id }), message, days: Number(days), signers: people } })
      if (r.problems.length) r.problems.forEach((p) => toast.error(p))
      else toast.ok('Bereit zum Unterschreiben')
      onSent(r.id)
    } catch (err) {
      toast.error(err)
    } finally {
      setBusy(false)
    }
  }
  const tpl = doc?.template
  if (tpl && preview)
    return (
      <Modal open onClose={() => setPreview(false)} wide title="So bekommt es der Empfänger" footer={<Button onClick={() => setPreview(false)}>Zurück</Button>}>
        <Suspense fallback={<Loading />}>
          <TemplatePreview kind={tpl.kind} id={tpl.id} title={tpl.title} body={tpl.body} values={values} people={people} />
        </Suspense>
      </Modal>
    )
  return (
    <Modal
      open={!!doc}
      onClose={onClose}
      wide
      title="Unterschreiben lassen"
      footer={
        <>
          <Button variant="secondary" onClick={onClose}>
            Abbrechen
          </Button>
          {tpl && (
            <Button variant="secondary" icon={<Eye className="size-4" />} onClick={() => setPreview(true)}>
              Vorschau
            </Button>
          )}
          <Button type="submit" form="sign-form" loading={busy} icon={<Send className="size-4" />}>
            Senden
          </Button>
        </>
      }
    >
      <form id="sign-form" onSubmit={submit} className="space-y-5">
        <p className="text-sm text-muted">
          Jede Person bekommt einen eigenen Link zu „{doc?.title}“ und unterschreibt direkt am Handy. Verschickt wird der jetzige Stand – spätere Änderungen betreffen ihn nicht.
        </p>
        <div className="space-y-3">
          {people.map((p, i) => (
            <div key={i} className="rounded-xl border border-line p-3.5">
              <div className="mb-2 flex items-center justify-between text-sm font-medium">
                Person {i + 1}
                {people.length > 1 && (
                  <button type="button" onClick={() => setPeople(people.filter((_, n) => n !== i))} className="p-1 text-muted hover:text-bad" aria-label={`Person ${i + 1} entfernen`}>
                    <X className="size-4" />
                  </button>
                )}
              </div>
              <div className="grid gap-3 sm:grid-cols-2">
                <Field label="Vor- und Nachname">
                  <Input value={p.name} onChange={(e) => set(i, { name: e.target.value })} required minLength={2} maxLength={100} />
                </Field>
                <Field label={p.verify === 'email' ? 'E-Mail' : 'E-Mail (freiwillig)'}>
                  <Input type="email" value={p.email} onChange={(e) => set(i, { email: e.target.value })} required={p.verify === 'email'} />
                </Field>
              </div>
              <Field
                label="Wie weist sich die Person aus?"
                className="mt-3"
                hint={
                  p.verify === 'email'
                    ? 'Beim Öffnen geht ein Einmalcode an die E-Mail-Adresse. Besserer Nachweis, weil du den Code selbst nicht kennst.'
                    : 'Du teilst der Person den Code getrennt mit, z. B. am Telefon. Schwächerer Nachweis, weil du den Code auch kennst.'
                }
              >
                <Select value={p.verify} onChange={(e) => set(i, { verify: e.target.value as Person['verify'] })}>
                  <option value="email" disabled={!status.mail}>
                    Einmalcode per E-Mail{status.mail ? ' (empfohlen)' : ' – erst E-Mail-Versand einrichten'}
                  </option>
                  <option value="code">Zugangscode, den du mitteilst</option>
                </Select>
              </Field>
            </div>
          ))}
          <div className="flex flex-wrap gap-2">
            <Button variant="secondary" icon={<Plus className="size-4" />} disabled={people.length >= 10} onClick={() => setPeople([...people, empty()])}>
              Weitere Person
            </Button>
            {me.email && status.mail && !people.some((p) => p.email.toLowerCase() === me.email.toLowerCase()) && (
              <Button variant="ghost" disabled={people.length >= 10} onClick={() => setPeople([...people.filter((p) => p.name || p.email), { name: myName, email: me.email, verify: 'email' }])}>
                Ich unterschreibe auch
              </Button>
            )}
          </div>
        </div>
        {tpl && tpl.fields.length > 0 && (
          <div className="rounded-xl border border-line p-3.5">
            <div className="mb-2 text-sm font-medium">Angaben im Vertrag</div>
            <div className="grid gap-3 sm:grid-cols-2">
              {tpl.fields.map((f) => (
                <Field key={f} label={f}>
                  <Textarea rows={Math.min(6, (values[f] ?? '').split('\n').length)} value={values[f] ?? ''} onChange={(e) => setValues({ ...values, [f]: e.target.value })} required maxLength={2000} />
                </Field>
              ))}
            </div>
          </div>
        )}
        <div className="grid gap-3 sm:grid-cols-[1fr_140px]">
          <Field label="Nachricht (freiwillig)">
            <Textarea rows={2} maxLength={2000} value={message} onChange={(e) => setMessage(e.target.value)} placeholder="z. B. Bitte bis Freitag unterschreiben." />
          </Field>
          <Field label="Gültig für">
            <Select value={days} onChange={(e) => setDays(e.target.value)}>
              {[3, 7, 14, 30, 60, 90].map((n) => (
                <option key={n} value={n}>
                  {n} Tage
                </option>
              ))}
            </Select>
          </Field>
        </div>
        <p className="rounded-lg border border-line bg-surface-2/50 px-3 py-2.5 text-xs text-muted">
          Das ist eine <strong>einfache elektronische Signatur</strong> mit Nachweisen. Sie passt für Verträge ohne vorgeschriebene Form, z. B. Server-, Hosting- oder Dienstleistungsverträge. Verlangt das Gesetz die Schriftform (z. B. Kündigung oder Befristung eines Arbeitsvertrags, Bürgschaft von Privatpersonen), reicht sie nicht.
        </p>
      </form>
    </Modal>
  )
}
