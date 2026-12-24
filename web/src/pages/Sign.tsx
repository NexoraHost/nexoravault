import { lazy, Suspense, useCallback, useEffect, useState, type ReactNode } from 'react'
import { CheckCircle2, Download, ExternalLink, FileSignature, Mail, ShieldCheck, TriangleAlert } from 'lucide-react'
import { api } from '../api'
import type { PdfCheck } from '../components/PdfView'
import SignaturePad, { type Strokes } from '../components/SignaturePad'
import { Button, Field, friendlyError, Input, Loading, Textarea } from '../ui'
const PdfView = lazy(() => import('../components/PdfView'))

type Opened = { sender: string; name: string; verify: 'email' | 'code'; email: string; expires_at: string; status: string; signed: boolean }
type Details = {
  title: string
  message: string
  sender: string
  status: string
  pages: number
  sha256: string
  me: { id: string; name: string; status: 'open' | 'signed' | 'declined' }
  signers: { name: string; status: string; me: boolean }[]
  consent: string
  width: number
  height: number
}

function Frame({ children, wide }: { children: ReactNode; wide?: boolean }) {
  return (
    <div className="min-h-dvh">
      <header className="nv-safe-top border-b border-line bg-surface">
        <div className="mx-auto flex max-w-3xl items-center gap-2.5 px-4 py-3">
          <img src="/icon.svg" alt="" className="size-7" />
          <span className="font-semibold">Digital unterschreiben</span>
        </div>
      </header>
      <main className={`mx-auto px-4 py-6 ${wide ? 'max-w-3xl' : 'max-w-md'}`}>{children}</main>
      <p className="nv-safe-bottom px-4 pb-6 text-center text-xs text-muted">Bereitgestellt mit NexoraVault. Zum Nachweis werden Zeitpunkt, IP-Adresse und Gerät gespeichert.</p>
    </div>
  )
}

function Note({ icon, title, children }: { icon: ReactNode; title: string; children?: ReactNode }) {
  return (
    <Frame>
      <div className="rounded-2xl border border-line bg-surface p-6 text-center">
        <div className="mx-auto mb-4 w-fit">{icon}</div>
        <h1 className="text-xl font-semibold">{title}</h1>
        <div className="mt-2 text-sm text-muted">{children}</div>
      </div>
    </Frame>
  )
}

function ErrorText({ text }: { text: string }) {
  return text ? (
    <p role="alert" className="rounded-lg border border-bad/30 bg-bad/10 px-3 py-2.5 text-sm text-bad">
      {text}
    </p>
  ) : null
}

/** Seite für Empfänger ohne Konto: Link → Code → lesen → unterschreiben. */
export default function Sign() {
  // Der Link steckt hinter „#“ und geht damit nie an Server- oder Proxy-Protokolle
  const [token, setToken] = useState(() => location.hash.slice(1))
  const [opened, setOpened] = useState<Opened | null>(null)
  const [details, setDetails] = useState<Details | null>(null)
  const [fatal, setFatal] = useState('')

  useEffect(() => {
    const f = () => {
      setOpened(null)
      setDetails(null)
      setFatal('')
      setToken(location.hash.slice(1))
    }
    window.addEventListener('hashchange', f)
    return () => window.removeEventListener('hashchange', f)
  }, [])
  useEffect(() => {
    document.title = 'Digital unterschreiben'
    if (!token) return setFatal('Der Link ist unvollständig. Öffne ihn direkt aus der E-Mail.')
    api<Opened>('/sign/open', { body: { token } })
      .then(setOpened)
      .catch((e) => setFatal(friendlyError(e)))
  }, [token])
  const reload = useCallback(
    () =>
      api<Details>('/sign/details')
        .then(setDetails)
        .catch((e) => setFatal(friendlyError(e))),
    [],
  )

  if (fatal)
    return (
      <Note icon={<TriangleAlert className="size-10 text-warn" />} title="Das geht gerade nicht">
        {fatal}
      </Note>
    )
  if (!opened) return <Loading />
  if (!details) return <Confirm token={token} info={opened} onDone={reload} />
  return <Document d={details} reload={reload} />
}

/** Schritt 1: mit Code ausweisen */
function Confirm({ token, info, onDone }: { token: string; info: Opened; onDone: () => Promise<void> }) {
  const [sent, setSent] = useState(false)
  const [code, setCode] = useState('')
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const run = async (f: () => Promise<unknown>) => {
    setBusy(true)
    setError('')
    try {
      await f()
    } catch (e) {
      setError(friendlyError(e))
    } finally {
      setBusy(false)
    }
  }
  const send = () => run(() => api('/sign/code', { body: { token } }).then(() => (setCode(''), setSent(true))))
  const check = (e: React.FormEvent) => {
    e.preventDefault()
    run(() => api('/sign/verify', { body: { token, code } }).then(onDone))
  }
  const byMail = info.verify === 'email'
  return (
    <Frame>
      <div className="rounded-2xl border border-line bg-surface p-6">
        <FileSignature className="mb-4 size-9 text-accent" />
        <h1 className="text-xl font-semibold">Guten Tag {info.name}</h1>
        <p className="mt-2 text-sm text-muted">
          {info.signed ? (
            <>Du hast schon unterschrieben. Hier kommst du wieder an das Dokument von {info.sender}.</>
          ) : (
            <>
              <strong className="text-fg">{info.sender}</strong> bittet dich, ein Dokument zu unterschreiben.
            </>
          )}
        </p>
        <p className="mt-4 flex gap-2 text-sm text-muted">
          <ShieldCheck className="mt-0.5 size-4 shrink-0 text-ok" />
          {byMail ? <span>Zur Sicherheit schicken wir einen Code an {info.email}.</span> : <span>Gib den Zugangscode ein, den dir {info.sender} mitgeteilt hat (z. B. am Telefon oder per SMS).</span>}
        </p>
        <div className="mt-5 space-y-4">
          {byMail && !sent ? (
            <Button onClick={send} loading={busy} icon={<Mail className="size-4" />} className="min-h-12 w-full">
              Code senden
            </Button>
          ) : (
            <form onSubmit={check} className="space-y-4">
              <Field label={byMail ? 'Code aus der E-Mail' : 'Zugangscode'}>
                <Input
                  value={code}
                  onChange={(e) => setCode(e.target.value.replace(/\D/g, '').slice(0, byMail ? 6 : 8))}
                  inputMode="numeric"
                  autoComplete="one-time-code"
                  autoFocus
                  required
                  className="py-3 text-center font-mono text-2xl! tracking-[0.3em]"
                />
              </Field>
              <Button type="submit" loading={busy} disabled={code.length < (byMail ? 6 : 8)} className="min-h-12 w-full">
                Weiter
              </Button>
              {byMail && (
                <button type="button" onClick={send} className="min-h-11 w-full text-sm text-muted hover:text-fg">
                  Nichts angekommen? Neuen Code senden
                </button>
              )}
            </form>
          )}
          <ErrorText text={error} />
        </div>
      </div>
    </Frame>
  )
}

/** Kann nicht alles angezeigt werden, darf auch nicht unterschrieben werden. */
function Incomplete({ pages, sender, onRetry }: { pages: number[]; sender: string; onRetry: () => void }) {
  const known = pages.filter((n) => n > 0)
  return (
    <div role="alert" className="rounded-xl border border-bad/30 bg-bad/10 px-4 py-3 text-sm">
      <p className="flex gap-2 font-medium text-bad">
        <TriangleAlert className="mt-0.5 size-4 shrink-0" />
        {known.length === 0
          ? 'Ein Teil des Dokuments lässt sich hier nicht anzeigen.'
          : known.length === 1
            ? `Seite ${known[0]} lässt sich hier nicht vollständig anzeigen.`
            : `Die Seiten ${known.slice(0, 20).join(', ')}${known.length > 20 ? ' …' : ''} lassen sich hier nicht vollständig anzeigen.`}
      </p>
      <p className="mt-1.5 text-muted">
        Damit du nichts unterschreibst, was du nicht sehen konntest, ist das Unterschreiben gesperrt. Öffne die Datei, um sie ganz anzusehen, und bitte {sender}, dir das Dokument als neu erzeugtes PDF zu schicken.
      </p>
      <div className="mt-3 flex flex-wrap gap-2">
        <a href="/api/sign/file" target="_blank" rel="noreferrer" className="inline-flex min-h-11 items-center gap-2 rounded-lg border border-line bg-surface px-3.5 font-medium">
          <ExternalLink className="size-4" /> Datei öffnen
        </a>
        <Button variant="ghost" className="min-h-11" onClick={onRetry}>
          Noch einmal versuchen
        </Button>
      </div>
    </div>
  )
}

/** Schritt 2: lesen und unterschreiben */
function Document({ d, reload }: { d: Details; reload: () => Promise<void> }) {
  const [name, setName] = useState(d.me.name)
  const [strokes, setStrokes] = useState<Strokes>([])
  const [consent, setConsent] = useState(false)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const [declining, setDeclining] = useState(false)
  const [reason, setReason] = useState('')
  const [declined, setDeclined] = useState(false)
  // Unterschreiben erst, wenn jede Seite nachweislich vollständig angezeigt werden kann
  const [check, setCheck] = useState<PdfCheck | null>(null)
  const [attempt, setAttempt] = useState(0)
  const onCheck = useCallback((c: PdfCheck) => setCheck(c.state === 'ok' && c.pages !== d.pages ? { state: 'bad', pages: [0] } : c), [d.pages])
  const incomplete = check?.state === 'bad' && (
    <Incomplete
      pages={check.pages}
      sender={d.sender}
      onRetry={() => {
        setCheck(null)
        setAttempt((n) => n + 1)
        window.scrollTo(0, 0)
      }}
    />
  )

  // Nach der eigenen Unterschrift: nachsehen, ob alle fertig sind
  const waiting = d.me.status === 'signed' && d.status !== 'done'
  useEffect(() => {
    if (!waiting) return
    const t = setInterval(reload, 5000)
    return () => clearInterval(t)
  }, [waiting, reload])

  const run = async (path: string, body: unknown, then: () => unknown) => {
    setBusy(true)
    setError('')
    try {
      await api(path, { body })
      await then()
      window.scrollTo(0, 0)
    } catch (e) {
      setError(friendlyError(e))
    } finally {
      setBusy(false)
    }
  }

  if (declined)
    return (
      <Note icon={<CheckCircle2 className="size-10 text-muted" />} title="Du hast abgelehnt">
        {d.sender} wurde informiert. Du kannst diese Seite schließen.
      </Note>
    )
  if (d.status === 'done')
    return (
      <Note icon={<CheckCircle2 className="size-10 text-ok" />} title="Fertig unterschrieben">
        <p>Alle haben „{d.title}“ unterschrieben. Lade dir dein Exemplar herunter und bewahre es auf.</p>
        <a href="/api/sign/file" className="mt-5 inline-flex min-h-12 w-full items-center justify-center gap-2 rounded-lg bg-accent px-4 text-sm font-medium text-on-accent">
          <Download className="size-4" /> Unterschriebenes PDF herunterladen
        </a>
      </Note>
    )
  if (d.me.status === 'signed') {
    const open = d.signers.filter((s) => s.status === 'open').length
    return (
      <Note icon={<CheckCircle2 className="size-10 text-ok" />} title="Danke, deine Unterschrift ist da">
        {open > 0 ? (
          <>Es {open === 1 ? 'fehlt noch 1 Person' : `fehlen noch ${open} Personen`}. Danach kannst du das fertige Dokument über denselben Link herunterladen.</>
        ) : (
          <>Das fertige Dokument wird gerade erstellt …</>
        )}
      </Note>
    )
  }
  return (
    <Frame wide>
      <h1 className="text-xl font-semibold break-words">{d.title}</h1>
      <p className="mt-1 text-sm text-muted">
        Von {d.sender} · {d.pages} {d.pages === 1 ? 'Seite' : 'Seiten'}
      </p>
      {d.message && <p className="mt-4 whitespace-pre-wrap rounded-xl border border-line bg-surface px-4 py-3 text-sm">{d.message}</p>}
      {incomplete && <div className="mt-5">{incomplete}</div>}
      <div className="mt-5">
        <Suspense fallback={<Loading />}>
          <PdfView key={attempt} url="/api/sign/file" onCheck={onCheck} />
        </Suspense>
      </div>
      <p className="text-center text-xs text-muted">
        Anzeige unklar?{' '}
        <a href="/api/sign/file" target="_blank" rel="noreferrer" className="underline hover:text-fg">
          Datei öffnen
        </a>
      </p>

      <section className="mt-8 rounded-2xl border border-line bg-surface p-5">
        <h2 className="text-lg font-semibold">Unterschreiben</h2>
        <form
          className="mt-4 space-y-5"
          onSubmit={(e) => {
            e.preventDefault()
            if (check?.state !== 'ok') return
            run('/sign/submit', { signer: d.me.id, name, strokes, consent, sha256: d.sha256 }, reload)
          }}
        >
          <Field label="Dein voller Name">
            <Input value={name} onChange={(e) => setName(e.target.value)} autoComplete="name" required maxLength={100} className="py-3" />
          </Field>
          <div>
            <p className="mb-1.5 text-sm font-medium">Deine Unterschrift</p>
            <SignaturePad width={d.width} height={d.height} value={strokes} onChange={setStrokes} />
          </div>
          <label className="flex items-start gap-3 text-sm">
            <input type="checkbox" checked={consent} onChange={(e) => setConsent(e.target.checked)} className="mt-0.5 size-5 shrink-0 accent-[var(--color-accent)]" />
            {d.consent}
          </label>
          <ErrorText text={error} />
          {incomplete}
          {check?.state !== 'ok' && !incomplete && (
            <p className="text-center text-sm text-muted">Dokument wird vollständig geladen{check?.state === 'checking' ? ` – Seite ${check.page} von ${check.pages}` : ''} …</p>
          )}
          <Button type="submit" loading={busy} disabled={check?.state !== 'ok' || !consent || !strokes.length || name.trim().length < 2} icon={<FileSignature className="size-4" />} className="min-h-12 w-full text-base">
            Verbindlich unterschreiben
          </Button>
        </form>
        {declining ? (
          <div className="mt-5 space-y-3 border-t border-line pt-5">
            <Field label="Warum? (freiwillig, sieht der Absender)">
              <Textarea rows={3} maxLength={500} value={reason} onChange={(e) => setReason(e.target.value)} />
            </Field>
            <div className="flex gap-2">
              <Button variant="danger" loading={busy} className="min-h-11" onClick={() => run('/sign/decline', { signer: d.me.id, reason }, () => setDeclined(true))}>
                Endgültig ablehnen
              </Button>
              <Button variant="ghost" className="min-h-11" onClick={() => setDeclining(false)}>
                Zurück
              </Button>
            </div>
          </div>
        ) : (
          <button type="button" onClick={() => setDeclining(true)} className="mt-3 min-h-11 w-full text-sm text-muted hover:text-fg">
            Ich möchte nicht unterschreiben
          </button>
        )}
      </section>
    </Frame>
  )
}
