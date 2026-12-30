import { copyText } from '../clipboard'
import { useEffect, useRef, useState } from 'react'
import { Link, useNavigate, useSearchParams } from 'react-router'
import { Ban, ChevronDown, Copy, Download, FileSignature, FileText, Files, RefreshCw, Search, Send, Trash2, Upload } from 'lucide-react'
import { api } from '../api'
import { useApp } from '../app'
import ContractTabs from '../components/ContractTabs'
import SignDialog from '../components/SignDialog'
import SignOff from '../components/SignOff'
import { Snippet } from '../components/Snippet'
import { loadAddresses } from '../components/ShareDialog'
import { useFeatures } from '../features'
import { fmtDate, fmtDateTime } from '../format'
import { Badge, Button, Card, confirmAction, cx, Empty, Input, Loading, PageHeader, useToast } from '../ui'

type Signer = {
  id: string
  name: string
  email: string
  verify: 'email' | 'code'
  status: 'open' | 'signed' | 'declined'
  viewed_at: string | null
  signed_at: string | null
  signed_name: string
  decline_reason: string
  locked: boolean
  token: string | null
  access_code: string | null
  /** Der Server musste den Code erneuern – die Person kennt ihn noch nicht */
  code_renewed: boolean
  /** Wann das fertige Dokument zuletzt per E-Mail an die Person ging */
  copy_sent_at: string | null
}
type Req = {
  id: string
  space_id: string
  title: string
  status: 'open' | 'finishing' | 'done' | 'declined' | 'cancelled' | 'expired'
  created_at: string
  expires_at: string
  finished_at: string | null
  document_id: string | null
  result_document_id: string | null
  signers: Signer[]
  /** Fundstelle im Vertragstext (bei einer Suche) */
  snippet?: string
}
type Result = { total: number; items: Req[]; counts: { open: number; done: number; other: number } }

const STATE: Record<Req['status'], { text: string; tone: 'ok' | 'warn' | 'bad' | 'neutral' | 'accent' }> = {
  open: { text: 'wartet', tone: 'warn' },
  finishing: { text: 'wird fertiggestellt', tone: 'accent' },
  done: { text: 'unterschrieben', tone: 'ok' },
  declined: { text: 'abgelehnt', tone: 'bad' },
  cancelled: { text: 'zurückgezogen', tone: 'neutral' },
  expired: { text: 'abgelaufen', tone: 'neutral' },
}

const PAGE = 50

/** Eigener Bereich des Zusatzmoduls: verschicken, verfolgen, herunterladen */
export default function Signatures() {
  const { me, status, space, spaces, uploadFiles } = useApp()
  const nav = useNavigate()
  const feats = useFeatures()
  const toast = useToast()
  const [params, setParams] = useSearchParams()
  const [list, setList] = useState<Result | null>(null)
  const [q, setQ] = useState(params.get('q') ?? '')
  const [state, setState] = useState('')
  const [limit, setLimit] = useState(PAGE)
  const newest = useRef(0)
  const [open, setOpen] = useState<string | null>(params.get('id'))
  const [doc, setDoc] = useState<{ id: string; title: string } | null>(null)
  const [hint, setHint] = useState('')
  const file = useRef<HTMLInputElement>(null)

  const load = () => {
    const n = ++newest.current
    // Antworten können sich überholen: Nur die jüngste zählt
    return api<Result>(`/signatures?${new URLSearchParams({ q: q.trim(), state, space: space ?? '', per_page: String(limit) })}`)
      .then((r) => n === newest.current && setList(r))
      .catch((e) => (toast.error(e), setList((l) => l ?? { total: 0, items: [], counts: { open: 0, done: 0, other: 0 } })))
  }
  const latest = useRef(load)
  latest.current = load
  useEffect(() => {
    const t = setTimeout(() => latest.current(), 200)
    return () => clearTimeout(t)
  }, [q, state, space, limit])
  // Aus der Suche oben oder nach dem Verschicken hierher
  useEffect(() => {
    if (params.get('q') !== null) setQ(params.get('q')!)
    if (params.get('id')) setOpen(params.get('id'))
  }, [params])
  useEffect(() => {
    const t = setInterval(() => document.visibilityState === 'visible' && latest.current(), 20000)
    loadAddresses()
      .then((a) => setHint(a.public_hint))
      .catch(() => {})
    return () => clearInterval(t)
  }, [])

  const act = async (f: () => Promise<unknown>, ok: string) => {
    try {
      await f()
      toast.ok(ok)
    } catch (e) {
      toast.error(e)
    }
    load()
  }
  /** Fertiges Dokument an alle Beteiligten schicken; ohne Mailserver über das Teilen-Menü des Handys */
  const [sending, setSending] = useState('')
  const sendCopies = async (r: Req) => {
    const to = r.signers.filter((s) => s.email)
    setSending(r.id)
    try {
      if (!status.mail || !to.length) return await sharePdf(r)
      if (!confirmAction(`Unterschriebenes PDF „${r.title}“ per E-Mail schicken an:\n\n${to.map((s) => `${s.name} (${s.email})`).join('\n')}`)) return
      for (const s of to) await api(`/signatures/${r.id}/signers/${s.id}/copy`, { method: 'POST' })
      toast.ok(to.length === 1 ? `Verschickt an ${to[0].email}` : `An ${to.length} Personen verschickt`)
    } catch (e) {
      toast.error(e)
    } finally {
      setSending('')
      load()
    }
  }
  const sharePdf = async (r: Req) => {
    const why = status.mail ? 'Bei dieser Person ist keine E-Mail-Adresse eingetragen.' : 'Es ist noch kein E-Mail-Versand eingerichtet (Einstellungen → E-Mail-Versand).'
    const manual = `${why} Lade das PDF herunter und schick es selbst.`
    if (!navigator.canShare) return toast.error(manual)
    const res = await fetch(`/api/signatures/${r.id}/file`)
    if (!res.ok) return toast.error('Das PDF ließ sich nicht laden. Bitte versuche es noch einmal.')
    const pdf = new File([await res.blob()], `${r.title.replace(/[\\/:*?"<>|]/g, '-').slice(0, 120)} – unterschrieben.pdf`, { type: 'application/pdf' })
    if (!navigator.canShare({ files: [pdf] })) return toast.error(manual)
    // Abgebrochen ist kein Fehler; alles andere (z. B. vom Browser verboten) sagt, wie es anders geht
    await navigator.share({ files: [pdf], title: r.title }).catch((e: Error) => e.name !== 'AbortError' && toast.error(manual))
  }
  const pick = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const f = e.target.files?.[0]
    e.target.value = ''
    if (!f) return
    if (!f.name.toLowerCase().endsWith('.pdf')) return toast.error('Bitte ein PDF wählen. Word-Dateien vorher als PDF speichern.')
    const [id] = await uploadFiles([f])
    if (id) setDoc({ id, title: f.name.replace(/\.pdf$/i, '') })
  }

  if (!feats) return <Loading />
  if (!feats.features.sign) return <SignOff />
  if (!list) return <Loading />
  const { counts } = list
  const all = counts.open + counts.done + counts.other
  const button = (
    <>
      <Button variant="secondary" icon={<Files className="size-4" />} onClick={() => nav('/contracts/templates')}>
        Aus Vorlage
      </Button>
      <Button icon={<Upload className="size-4" />} onClick={() => file.current?.click()}>
        PDF verschicken
      </Button>
    </>
  )
  return (
    <>
      <input ref={file} type="file" hidden accept="application/pdf" onChange={pick} />
      <PageHeader title="Unterschriften" subtitle={all ? `${counts.open} offen · ${counts.done} unterschrieben` : undefined} actions={button} />
      <ContractTabs />
      {hint && (
        <p className="mb-4 rounded-xl border border-warn/40 bg-warn/10 px-4 py-3 text-sm">
          <strong>Kunden können die Links noch nicht öffnen.</strong> {hint}
        </p>
      )}
      {!status.mail && (
        <div className="mb-4 rounded-xl border border-warn/40 bg-warn/10 px-4 py-3 text-sm">
          <strong>Unterschriebene Verträge gehen noch nicht von allein raus.</strong> Es ist kein E-Mail-Versand eingerichtet. Bis dahin verschickst du Link, Zugangscode und fertiges PDF selbst. Danach bekommt jeder sein Exemplar automatisch, sobald alle unterschrieben haben.
          {me.is_admin ? (
            <Link to="/settings?tab=mail" className="mt-2 block font-medium text-accent">
              E-Mail-Versand einrichten →
            </Link>
          ) : (
            <span className="mt-2 block text-muted">Einrichten kann das nur ein Administrator.</span>
          )}
        </div>
      )}
      {all > 0 && (
        <div className="mb-4 space-y-3">
          <div className="relative">
            <Search className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted" />
            <Input value={q} onChange={(e) => (setQ(e.target.value), setLimit(PAGE))} placeholder="Suchen – Vertrag, Name, E-Mail, Text im Vertrag …" aria-label="Verschickte Verträge durchsuchen" className="pl-9" enterKeyHint="search" />
          </div>
          <div className="inline-flex max-w-full flex-wrap gap-1 rounded-lg border border-line p-1">
            {(
              [
                ['', 'Alle', all],
                ['open', 'Offen', counts.open],
                ['done', 'Unterschrieben', counts.done],
                ['other', 'Beendet', counts.other],
              ] as const
            ).map(([k, label, n]) => (
              <button key={k} onClick={() => (setState(k), setLimit(PAGE))} aria-pressed={state === k} title={k === 'other' ? 'Abgelehnt, zurückgezogen oder abgelaufen' : undefined} className={cx('rounded-md px-2.5 py-1.5 text-sm font-medium', state === k ? 'bg-surface-2 text-fg' : 'text-muted hover:text-fg')}>
                {label} <span className="text-xs font-normal text-muted tabular-nums">{n}</span>
              </button>
            ))}
          </div>
        </div>
      )}
      <Card className="divide-y divide-line overflow-hidden">
        {all > 0 && list.items.length === 0 && <p className="px-5 py-8 text-center text-sm text-muted">{q.trim() ? `Nichts gefunden für „${q.trim()}“` : 'Hier ist gerade nichts.'}</p>}
        {all === 0 && (
          <Empty icon={<FileSignature className="size-5" />} title="Noch nichts verschickt" text="Lade hier ein PDF hoch oder öffne ein Dokument und wähle „Senden → Unterschreiben lassen“. Verträge, die du öfter brauchst, legst du als Vorlage an." action={<div className="flex flex-wrap justify-center gap-2">{button}</div>} />
        )}
        {list.items.map((r) => {
          const signed = r.signers.filter((s) => s.status === 'signed').length
          const owner = spaces.find((s) => s.id === r.space_id)?.role === 'owner'
          return (
            <div key={r.id}>
              <button onClick={() => setOpen(open === r.id ? null : r.id)} aria-expanded={open === r.id} className="flex w-full items-center gap-3 px-4 py-3.5 text-left hover:bg-surface-2/50 sm:px-5">
                <div className="min-w-0 flex-1">
                  <div className="line-clamp-2 font-medium break-words">{r.title}</div>
                  <div className="text-sm text-muted">
                    {r.signers.map((s) => s.name).join(', ')} · {signed} von {r.signers.length} unterschrieben · {fmtDate(r.created_at)}
                  </div>
                  {r.snippet && (
                    <div className="mt-0.5 line-clamp-2 text-xs text-muted [&_mark]:rounded [&_mark]:bg-accent/25 [&_mark]:px-0.5 [&_mark]:text-fg">
                      <Snippet text={r.snippet} />
                    </div>
                  )}
                </div>
                <Badge tone={STATE[r.status].tone}>{STATE[r.status].text}</Badge>
                <ChevronDown className={cx('size-4 shrink-0 text-muted transition-transform', open === r.id && 'rotate-180')} />
              </button>
              {open === r.id && (
                <div className="space-y-4 border-t border-line bg-surface-2/30 px-4 py-4 sm:px-5">
                  {r.signers.map((s) => (
                    <Person
                      key={s.id}
                      s={s}
                      onResend={() => act(() => api(`/signatures/${r.id}/signers/${s.id}/resend`, { method: 'POST' }), s.email && status.mail ? 'Einladung noch einmal verschickt' : 'Neuer Zugangscode vergeben')}
                      mail={!!status.mail}
                      unsent={r.status === 'done' && !status.mail && !s.copy_sent_at}
                    />
                  ))}
                  {r.status === 'open' && <p className="text-xs text-muted">Gültig bis {fmtDateTime(r.expires_at)}</p>}
                  <div className="flex flex-wrap gap-2">
                    {r.status === 'done' && (
                      <a href={`/api/signatures/${r.id}/file`} className="inline-flex items-center gap-2 rounded-lg bg-accent px-3.5 py-2 text-sm font-medium text-on-accent">
                        <Download className="size-4" /> Unterschriebenes PDF
                      </a>
                    )}
                    {r.status === 'done' && (
                      <Button variant="secondary" loading={sending === r.id} icon={<Send className="size-4" />} onClick={() => sendCopies(r)}>
                        {r.signers.some((s) => s.copy_sent_at) ? 'Erneut senden' : 'PDF senden'}
                      </Button>
                    )}
                    {(r.result_document_id || r.document_id) && (
                      <Link to={`/documents/${r.result_document_id || r.document_id}`} className="inline-flex items-center gap-2 rounded-lg border border-line bg-surface-2 px-3.5 py-2 text-sm font-medium">
                        <FileText className="size-4" /> Dokument öffnen
                      </Link>
                    )}
                    {r.status === 'open' && (
                      <Button variant="ghost" icon={<Ban className="size-4" />} onClick={() => confirmAction(`„${r.title}“ zurückziehen? Die Links gehen dann sofort nicht mehr.`) && act(() => api(`/signatures/${r.id}/cancel`, { method: 'POST' }), 'Zurückgezogen')}>
                        Zurückziehen
                      </Button>
                    )}
                    {owner && !['open', 'finishing'].includes(r.status) && (
                      <Button
                        variant="ghost"
                        icon={<Trash2 className="size-4" />}
                        onClick={() => confirmAction(`Vorgang „${r.title}“ löschen? Damit ist auch das Ablaufprotokoll in NexoraVault weg. Das unterschriebene PDF in den Dokumenten bleibt.`) && act(() => api(`/signatures/${r.id}`, { method: 'DELETE' }), 'Gelöscht')}
                      >
                        Löschen
                      </Button>
                    )}
                  </div>
                  <Events id={r.id} rev={signed + r.status + r.signers.map((s) => s.copy_sent_at).join()} />
                </div>
              )}
            </div>
          )
        })}
      </Card>
      {list.total > list.items.length && (
        <div className="mt-4 text-center">
          {limit < 100 ? (
            <Button variant="secondary" onClick={() => setLimit(100)}>
              Mehr anzeigen
            </Button>
          ) : (
            <p className="text-sm text-muted">Die neuesten {list.items.length} von {list.total}. Ältere findest du über die Suche.</p>
          )}
        </div>
      )}
      <SignDialog
        doc={doc}
        onClose={() => setDoc(null)}
        onSent={(id) => {
          setDoc(null)
          setQ('')
          setState('')
          setOpen(id)
          setParams({}, { replace: true })
          load()
        }}
      />
    </>
  )
}

function Person({ s, onResend, mail, unsent }: { s: Signer; onResend: () => void; mail: boolean; unsent: boolean }) {
  const toast = useToast()
  const [base, setBase] = useState(location.origin)
  useEffect(() => {
    loadAddresses()
      .then((a) => setBase(a.list.find((x) => x.kind === 'public')?.base ?? location.origin))
      .catch(() => {})
  }, [])
  const copy = (text: string, what: string) =>
    copyText(text)
      .then(() => toast.ok(`${what} kopiert`))
      .catch(() => toast.error('Kopieren nicht möglich'))
  return (
    <div className="text-sm">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        <span className="font-medium">{s.name}</span>
        {s.email && <span className="text-muted">{s.email}</span>}
        {s.status === 'signed' ? (
          <Badge tone="ok">unterschrieben {fmtDateTime(s.signed_at!)}</Badge>
        ) : s.status === 'declined' ? (
          <Badge tone="bad">abgelehnt</Badge>
        ) : (
          <Badge tone={s.viewed_at ? 'accent' : 'neutral'}>{s.viewed_at ? `angesehen ${fmtDateTime(s.viewed_at)}` : 'noch nicht geöffnet'}</Badge>
        )}
        {s.code_renewed && s.access_code && <Badge tone="warn">Neuer Zugangscode – bitte weitergeben</Badge>}
        {unsent && <Badge tone="warn">PDF nicht automatisch verschickt</Badge>}
        {s.copy_sent_at && <span className="text-xs text-muted">PDF verschickt {fmtDateTime(s.copy_sent_at)}</span>}
        {s.locked && <Badge tone="bad">gesperrt – zu oft falscher Code</Badge>}
      </div>
      {s.decline_reason && <p className="mt-1 text-muted">Begründung: {s.decline_reason}</p>}
      {s.token && (
        <div className="mt-2 flex flex-wrap items-center gap-2">
          <Button variant="secondary" icon={<Copy className="size-4" />} onClick={() => copy(`${base}/sign#${s.token}`, 'Link')}>
            Link kopieren
          </Button>
          {s.access_code && (
            <Button variant="secondary" icon={<Copy className="size-4" />} onClick={() => copy(s.access_code!, 'Zugangscode')} title="Auf einem anderen Weg mitteilen als den Link">
              Zugangscode <span className="font-mono">{s.access_code}</span>
            </Button>
          )}
          {(s.verify === 'code' || (s.email && mail)) && (
            <Button variant="ghost" icon={<RefreshCw className="size-4" />} onClick={onResend}>
              {s.verify === 'code' ? 'Neuer Code' : 'Erneut senden'}
            </Button>
          )}
        </div>
      )}
    </div>
  )
}

function Events({ id, rev }: { id: string; rev: string }) {
  const [rows, setRows] = useState<string[]>([])
  const [show, setShow] = useState(false)
  useEffect(() => {
    if (show) api<{ events: string[] }>(`/signatures/${id}`).then((r) => setRows(r.events)).catch(() => {})
  }, [id, rev, show])
  return (
    <div>
      <button onClick={() => setShow(!show)} aria-expanded={show} className="text-xs text-muted hover:text-fg">
        {show ? 'Ablaufprotokoll ausblenden' : 'Ablaufprotokoll anzeigen'}
      </button>
      {show && (
        <ol className="mt-2 space-y-1 text-xs break-words text-muted">
          {rows.map((r, i) => (
            <li key={i}>{r}</li>
          ))}
        </ol>
      )}
    </div>
  )
}
