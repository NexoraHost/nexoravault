import { copyText } from '../clipboard'
import { useEffect, useState } from 'react'
import { AlertTriangle, Check, Copy, Globe, Home, Link2, Lock, Trash2 } from 'lucide-react'
import { api } from '../api'
import { fmtDate, fmtDateTime } from '../format'
import { Badge, Button, confirmAction, Field, Input, Modal, Select, useToast } from '../ui'

export type ShareLink = {
  id: string
  space_id: string
  title: string
  token: string
  created_at: string
  created_by: string | null
  expires_at: string
  expired: boolean
  has_password: boolean
  views: number
  downloads: number
  last_access: string | null
  documents: { id: string; title: string }[]
}

type Address = { kind: 'public' | 'local'; base: string; ok: boolean | null }
type Addresses = { list: Address[]; public_hint: string }

let addrCache: Promise<Addresses> | null = null
export function loadAddresses(fresh = false) {
  if (!addrCache || fresh) addrCache = api<Addresses>('/shares/addresses').catch((e) => ((addrCache = null), Promise.reject(e)))
  return addrCache
}

function copy(text: string, toast: ReturnType<typeof useToast>) {
  copyText(text)
    .then(() => toast.ok('Link kopiert'))
    .catch(() => toast.error('Kopieren nicht möglich – Link bitte markieren und kopieren'))
}

/** Adressen eines Links: Internet und Heimnetz, jeweils mit Kopier-Knopf. */
export function LinkAddresses({ token, addresses }: { token: string; addresses: Addresses | null }) {
  const toast = useToast()
  if (!addresses) return null
  const pub = addresses.list.filter((a) => a.kind === 'public')
  const local = addresses.list.filter((a) => a.kind === 'local')
  const row = (a: Address) => {
    const url = `${a.base}/s/${token}`
    return (
      <div key={a.base} className="flex items-center gap-2">
        <Input readOnly value={url} onFocus={(e) => e.currentTarget.select()} className="font-mono text-xs" />
        <Button variant="secondary" icon={<Copy className="size-4" />} onClick={() => copy(url, toast)} aria-label="Link kopieren" title="Link kopieren" />
      </div>
    )
  }
  return (
    <div className="space-y-4">
      <div>
        <div className="mb-1.5 flex items-center gap-2 text-sm font-medium">
          <Globe className="size-4 text-muted" /> Für Empfänger im Internet
          {pub[0]?.ok === true && <Badge tone="ok">erreichbar</Badge>}
        </div>
        {pub.length ? (
          <>
            {pub.map(row)}
            {pub[0].ok !== true && <p className="mt-1 text-xs text-muted">Konnte von hier aus nicht geprüft werden – manche Router lassen das von innen nicht zu. Zum Test den Link am Handy ohne WLAN öffnen.</p>}
          </>
        ) : (
          <p className="flex gap-2 rounded-lg border border-warn/30 bg-warn/10 px-3 py-2 text-xs text-warn">
            <AlertTriangle className="mt-0.5 size-4 shrink-0" />
            {addresses.public_hint}
          </p>
        )}
      </div>
      {local.length > 0 && (
        <div>
          <div className="mb-1.5 flex items-center gap-2 text-sm font-medium">
            <Home className="size-4 text-muted" /> Nur im Heimnetz (gleiches WLAN)
          </div>
          <div className="space-y-2">{local.map(row)}</div>
          {local.some((a) => a.ok === false) && <p className="mt-1 text-xs text-muted">Nicht jede Adresse antwortet – nimm eine ohne Warnung oder die, über die du gerade selbst zugreifst.</p>}
        </div>
      )}
    </div>
  )
}

/** Dialog: neuen Teilen-Link anlegen und bestehende Links der Dokumente verwalten. */
export function ShareDialog({ open, onClose, documentIds, title }: { open: boolean; onClose: () => void; documentIds: string[]; title: string }) {
  const toast = useToast()
  const [days, setDays] = useState('7')
  const [password, setPassword] = useState('')
  const [busy, setBusy] = useState(false)
  const [created, setCreated] = useState<string | null>(null)
  const [addresses, setAddresses] = useState<Addresses | null>(null)
  const [links, setLinks] = useState<ShareLink[]>([])
  const single = documentIds.length === 1 ? documentIds[0] : null

  const loadLinks = () => {
    if (!single) return setLinks([])
    api<ShareLink[]>(`/shares?document=${single}`)
      .then(setLinks)
      .catch(() => setLinks([]))
  }
  useEffect(() => {
    if (!open) return
    setCreated(null)
    setPassword('')
    setDays('7')
    loadLinks()
    loadAddresses(true)
      .then(setAddresses)
      .catch(toast.error)
  }, [open]) // eslint-disable-line react-hooks/exhaustive-deps

  const create = async (e: React.FormEvent) => {
    e.preventDefault()
    setBusy(true)
    try {
      const r = await api<{ token: string }>('/shares', { body: { document_ids: documentIds, days: Number(days), password: password || null } })
      setCreated(r.token)
      loadLinks()
    } catch (err) {
      toast.error(err)
    } finally {
      setBusy(false)
    }
  }
  const end = async (l: ShareLink) => {
    if (!confirmAction(`Link „${l.title}“ beenden? Wer ihn hat, kommt dann nicht mehr an die Dokumente.`)) return
    try {
      await api(`/shares/${l.id}`, { method: 'DELETE' })
      toast.ok('Link beendet')
      loadLinks()
    } catch (err) {
      toast.error(err)
    }
  }

  return (
    <Modal
      open={open}
      onClose={onClose}
      wide
      title="Teilen-Link"
      footer={
        created ? (
          <Button onClick={onClose}>Fertig</Button>
        ) : (
          <>
            <Button variant="secondary" onClick={onClose}>
              Abbrechen
            </Button>
            <Button type="submit" form="share-form" loading={busy} icon={<Link2 className="size-4" />}>
              Link erstellen
            </Button>
          </>
        )
      }
    >
      {created ? (
        <div className="space-y-4">
          <p className="flex items-center gap-2 text-sm text-ok">
            <Check className="size-4" /> Link erstellt – gültig bis {fmtDate(new Date(Date.now() + Number(days) * 864e5).toISOString())}
            {password && ', mit Passwort'}
          </p>
          <LinkAddresses token={created} addresses={addresses} />
          {password && <p className="text-xs text-muted">Schick das Passwort am besten auf einem anderen Weg (z. B. per SMS oder Anruf), nicht zusammen mit dem Link.</p>}
        </div>
      ) : (
        <form id="share-form" onSubmit={create} className="space-y-4">
          <p className="text-sm text-muted">
            Wer den Link hat, kann {documentIds.length === 1 ? <>„{title}“</> : <>diese {documentIds.length} Dokumente</>} ansehen und herunterladen – ohne Konto. Nichts anderes aus NexoraVault ist darüber sichtbar.
          </p>
          <div className="grid gap-4 sm:grid-cols-2">
            <Field label="Gültig für">
              <Select value={days} onChange={(e) => setDays(e.target.value)}>
                <option value="1">1 Tag</option>
                <option value="3">3 Tage</option>
                <option value="7">7 Tage</option>
                <option value="14">14 Tage</option>
                <option value="30">30 Tage</option>
                <option value="90">90 Tage</option>
              </Select>
            </Field>
            <Field label="Passwort (optional)" hint="Mindestens 10 Zeichen">
              <Input type="text" autoComplete="off" value={password} onChange={(e) => setPassword(e.target.value)} placeholder="ohne Passwort" />
            </Field>
          </div>
          {addresses && !addresses.list.some((a) => a.kind === 'public') && (
            <p className="flex gap-2 rounded-lg border border-warn/30 bg-warn/10 px-3 py-2 text-xs text-warn">
              <AlertTriangle className="mt-0.5 size-4 shrink-0" />
              {addresses.public_hint}
            </p>
          )}
        </form>
      )}
      {links.length > 0 && (
        <div className="mt-6 border-t border-line pt-4">
          <h3 className="mb-2 text-sm font-semibold">Bestehende Links</h3>
          <ShareList links={links} addresses={addresses} onEnd={end} />
        </div>
      )}
    </Modal>
  )
}

export function ShareList({ links, addresses, onEnd }: { links: ShareLink[]; addresses: Addresses | null; onEnd: (l: ShareLink) => void }) {
  const [openId, setOpenId] = useState<string | null>(null)
  return (
    <ul className="divide-y divide-line">
      {links.map((l) => (
        <li key={l.id} className="py-3">
          <div className="flex flex-wrap items-center gap-3">
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-2 truncate text-sm font-medium">
                {l.has_password && <Lock className="size-3.5 shrink-0 text-muted" aria-label="mit Passwort" />}
                {l.title}
                {l.expired ? <Badge>abgelaufen</Badge> : <Badge tone="ok">aktiv</Badge>}
              </div>
              <div className="mt-0.5 text-xs text-muted">
                {l.expired ? 'abgelaufen' : 'gültig bis'} {fmtDateTime(l.expires_at)}
                {' · '}
                {l.downloads > 0 ? `${l.downloads}× heruntergeladen` : l.views > 0 ? `${l.views}× geöffnet` : 'noch nicht geöffnet'}
                {l.last_access && `, zuletzt ${fmtDateTime(l.last_access)}`}
                {l.created_by && ` · von ${l.created_by}`}
                {l.documents.length === 0 && ' · Dokumente nicht mehr verfügbar (gelöscht oder verschoben)'}
              </div>
            </div>
            <div className="flex gap-2">
              {!l.expired && (
                <Button variant="secondary" icon={<Copy className="size-4" />} onClick={() => setOpenId(openId === l.id ? null : l.id)}>
                  Link
                </Button>
              )}
              <Button variant="ghost" icon={<Trash2 className="size-4" />} onClick={() => onEnd(l)} aria-label="Link beenden" title="Link beenden" />
            </div>
          </div>
          {openId === l.id && (
            <div className="mt-3">
              <LinkAddresses token={l.token} addresses={addresses} />
            </div>
          )}
        </li>
      ))}
    </ul>
  )
}
