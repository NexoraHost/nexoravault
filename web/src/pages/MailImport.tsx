import { useDocTypes } from '../features'
import { useEffect, useState } from 'react'
import { AlertTriangle, CheckCircle2, Eye, Inbox, Mail, Pencil, Play, Plus, Plug, Trash2, XCircle } from 'lucide-react'
import { api, spaceLabel, type MailAccount, type MailImport, type MailPreview, type MailRule } from '../api'
import { useApp, useMeta } from '../app'
import { fmtDateTime, fmtSize, fmtTime, relDays } from '../format'
import { TagPicker } from '../components/Pickers'
import { Badge, Button, Card, CardHeader, confirmAction, cx, Empty, Field, Input, Loading, Modal, Select, useToast } from '../ui'

/** Bekannte Anbieter: Server und Hinweise */
const PROVIDERS: { name: string; host: string; port: number; security: 'tls' | 'starttls'; hint?: string }[] = [
  { name: 'Gmail', host: 'imap.gmail.com', port: 993, security: 'tls', hint: 'Gmail braucht ein App-Passwort (Google-Konto → Sicherheit → Bestätigung in zwei Schritten → App-Passwörter).' },
  { name: 'GMX', host: 'imap.gmx.net', port: 993, security: 'tls', hint: 'Bei GMX muss „POP3/IMAP Abruf“ in den E-Mail-Einstellungen eingeschaltet sein.' },
  { name: 'Web.de', host: 'imap.web.de', port: 993, security: 'tls', hint: 'Bei Web.de muss „POP3/IMAP Abruf“ in den E-Mail-Einstellungen eingeschaltet sein.' },
  { name: 'T-Online', host: 'secureimap.t-online.de', port: 993, security: 'tls', hint: 'T-Online braucht ein eigenes „E-Mail-Passwort“ (im Kundencenter festlegen).' },
  { name: 'iCloud', host: 'imap.mail.me.com', port: 993, security: 'tls', hint: 'iCloud braucht ein app-spezifisches Passwort (appleid.apple.com).' },
  { name: 'IONOS', host: 'imap.ionos.de', port: 993, security: 'tls' },
  { name: 'Strato', host: 'imap.strato.de', port: 993, security: 'tls' },
  { name: 'Yahoo', host: 'imap.mail.yahoo.com', port: 993, security: 'tls', hint: 'Yahoo braucht ein App-Passwort.' },
  { name: 'Outlook / Hotmail', host: 'outlook.office365.com', port: 993, security: 'tls', hint: 'Achtung: Microsoft erlaubt bei Outlook.com-Konten die Anmeldung mit Passwort kaum noch (nur noch OAuth). Klappt es nicht, leite Rechnungen an ein anderes Postfach weiter.' },
]

export default function MailImportTab() {
  const toast = useToast()
  const [data, setData] = useState<MailImport | null>(null)
  const [editAccount, setEditAccount] = useState<MailAccount | 'new' | null>(null)
  const [editRule, setEditRule] = useState<{ account: MailAccount; rule: MailRule | null } | null>(null)
  const [folders, setFolders] = useState<Record<string, string[]>>({})
  const [busy, setBusy] = useState<string | null>(null)

  const load = () => api<MailImport>('/mail-import').then(setData).catch(toast.error)
  useEffect(() => {
    load()
    const t = setInterval(load, 15000)
    return () => clearInterval(t)
  }, []) // eslint-disable-line react-hooks/exhaustive-deps

  const test = async (a: { id: string }, quiet = false) => {
    setBusy(`test:${a.id}`)
    try {
      const r = await api<{ folders: string[] }>(`/mail-import/accounts/${a.id}/test`, { method: 'POST' })
      setFolders((f) => ({ ...f, [a.id]: r.folders }))
      if (!quiet) toast.ok(`Verbindung klappt – ${r.folders.length} Ordner gefunden`)
      return true
    } catch (e) {
      toast.error(e)
      return false
    } finally {
      setBusy(null)
      load()
    }
  }
  const runNow = async (a: MailAccount) => {
    setBusy(`run:${a.id}`)
    try {
      await api(`/mail-import/accounts/${a.id}/run`, { method: 'POST' })
      toast.ok('Wird jetzt abgerufen – neue Dokumente erscheinen gleich')
      setTimeout(load, 5000)
    } catch (e) {
      toast.error(e)
    } finally {
      setBusy(null)
    }
  }
  const removeAccount = async (a: MailAccount) => {
    if (!confirmAction(`Postfach „${a.name}“ mit allen Regeln entfernen? Bereits abgeholte Dokumente bleiben erhalten.`)) return
    await api(`/mail-import/accounts/${a.id}`, { method: 'DELETE' }).catch(toast.error)
    load()
  }
  const removeRule = async (r: MailRule) => {
    if (!confirmAction(`Regel „${r.name}“ löschen?`)) return
    await api(`/mail-import/rules/${r.id}`, { method: 'DELETE' }).catch(toast.error)
    load()
  }
  const toggleRule = async (r: MailRule) => {
    try {
      await api(`/mail-import/rules/${r.id}`, { method: 'PUT', body: { ...r, enabled: !r.enabled, tag_ids: r.tag_ids.split(',').filter(Boolean) } })
      load()
    } catch (e) {
      toast.error(e)
    }
  }

  if (!data) return <Loading />
  if (!data.enabled)
    return (
      <Card>
        <Empty icon={<Mail className="size-5" />} title="E-Mail-Import ist abgeschaltet" text="Ein Administrator kann ihn unter Einstellungen → Funktionen einschalten." />
      </Card>
    )

  return (
    <div className="max-w-4xl space-y-6">
      <Card>
        <div className="flex flex-col gap-4 px-5 py-4 sm:flex-row sm:items-center">
          <div className="grid size-10 shrink-0 place-items-center rounded-xl bg-accent/10 text-accent">
            <Inbox className="size-5" />
          </div>
          <div className="flex-1 text-sm">
            <p className="font-medium">Rechnungen und Briefe automatisch aus dem Postfach holen</p>
            <p className="mt-0.5 text-muted">
              Verbinde ein Postfach und lege Regeln fest, z. B. „PDF-Anhänge von <em>@stadtwerke.de</em> → Bereich Haus, Tag Strom“. NexoraVault schaut alle paar Minuten nach – nur nach neuen E-Mails, ohne Dauerverbindung.
            </p>
          </div>
          <Button icon={<Plus className="size-4" />} onClick={() => setEditAccount('new')}>
            Postfach verbinden
          </Button>
        </div>
      </Card>

      {data.accounts.length === 0 && (
        <Card>
          <Empty icon={<Mail className="size-5" />} title="Noch kein Postfach verbunden" text="Tipp: Ein eigenes Postfach nur für Rechnungen (z. B. rechnungen@deine-domain.de) hält alles sauber getrennt." />
        </Card>
      )}

      {data.accounts.map((a) => (
        <Card key={a.id}>
          <CardHeader
            title={
              <span className="flex items-center gap-2">
                {a.name}
                {!a.enabled && <Badge>pausiert</Badge>}
              </span>
            }
            subtitle={`${a.username} · ${a.host} · alle ${a.interval_min} Min.`}
            actions={
              <>
                <Button variant="ghost" icon={<Play className="size-4" />} onClick={() => runNow(a)} loading={busy === `run:${a.id}`} disabled={!a.rules.length}>
                  Jetzt abrufen
                </Button>
                <Button variant="ghost" icon={<Plug className="size-4" />} onClick={() => test(a)} loading={busy === `test:${a.id}`}>
                  Testen
                </Button>
                <Button variant="ghost" icon={<Pencil className="size-4" />} onClick={() => setEditAccount(a)} aria-label="Bearbeiten" className="px-2" />
                <Button variant="ghost" icon={<Trash2 className="size-4" />} onClick={() => removeAccount(a)} aria-label="Entfernen" className="px-2" />
              </>
            }
          />
          <div className="px-5 py-3 text-sm">
            {a.last_error ? (
              <p className="flex items-start gap-2 rounded-lg bg-bad/10 px-3 py-2 text-bad">
                <AlertTriangle className="mt-0.5 size-4 shrink-0" /> <span className="break-words">{a.last_error}</span>
              </p>
            ) : a.last_check ? (
              <p className="flex items-center gap-2 text-muted">
                <CheckCircle2 className="size-4 text-ok" /> Zuletzt abgerufen {relDays(a.last_check) === 'heute' ? `heute ${fmtTime(a.last_check)}` : relDays(a.last_check)}
              </p>
            ) : (
              <p className="text-muted">{a.rules.length ? 'Wird in Kürze zum ersten Mal abgerufen.' : 'Lege eine Regel an, damit etwas abgeholt wird.'}</p>
            )}
          </div>
          <div className="divide-y divide-line border-t border-line">
            {a.rules.map((r) => (
              <RuleRow key={r.id} rule={r} onEdit={() => setEditRule({ account: a, rule: r })} onDelete={() => removeRule(r)} onToggle={() => toggleRule(r)} />
            ))}
          </div>
          <div className="border-t border-line px-5 py-3">
            <Button
              variant="secondary"
              icon={<Plus className="size-4" />}
              onClick={async () => {
                if (!folders[a.id]) await test(a, true)
                setEditRule({ account: a, rule: null })
              }}
            >
              Regel hinzufügen
            </Button>
          </div>
        </Card>
      ))}

      {data.recent.length > 0 && (
        <Card>
          <CardHeader title="Zuletzt verarbeitet" />
          <div className="divide-y divide-line text-sm">
            {data.recent.map((r, i) => (
              <div key={i} className="flex items-start gap-3 px-5 py-2.5">
                {r.status === 'failed' ? <AlertTriangle className="mt-0.5 size-4 shrink-0 text-bad" /> : <CheckCircle2 className={cx('mt-0.5 size-4 shrink-0', r.documents ? 'text-ok' : 'text-muted')} />}
                <div className="min-w-0 flex-1">
                  <p className="truncate font-medium">{r.subject}</p>
                  <p className="truncate text-xs text-muted">
                    {r.sender}
                    {r.rule && ` · Regel „${r.rule}“`}
                  </p>
                  {(r.error || (r.status === 'done' && !r.documents)) && <p className={cx('text-xs', r.status === 'failed' ? 'text-bad' : 'text-muted')}>{r.error || 'Nichts übernommen'}</p>}
                </div>
                <div className="shrink-0 text-right text-xs text-muted">
                  {r.status === 'done' && r.documents > 0 && <div className="text-fg">{r.documents === 1 ? '1 Dokument' : `${r.documents} Dokumente`}</div>}
                  {fmtDateTime(r.processed_at)}
                </div>
              </div>
            ))}
          </div>
        </Card>
      )}

      {editAccount && (
        <AccountEditor
          account={editAccount === 'new' ? null : editAccount}
          onClose={() => setEditAccount(null)}
          onSaved={async (id, isNew) => {
            await load()
            if (isNew && (await test({ id }, true))) toast.ok('Verbunden – lege jetzt eine Regel an')
          }}
        />
      )}
      {editRule && <RuleEditor account={editRule.account} rule={editRule.rule} folders={folders[editRule.account.id] ?? []} onClose={() => setEditRule(null)} onSaved={load} />}
    </div>
  )
}

const CONSUME = { attachments: 'Anhänge', mail: 'E-Mail als PDF', both: 'Anhänge und E-Mail als PDF' }
const ACTIONS = { none: 'nichts tun', seen: 'als gelesen markieren', flag: 'markieren (Stern/Flagge)', move: 'in Ordner verschieben', delete: 'löschen' }

function RuleRow({ rule, onEdit, onDelete, onToggle }: { rule: MailRule; onEdit: () => void; onDelete: () => void; onToggle: () => void }) {
  const { spaces } = useApp()
  const space = spaces.find((s) => s.id === rule.space_id)?.name ?? '?'
  const filters = [rule.filter_from && `von „${rule.filter_from}“`, rule.filter_subject && `Betreff „${rule.filter_subject}“`, rule.filter_to && `an „${rule.filter_to}“`, rule.filter_body && `Text „${rule.filter_body}“`, rule.filter_filename && `Datei „${rule.filter_filename}“`].filter(Boolean)
  return (
    <div className={cx('flex items-start gap-3 px-5 py-3', !rule.enabled && 'opacity-60')}>
      <input type="checkbox" checked={rule.enabled} onChange={onToggle} className="mt-1" title={rule.enabled ? 'Aktiv – zum Pausieren abwählen' : 'Pausiert'} />
      <button type="button" onClick={onEdit} className="min-w-0 flex-1 text-left">
        <p className="text-sm font-medium">{rule.name}</p>
        <p className="text-xs text-muted">
          {CONSUME[rule.consume]} aus „{rule.folder}“{filters.length ? `, ${filters.join(', ')}` : ''} → <span className="text-fg">{space}</span>, danach {ACTIONS[rule.action]}
          {rule.action === 'move' && ` „${rule.action_folder}“`}
        </p>
      </button>
      <button type="button" onClick={onDelete} className="p-1 text-muted hover:text-bad" aria-label="Regel löschen">
        <Trash2 className="size-4" />
      </button>
    </div>
  )
}

function AccountEditor({ account, onClose, onSaved }: { account: MailAccount | null; onClose: () => void; onSaved: (id: string, isNew: boolean) => void }) {
  const toast = useToast()
  const [form, setForm] = useState({
    name: account?.name ?? '',
    host: account?.host ?? '',
    port: account?.port ?? 993,
    security: account?.security ?? ('tls' as 'tls' | 'starttls'),
    username: account?.username ?? '',
    password: '',
    enabled: account?.enabled ?? true,
    interval_min: account?.interval_min ?? 10,
  })
  const [busy, setBusy] = useState(false)
  const set = <K extends keyof typeof form>(k: K, v: (typeof form)[K]) => setForm((f) => ({ ...f, [k]: v }))
  const provider = PROVIDERS.find((p) => p.host === form.host)
  const preset = (name: string) => {
    const p = PROVIDERS.find((x) => x.name === name)
    if (p) setForm((f) => ({ ...f, host: p.host, port: p.port, security: p.security, name: f.name || p.name }))
  }
  const save = async (e: React.FormEvent) => {
    e.preventDefault()
    setBusy(true)
    try {
      const body = { ...form, password: form.password || null }
      if (account) {
        await api(`/mail-import/accounts/${account.id}`, { method: 'PUT', body })
        onSaved(account.id, false)
      } else {
        const { id } = await api<{ id: string }>('/mail-import/accounts', { body })
        onSaved(id, true)
      }
      onClose()
    } catch (err) {
      toast.error(err)
    } finally {
      setBusy(false)
    }
  }
  return (
    <Modal
      open
      onClose={onClose}
      title={account ? `„${account.name}“ bearbeiten` : 'Postfach verbinden'}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Abbrechen
          </Button>
          <Button type="submit" form="mail-account" loading={busy}>
            {account ? 'Speichern' : 'Verbinden'}
          </Button>
        </>
      }
    >
      <form id="mail-account" onSubmit={save} className="space-y-4">
        {!account && (
          <Field label="Anbieter">
            <Select defaultValue="" onChange={(e) => preset(e.target.value)}>
              <option value="">Anderer / eigener Server</option>
              {PROVIDERS.map((p) => (
                <option key={p.name} value={p.name}>
                  {p.name}
                </option>
              ))}
            </Select>
          </Field>
        )}
        {provider?.hint && <p className="rounded-lg bg-warn/10 px-3 py-2 text-xs text-fg">{provider.hint}</p>}
        <Field label="Name">
          <Input value={form.name} onChange={(e) => set('name', e.target.value)} required maxLength={60} placeholder="z. B. Rechnungen" />
        </Field>
        <div className="grid grid-cols-[1fr_6rem] gap-3">
          <Field label="IMAP-Server">
            <Input value={form.host} onChange={(e) => set('host', e.target.value.trim())} required placeholder="imap.example.com" />
          </Field>
          <Field label="Port">
            <Input type="number" value={form.port} onChange={(e) => set('port', Number(e.target.value))} required min={1} max={65535} />
          </Field>
        </div>
        <Field label="Verschlüsselung">
          <Select
            value={form.security}
            onChange={(e) => {
              const v = e.target.value as 'tls' | 'starttls'
              setForm((f) => ({ ...f, security: v, port: v === 'tls' && f.port === 143 ? 993 : v === 'starttls' && f.port === 993 ? 143 : f.port }))
            }}
          >
            <option value="tls">SSL/TLS (meist Port 993)</option>
            <option value="starttls">STARTTLS (meist Port 143)</option>
          </Select>
        </Field>
        <Field label="Benutzername" hint="Meist die vollständige E-Mail-Adresse">
          <Input value={form.username} onChange={(e) => set('username', e.target.value)} required autoComplete="off" />
        </Field>
        <Field label="Passwort" hint={account?.has_password ? 'Leer lassen = unverändert. Wird verschlüsselt gespeichert.' : 'Wird verschlüsselt gespeichert.'}>
          <Input type="password" value={form.password} onChange={(e) => set('password', e.target.value)} required={!account} autoComplete="new-password" />
        </Field>
        <div className="grid grid-cols-2 gap-3">
          <Field label="Abrufen alle">
            <Select value={form.interval_min} onChange={(e) => set('interval_min', Number(e.target.value))}>
              {[5, 10, 15, 30, 60, 180, 720, 1440].map((m) => (
                <option key={m} value={m}>
                  {m < 60 ? `${m} Minuten` : m === 60 ? '1 Stunde' : m < 1440 ? `${m / 60} Stunden` : 'einmal am Tag'}
                </option>
              ))}
            </Select>
          </Field>
          <Field label="Status">
            <Select value={form.enabled ? '1' : '0'} onChange={(e) => set('enabled', e.target.value === '1')}>
              <option value="1">Aktiv</option>
              <option value="0">Pausiert</option>
            </Select>
          </Field>
        </div>
      </form>
    </Modal>
  )
}

function RuleEditor({ account, rule, folders, onClose, onSaved }: { account: MailAccount; rule: MailRule | null; folders: string[]; onClose: () => void; onSaved: () => void }) {
  const { spaces } = useApp()
  const toast = useToast()
  const docTypes = useDocTypes()
  const editable = spaces.filter((s) => s.role !== 'viewer')
  const [form, setForm] = useState({
    name: rule?.name ?? '',
    enabled: rule?.enabled ?? true,
    folder: rule?.folder ?? 'INBOX',
    max_age_days: rule?.max_age_days ?? 30,
    only_unseen: rule?.only_unseen ?? true,
    filter_from: rule?.filter_from ?? '',
    filter_to: rule?.filter_to ?? '',
    filter_subject: rule?.filter_subject ?? '',
    filter_body: rule?.filter_body ?? '',
    filter_filename: rule?.filter_filename ?? '',
    exclude_from: rule?.exclude_from ?? '',
    exclude_subject: rule?.exclude_subject ?? '',
    file_types: (rule?.file_types ?? 'pdf').split(',').filter(Boolean),
    consume: rule?.consume ?? ('attachments' as MailRule['consume']),
    space_id: rule?.space_id ?? editable.find((s) => !s.invited)?.id ?? '',
    title_from: rule?.title_from ?? ('subject' as MailRule['title_from']),
    correspondent_mode: rule?.correspondent_mode ?? ('sender' as MailRule['correspondent_mode']),
    correspondent_id: rule?.correspondent_id ?? null,
    doc_type_id: rule?.doc_type_id ?? null,
    storage_path_id: rule?.storage_path_id ?? null,
    tag_ids: rule?.tag_ids.split(',').filter(Boolean) ?? ([] as string[]),
    action: rule?.action ?? ('seen' as MailRule['action']),
    action_folder: rule?.action_folder ?? '',
  })
  const [more, setMore] = useState(!!(rule && (rule.filter_to || rule.filter_body)))
  const [busy, setBusy] = useState(false)
  const { meta, reload } = useMeta(form.space_id)
  const set = <K extends keyof typeof form>(k: K, v: (typeof form)[K]) => setForm((f) => ({ ...f, [k]: v }))
  const changeSpace = (id: string) => setForm((f) => ({ ...f, space_id: id, correspondent_id: null, doc_type_id: null, storage_path_id: null, tag_ids: [], correspondent_mode: f.correspondent_mode === 'fixed' ? 'sender' : f.correspondent_mode }))
  const [preview, setPreview] = useState<MailPreview | null>(null)
  const [previewing, setPreviewing] = useState(false)
  const bodyOf = () => ({ ...form, file_types: form.file_types.join(','), account_id: account.id, position: rule?.position ?? 0 })
  const runPreview = async () => {
    setPreviewing(true)
    try {
      setPreview(await api<MailPreview>('/mail-import/rules/preview', { body: bodyOf() }))
    } catch (err) {
      toast.error(err)
    } finally {
      setPreviewing(false)
    }
  }
  const toggleType = (t: string) => set('file_types', form.file_types.includes(t) ? form.file_types.filter((x) => x !== t) : [...form.file_types, t])
  const save = async (e: React.FormEvent) => {
    e.preventDefault()
    setBusy(true)
    try {
      const body = bodyOf()
      if (rule) await api(`/mail-import/rules/${rule.id}`, { method: 'PUT', body })
      else await api('/mail-import/rules', { body })
      toast.ok('Regel gespeichert')
      onSaved()
      onClose()
    } catch (err) {
      toast.error(err)
    } finally {
      setBusy(false)
    }
  }
  const folderInput = (value: string, onChange: (v: string) => void, id: string) => (
    <>
      <Input value={value} onChange={(e) => onChange(e.target.value)} list={id} required />
      <datalist id={id}>
        {folders.map((f) => (
          <option key={f} value={f} />
        ))}
      </datalist>
    </>
  )
  return (
    <Modal
      open
      wide
      onClose={onClose}
      title={rule ? `Regel „${rule.name}“` : 'Neue Regel'}
      footer={
        <>
          <Button variant="secondary" icon={<Eye className="size-4" />} onClick={runPreview} loading={previewing} className="mr-auto" title="Zeigt, welche E-Mails diese Regel übernehmen würde – importiert nichts">
            Vorschau
          </Button>
          <Button variant="ghost" onClick={onClose}>
            Abbrechen
          </Button>
          <Button type="submit" form="mail-rule" loading={busy}>
            Speichern
          </Button>
        </>
      }
    >
      <form id="mail-rule" onSubmit={save} className="space-y-5">
        {preview && <PreviewResult p={preview} onClose={() => setPreview(null)} />}
        <Field label="Name der Regel">
          <Input value={form.name} onChange={(e) => set('name', e.target.value)} required maxLength={60} placeholder="z. B. Stromrechnungen" autoFocus />
        </Field>

        <fieldset className="space-y-3 rounded-xl border border-line p-4">
          <legend className="px-1 text-sm font-semibold">Welche E-Mails?</legend>
          <div className="grid gap-3 sm:grid-cols-2">
            <Field label="Ordner">{folderInput(form.folder, (v) => set('folder', v), 'nv-folders')}</Field>
            <Field label="Nicht älter als">
              <Select value={form.max_age_days} onChange={(e) => set('max_age_days', Number(e.target.value))}>
                {[7, 30, 90, 365, 0].map((d) => (
                  <option key={d} value={d}>
                    {d === 0 ? 'egal (alle)' : d === 365 ? '1 Jahr' : `${d} Tage`}
                  </option>
                ))}
              </Select>
            </Field>
            <Field label="Absender enthält" hint="Mehrere mit Komma: „stadtwerke, telekom“">
              <Input value={form.filter_from} onChange={(e) => set('filter_from', e.target.value)} placeholder="z. B. @stadtwerke.de" />
            </Field>
            <Field label="Betreff enthält">
              <Input value={form.filter_subject} onChange={(e) => set('filter_subject', e.target.value)} placeholder="z. B. Rechnung" />
            </Field>
          </div>
          <div className="grid gap-3 sm:grid-cols-2">
            <Field label="Absender enthält nicht" hint="z. B. Newsletter ausschließen">
              <Input value={form.exclude_from} onChange={(e) => set('exclude_from', e.target.value)} placeholder="z. B. newsletter, noreply@shop" />
            </Field>
            <Field label="Betreff enthält nicht">
              <Input value={form.exclude_subject} onChange={(e) => set('exclude_subject', e.target.value)} placeholder="z. B. Angebot, Werbung" />
            </Field>
          </div>
          <label className="flex items-center gap-2 text-sm">
            <input type="checkbox" checked={form.only_unseen} onChange={(e) => set('only_unseen', e.target.checked)} /> Nur ungelesene E-Mails
          </label>
          {more ? (
            <div className="grid gap-3 sm:grid-cols-2">
              <Field label="Empfänger enthält" hint="Praktisch mit Aliasen, z. B. rechnungen@…">
                <Input value={form.filter_to} onChange={(e) => set('filter_to', e.target.value)} />
              </Field>
              <Field label="Text enthält">
                <Input value={form.filter_body} onChange={(e) => set('filter_body', e.target.value)} />
              </Field>
            </div>
          ) : (
            <button type="button" onClick={() => setMore(true)} className="text-xs text-accent hover:underline">
              + Weitere Filter (Empfänger, Text)
            </button>
          )}
        </fieldset>

        <fieldset className="space-y-3 rounded-xl border border-line p-4">
          <legend className="px-1 text-sm font-semibold">Was wird übernommen?</legend>
          {form.consume !== 'mail' && (
            <div>
              <p className="mb-1.5 text-sm font-medium">Welche Anhänge</p>
              <div className="flex flex-wrap gap-2">
                {[
                  ['pdf', 'PDF'],
                  ['image', 'Bilder & Fotos'],
                  ['office', 'Word, Excel & Co.'],
                ].map(([k, l]) => (
                  <button
                    key={k}
                    type="button"
                    onClick={() => toggleType(k)}
                    className={cx('rounded-lg border px-3 py-1.5 text-sm', form.file_types.includes(k) ? 'border-accent bg-accent/10 text-fg' : 'border-line text-muted hover:text-fg')}
                    aria-pressed={form.file_types.includes(k)}
                  >
                    {form.file_types.includes(k) ? '✓ ' : ''}
                    {l}
                  </button>
                ))}
              </div>
              <p className="mt-1 text-xs text-muted">Logos und Signaturbilder (unter 20 KB) werden immer übersprungen. E-Mails ohne passenden Anhang werden nicht übernommen.</p>
            </div>
          )}
          <div className="grid gap-3 sm:grid-cols-2">
            <Field label="Übernehmen">
              <Select value={form.consume} onChange={(e) => set('consume', e.target.value as MailRule['consume'])}>
                <option value="attachments">Nur Anhänge (PDF, Bilder, Office)</option>
                <option value="mail">Die E-Mail selbst als PDF</option>
                <option value="both">Anhänge und E-Mail als PDF</option>
              </Select>
            </Field>
            {form.consume !== 'mail' && (
              <Field label="Dateinamen" hint="Leer = alle. Mehrere mit Komma, * = beliebig.">
                <Input value={form.filter_filename} onChange={(e) => set('filter_filename', e.target.value)} placeholder="z. B. rechnung*, *beleg*" />
              </Field>
            )}
            <Field label="Titel aus">
              <Select value={form.title_from} onChange={(e) => set('title_from', e.target.value as MailRule['title_from'])}>
                <option value="subject">Betreff der E-Mail</option>
                <option value="filename">Dateiname des Anhangs</option>
              </Select>
            </Field>
          </div>
        </fieldset>

        <fieldset className="space-y-3 rounded-xl border border-line p-4">
          <legend className="px-1 text-sm font-semibold">Wohin und wie zuordnen?</legend>
          <div className="grid gap-3 sm:grid-cols-2">
            <Field label="Bereich">
              <Select value={form.space_id} onChange={(e) => changeSpace(e.target.value)} required>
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
            <Field label="Absender">
              <Select value={form.correspondent_mode === 'fixed' ? (form.correspondent_id ?? '') : `__${form.correspondent_mode}`} onChange={(e) => {
                const v = e.target.value
                if (v === '__none' || v === '__sender') setForm((f) => ({ ...f, correspondent_mode: v.slice(2) as MailRule['correspondent_mode'], correspondent_id: null }))
                else setForm((f) => ({ ...f, correspondent_mode: 'fixed', correspondent_id: v }))
              }}>
                <option value="__sender">Absender der E-Mail</option>
                <option value="__none">Automatisch erkennen</option>
                {meta?.correspondents.map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name}
                  </option>
                ))}
              </Select>
            </Field>
            {docTypes && (
              <Field label="Art">
                <Select value={form.doc_type_id ?? ''} onChange={(e) => set('doc_type_id', e.target.value || null)}>
                  <option value="">Automatisch erkennen</option>
                  {meta?.types.map((c) => (
                    <option key={c.id} value={c.id}>
                      {c.name}
                    </option>
                  ))}
                </Select>
              </Field>
            )}
            {(meta?.paths.length ?? 0) > 0 && (
              <Field label="Speicherpfad">
                <Select value={form.storage_path_id ?? ''} onChange={(e) => set('storage_path_id', e.target.value || null)}>
                  <option value="">Automatisch / Standard</option>
                  {meta?.paths.map((c) => (
                    <option key={c.id} value={c.id}>
                      {c.name}
                    </option>
                  ))}
                </Select>
              </Field>
            )}
          </div>
          <Field label="Tags">
            <TagPicker spaceId={form.space_id} tags={meta?.tags ?? []} value={form.tag_ids} onChange={(v) => set('tag_ids', v)} onCreated={reload} />
          </Field>
          <p className="text-xs text-muted">Was hier nicht festgelegt ist, ordnet NexoraVault wie bei jedem anderen Dokument automatisch zu.</p>
        </fieldset>

        <fieldset className="space-y-3 rounded-xl border border-line p-4">
          <legend className="px-1 text-sm font-semibold">Danach mit der E-Mail</legend>
          <div className="grid gap-3 sm:grid-cols-2">
            <Select value={form.action} onChange={(e) => set('action', e.target.value as MailRule['action'])}>
              {Object.entries(ACTIONS).map(([k, v]) => (
                <option key={k} value={k}>
                  {v[0].toUpperCase() + v.slice(1)}
                </option>
              ))}
            </Select>
            {form.action === 'move' && folderInput(form.action_folder, (v) => set('action_folder', v), 'nv-folders-2')}
          </div>
          {form.action === 'delete' && <p className="text-xs text-warn">Die E-Mail wird nach dem Abholen im Postfach gelöscht.</p>}
          {form.action === 'none' && form.only_unseen && <p className="text-xs text-muted">Jede E-Mail wird trotzdem nur einmal übernommen.</p>}
        </fieldset>
      </form>
    </Modal>
  )
}

function PreviewResult({ p, onClose }: { p: MailPreview; onClose: () => void }) {
  return (
    <div className="rounded-xl border border-accent/30 bg-accent/5 p-4 text-sm">
      <div className="mb-2 flex items-start justify-between gap-3">
        <div>
          <p className="font-medium">
            Vorschau: {p.would} von {p.shown} E-Mails würden übernommen → {p.documents} {p.documents === 1 ? 'Dokument' : 'Dokumente'}
          </p>
          <p className="text-xs text-muted">
            {p.total > p.shown ? `Die neuesten ${p.shown} von ${p.total} E-Mails im Ordner. ` : ''}Es wurde nichts importiert und nichts als gelesen markiert.
          </p>
        </div>
        <button type="button" onClick={onClose} className="text-xs text-muted hover:text-fg">
          Schließen
        </button>
      </div>
      {p.mails.length === 0 ? (
        <p className="text-muted">Keine E-Mails im Ordner, die zu Alter und „nur ungelesene“ passen.</p>
      ) : (
        <ul className="max-h-72 divide-y divide-line overflow-auto rounded-lg border border-line bg-surface">
          {p.mails.map((m, i) => (
            <li key={i} className="flex gap-2.5 px-3 py-2">
              {m.files.length ? <CheckCircle2 className="mt-0.5 size-4 shrink-0 text-ok" /> : <XCircle className="mt-0.5 size-4 shrink-0 text-muted" />}
              <div className="min-w-0 flex-1">
                <p className={cx('truncate', !m.files.length && 'text-muted')}>{m.subject}</p>
                <p className="truncate text-xs text-muted">
                  {m.from}
                  {m.date ? ` · ${fmtDateTime(m.date)}` : ''}
                </p>
                {m.files.length ? (
                  <p className="mt-0.5 text-xs text-ok">
                    → {m.files.map((f) => `${f.name} (${fmtSize(f.size)})`).join(', ')}
                  </p>
                ) : (
                  <p className="mt-0.5 text-xs text-muted">übersprungen: {m.reason}</p>
                )}
              </div>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}
