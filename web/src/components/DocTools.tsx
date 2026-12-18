import { useEffect, useRef, useState, type ReactNode } from 'react'
import { Link } from 'react-router'
import { ChevronDown, Crown, Eye, Loader2, Pencil, RotateCcw, RotateCw, Trash2, Undo2, Users, X } from 'lucide-react'
import { api, FIELD_TYPES, type CustomField, type FieldType, type FieldValue } from '../api'
import { fmtDateTime } from '../format'
import { Badge, Button, cx, Field, Input, Modal, Select, Textarea, useToast, friendlyError } from '../ui'
import { openPdf } from './PdfView'
import { nativeApp, saveInApp } from '../native'

// ---------------------------------------------------------------- Menü (Dropdown)

/** bar: am Handy Teil einer Leiste unten – Symbol über kurzer Beschriftung (barLabel), Menü klappt nach oben auf. */
export function Menu({ label, icon, children, align = 'left', variant = 'secondary', bar, barLabel }: { label: ReactNode; icon?: ReactNode; children: (close: () => void) => ReactNode; align?: 'left' | 'right'; variant?: 'secondary' | 'ghost'; bar?: boolean; barLabel?: string }) {
  const [open, setOpen] = useState(false)
  const ref = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!open) return
    const down = (e: MouseEvent) => !ref.current?.contains(e.target as Node) && setOpen(false)
    const key = (e: KeyboardEvent) => e.key === 'Escape' && setOpen(false)
    document.addEventListener('mousedown', down)
    document.addEventListener('keydown', key)
    return () => {
      document.removeEventListener('mousedown', down)
      document.removeEventListener('keydown', key)
    }
  }, [open])
  return (
    // In der Handy-Leiste: Menü über die ganze Breite der Leiste (statt neben dem Knopf aus dem Bild zu ragen)
    <div ref={ref} className={cx('relative', bar && 'max-md:static')}>
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        className={cx(
          'inline-flex items-center gap-2 rounded-lg px-3.5 py-2 text-sm font-medium transition-colors',
          variant === 'secondary' ? 'border border-line bg-surface-2 hover:border-muted/40' : 'text-muted hover:bg-surface-2 hover:text-fg',
          open && 'border-accent/50',
          bar && 'max-md:flex-col max-md:gap-0.5 max-md:border-0 max-md:bg-transparent max-md:px-2 max-md:py-1 max-md:text-[11px] max-md:text-muted',
        )}
        aria-expanded={open}
      >
        {icon}
        {bar ? (
          <>
            <span className="max-md:hidden">{label}</span>
            <span className="md:hidden">{barLabel}</span>
          </>
        ) : (
          label
        )}
        <ChevronDown className={cx('size-3.5 opacity-70', bar && 'max-md:hidden')} />
      </button>
      {open && (
        <div
          className={cx(
            'absolute top-full z-40 mt-1 min-w-56 rounded-xl border border-line bg-surface p-1.5 shadow-2xl',
            align === 'right' ? 'right-0' : 'left-0',
            bar && 'max-md:inset-x-2 max-md:top-auto max-md:bottom-full max-md:mt-0 max-md:mb-2 max-md:max-h-[60vh] max-md:overflow-y-auto',
          )}
          role="menu"
        >
          {children(() => setOpen(false))}
        </div>
      )}
    </div>
  )
}

export function MenuItem({ icon, children, onClick, href, download, disabled, hint }: { icon?: ReactNode; children: ReactNode; onClick?: () => void; href?: string; download?: boolean; disabled?: boolean; hint?: string }) {
  const cls = cx('flex w-full items-center gap-2.5 rounded-lg px-3 py-2 text-left text-sm', disabled ? 'cursor-not-allowed opacity-50' : 'hover:bg-surface-2')
  const inner = (
    <>
      <span className="text-muted">{icon}</span>
      <span className="min-w-0 flex-1">
        {children}
        {hint && <span className="block text-xs text-muted">{hint}</span>}
      </span>
    </>
  )
  if (href && !disabled)
    return (
      <a href={href} className={cls} role="menuitem" {...(download ? { download: '' } : {})} onClick={onClick}>
        {inner}
      </a>
    )
  return (
    <button type="button" className={cls} onClick={disabled ? undefined : onClick} role="menuitem" disabled={disabled}>
      {inner}
    </button>
  )
}

// ---------------------------------------------------------------- Drucken

/** Druckt ein PDF über einen unsichtbaren Rahmen (Browser-Druckdialog). */
export async function printPdf(url: string) {
  const blob = await fetch(url, { credentials: 'same-origin' }).then((r) => {
    if (!r.ok) throw new Error('Datei konnte nicht geladen werden')
    return r.blob()
  })
  // In der App gibt es keinen Druckdialog: PDF speichern und im PDF-Programm öffnen (dort drucken).
  if (nativeApp) return saveInApp(blob, 'drucken.pdf')
  const obj = URL.createObjectURL(blob)
  const frame = document.createElement('iframe')
  frame.style.cssText = 'position:fixed;right:0;bottom:0;width:0;height:0;border:0'
  frame.src = obj
  frame.onload = () => {
    setTimeout(() => {
      try {
        frame.contentWindow?.focus()
        frame.contentWindow?.print()
      } catch {
        window.open(obj, '_blank')
      }
    }, 300)
  }
  document.body.appendChild(frame)
  setTimeout(() => {
    frame.remove()
    URL.revokeObjectURL(obj)
  }, 120_000)
}

// ---------------------------------------------------------------- Senden

export function SendModal({ open, onClose, docId, title, hasArchive }: { open: boolean; onClose: () => void; docId: string; title: string; hasArchive: boolean }) {
  const toast = useToast()
  const [to, setTo] = useState('')
  const [subject, setSubject] = useState('')
  const [message, setMessage] = useState('')
  const [variant, setVariant] = useState('original')
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    if (open) {
      setSubject(title)
      setMessage('')
      setVariant(hasArchive ? 'archive' : 'original')
    }
  }, [open]) // eslint-disable-line react-hooks/exhaustive-deps
  const send = async (e: React.FormEvent) => {
    e.preventDefault()
    setBusy(true)
    try {
      await api(`/documents/${docId}/send`, { body: { to, subject, message, variant } })
      toast.ok('Gesendet')
      onClose()
    } catch (err) {
      toast.error(err)
    } finally {
      setBusy(false)
    }
  }
  return (
    <Modal
      open={open}
      onClose={onClose}
      title="Per E-Mail senden"
      footer={
        <>
          <Button variant="secondary" onClick={onClose}>
            Abbrechen
          </Button>
          <Button type="submit" form="send-form" loading={busy}>
            Senden
          </Button>
        </>
      }
    >
      <form id="send-form" onSubmit={send} className="space-y-4">
        <Field label="An" hint="Mehrere Adressen mit Komma trennen (höchstens 5)">
          <Input type="text" inputMode="email" value={to} onChange={(e) => setTo(e.target.value)} placeholder="steuerberater@example.com" required autoFocus />
        </Field>
        <Field label="Betreff">
          <Input value={subject} onChange={(e) => setSubject(e.target.value)} />
        </Field>
        <Field label="Nachricht">
          <Textarea rows={4} value={message} onChange={(e) => setMessage(e.target.value)} placeholder={`Anbei: ${title}`} />
        </Field>
        {hasArchive && (
          <Field label="Datei">
            <Select value={variant} onChange={(e) => setVariant(e.target.value)}>
              <option value="archive">Durchsuchbares PDF</option>
              <option value="original">Original</option>
            </Select>
          </Field>
        )}
        <p className="text-xs text-muted">Wird über den E-Mail-Versand des Servers verschickt (Einstellungen → E-Mail-Versand). Das Senden steht im Verlauf des Dokuments.</p>
      </form>
    </Modal>
  )
}

// ---------------------------------------------------------------- PDF-Editor

interface PageState {
  n: number
  rotate: number
  deleted: boolean
  thumb: string
  w: number
  h: number
}

export function PageEditor({ open, onClose, docId, onSaved }: { open: boolean; onClose: () => void; docId: string; onSaved: () => void }) {
  const toast = useToast()
  const [pages, setPages] = useState<PageState[] | null>(null)
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    if (!open) return
    let cancelled = false
    setPages(null)
    ;(async () => {
      try {
        const doc = await openPdf(`/api/documents/${docId}/file`)
        const out: PageState[] = []
        const count = Math.min(doc.numPages, 200)
        for (let i = 1; i <= count; i++) {
          const page = await doc.getPage(i)
          const vp = page.getViewport({ scale: 1 })
          const scale = 220 / Math.max(vp.width, vp.height)
          const v = page.getViewport({ scale })
          const c = document.createElement('canvas')
          c.width = v.width
          c.height = v.height
          await page.render({ canvasContext: c.getContext('2d')!, viewport: v }).promise
          out.push({ n: i, rotate: 0, deleted: false, thumb: c.toDataURL('image/jpeg', 0.7), w: v.width, h: v.height })
          if (cancelled) return
          if (i === 1 || i % 6 === 0 || i === count) setPages([...out])
        }
        doc.destroy()
      } catch {
        if (!cancelled) {
          toast.error('PDF konnte nicht geöffnet werden')
          onClose()
        }
      }
    })()
    return () => {
      cancelled = true
    }
  }, [open, docId]) // eslint-disable-line react-hooks/exhaustive-deps

  const update = (n: number, f: (p: PageState) => PageState) => setPages((ps) => ps && ps.map((p) => (p.n === n ? f(p) : p)))
  const changed = pages?.some((p) => p.deleted || p.rotate % 360 !== 0)
  const remaining = pages?.filter((p) => !p.deleted).length ?? 0
  const save = async () => {
    if (!pages) return
    const deleted = pages.filter((p) => p.deleted).map((p) => p.n)
    if (deleted.length && !confirm(`${deleted.length} Seite(n) endgültig löschen? Der Text wird danach neu erkannt.`)) return
    setBusy(true)
    try {
      const rotate = Object.fromEntries(pages.filter((p) => !p.deleted && p.rotate % 360 !== 0).map((p) => [p.n, ((p.rotate % 360) + 360) % 360]))
      await api(`/documents/${docId}/pages`, { body: { rotate, delete: deleted } })
      toast.ok('Gespeichert – Vorschau wird erneuert')
      onSaved()
      onClose()
    } catch (e) {
      toast.error(e)
    } finally {
      setBusy(false)
    }
  }
  const all = (deg: number) => setPages((ps) => ps && ps.map((p) => ({ ...p, rotate: p.rotate + deg })))

  return (
    <Modal
      open={open}
      onClose={onClose}
      wide
      title="Seiten bearbeiten"
      footer={
        <>
          <span className="mr-auto text-xs text-muted">{pages ? `${remaining} von ${pages.length} Seiten bleiben` : ''}</span>
          <Button variant="secondary" onClick={onClose}>
            Abbrechen
          </Button>
          <Button onClick={save} loading={busy} disabled={!changed || remaining === 0}>
            Speichern
          </Button>
        </>
      }
    >
      <div className="mb-3 flex flex-wrap items-center gap-2 text-sm">
        <Button variant="ghost" icon={<RotateCcw className="size-4" />} onClick={() => all(-90)} disabled={!pages}>
          Alle links drehen
        </Button>
        <Button variant="ghost" icon={<RotateCw className="size-4" />} onClick={() => all(90)} disabled={!pages}>
          Alle rechts drehen
        </Button>
        <span className="text-xs text-muted">Ändert das gespeicherte Original. Seiten drehen oder löschen – z. B. leere Rückseiten.</span>
      </div>
      {!pages ? (
        <div className="flex items-center justify-center gap-2 py-16 text-sm text-muted">
          <Loader2 className="size-4 animate-spin" /> Seiten werden geladen …
        </div>
      ) : (
        <div className="grid max-h-[60vh] grid-cols-2 gap-3 overflow-y-auto p-1 sm:grid-cols-3 md:grid-cols-4">
          {pages.map((p) => (
            <div key={p.n} className={cx('group relative rounded-lg border p-2', p.deleted ? 'border-bad/50 bg-bad/5' : 'border-line bg-surface-2/40')}>
              <div className="grid aspect-square place-items-center overflow-hidden">
                <img
                  src={p.thumb}
                  alt={`Seite ${p.n}`}
                  className={cx('max-h-full max-w-full bg-white shadow transition-transform', p.deleted && 'opacity-30 grayscale')}
                  style={{ transform: `rotate(${p.rotate}deg)` }}
                />
              </div>
              <div className="mt-2 flex items-center justify-between gap-1">
                <span className="text-xs text-muted">Seite {p.n}</span>
                <div className="flex gap-0.5">
                  {!p.deleted && (
                    <>
                      <button onClick={() => update(p.n, (x) => ({ ...x, rotate: x.rotate - 90 }))} className="rounded p-1 text-muted hover:bg-surface hover:text-fg" title="Links drehen" aria-label={`Seite ${p.n} links drehen`}>
                        <RotateCcw className="size-4" />
                      </button>
                      <button onClick={() => update(p.n, (x) => ({ ...x, rotate: x.rotate + 90 }))} className="rounded p-1 text-muted hover:bg-surface hover:text-fg" title="Rechts drehen" aria-label={`Seite ${p.n} rechts drehen`}>
                        <RotateCw className="size-4" />
                      </button>
                    </>
                  )}
                  <button
                    onClick={() => update(p.n, (x) => ({ ...x, deleted: !x.deleted }))}
                    className={cx('rounded p-1 hover:bg-surface', p.deleted ? 'text-fg' : 'text-muted hover:text-bad')}
                    title={p.deleted ? 'Wiederherstellen' : 'Seite löschen'}
                    aria-label={p.deleted ? `Seite ${p.n} wiederherstellen` : `Seite ${p.n} löschen`}
                  >
                    {p.deleted ? <Undo2 className="size-4" /> : <Trash2 className="size-4" />}
                  </button>
                </div>
              </div>
            </div>
          ))}
        </div>
      )}
    </Modal>
  )
}

// ---------------------------------------------------------------- Benutzerdefinierte Felder

const fieldCache = new Map<string, Promise<CustomField[]>>()
export function loadFields(spaceId: string, fresh = false) {
  if (fresh || !fieldCache.has(spaceId)) fieldCache.set(spaceId, api<CustomField[]>(`/spaces/${spaceId}/fields`))
  return fieldCache.get(spaceId)!
}

export function useFields(spaceId: string | undefined) {
  const [fields, setFields] = useState<CustomField[]>([])
  const reload = (fresh = true) => spaceId && loadFields(spaceId, fresh).then(setFields).catch(() => {})
  useEffect(() => {
    if (spaceId) loadFields(spaceId).then(setFields).catch(() => {})
  }, [spaceId])
  return { fields, reload }
}

/** Eingabe für einen Feldwert passend zum Typ */
export function FieldInput({ field, value, onChange, disabled }: { field: CustomField; value: string; onChange: (v: string) => void; disabled?: boolean }) {
  switch (field.data_type) {
    case 'boolean':
      return (
        <Select value={value} onChange={(e) => onChange(e.target.value)} disabled={disabled}>
          <option value="">–</option>
          <option value="true">Ja</option>
          <option value="false">Nein</option>
        </Select>
      )
    case 'select':
      return (
        <Select value={value} onChange={(e) => onChange(e.target.value)} disabled={disabled}>
          <option value="">–</option>
          {field.options.map((o) => (
            <option key={o} value={o}>
              {o}
            </option>
          ))}
        </Select>
      )
    case 'date':
      return <Input type="date" value={value} onChange={(e) => onChange(e.target.value)} disabled={disabled} />
    case 'number':
      return <Input inputMode="decimal" value={value} onChange={(e) => onChange(e.target.value)} disabled={disabled} />
    case 'money':
      return (
        <div className="relative">
          <Input inputMode="decimal" value={value.includes('.') && !value.includes(',') ? value.replace('.', ',') : value} onChange={(e) => onChange(e.target.value)} disabled={disabled} className="pr-8" />
          <span className="pointer-events-none absolute right-3 top-1/2 -translate-y-1/2 text-sm text-muted">€</span>
        </div>
      )
    case 'url':
      return (
        <div className="flex gap-2">
          <Input type="url" value={value} onChange={(e) => onChange(e.target.value)} disabled={disabled} placeholder="https://" />
          {/^https?:\/\//.test(value) && (
            <a href={value} target="_blank" rel="noopener noreferrer" className="grid place-items-center rounded-lg border border-line px-3 text-sm text-muted hover:text-fg">
              Öffnen
            </a>
          )}
        </div>
      )
    default:
      return <Input value={value} onChange={(e) => onChange(e.target.value)} disabled={disabled} />
  }
}

/** Feld-Werte eines Dokuments bearbeiten (Liste der hinzugefügten Felder) */
export function CustomFieldsEditor({ fields, values, onChange, canEdit }: { fields: CustomField[]; values: FieldValue[]; onChange: (v: FieldValue[]) => void; canEdit: boolean }) {
  const used = values.map((v) => fields.find((f) => f.id === v.field_id)).filter(Boolean) as CustomField[]
  if (used.length === 0) return null
  const set = (id: string, value: string) => onChange(values.map((v) => (v.field_id === id ? { ...v, value } : v)))
  return (
    <div className="space-y-3">
      {used.map((f) => (
        <Field
          key={f.id}
          label={
            <span className="flex items-center justify-between gap-2">
              {f.name}
              {canEdit && (
                <button type="button" onClick={() => onChange(values.filter((v) => v.field_id !== f.id))} className="text-muted hover:text-bad" title="Feld entfernen" aria-label={`${f.name} entfernen`}>
                  <X className="size-3.5" />
                </button>
              )}
            </span>
          }
        >
          <FieldInput field={f} value={values.find((v) => v.field_id === f.id)?.value ?? ''} onChange={(v) => set(f.id, v)} disabled={!canEdit} />
        </Field>
      ))}
    </div>
  )
}

/** Neues Feld für den Bereich anlegen (aus dem Dokument heraus) */
export function NewFieldModal({ open, onClose, spaceId, onCreated }: { open: boolean; onClose: () => void; spaceId: string; onCreated: (f: CustomField) => void }) {
  const toast = useToast()
  const [name, setName] = useState('')
  const [type, setType] = useState<FieldType>('text')
  const [options, setOptions] = useState('')
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    if (open) {
      setName('')
      setType('text')
      setOptions('')
    }
  }, [open])
  const save = async (e: React.FormEvent) => {
    e.preventDefault()
    setBusy(true)
    try {
      const opts = options.split('\n').map((o) => o.trim()).filter(Boolean)
      const r = await api<{ id: string }>(`/spaces/${spaceId}/fields`, { body: { name, data_type: type, options: opts } })
      await loadFields(spaceId, true)
      onCreated({ id: r.id, name: name.trim(), data_type: type, options: opts })
      onClose()
    } catch (err) {
      toast.error(err)
    } finally {
      setBusy(false)
    }
  }
  return (
    <Modal
      open={open}
      onClose={onClose}
      title="Neues Feld"
      footer={
        <>
          <Button variant="secondary" onClick={onClose}>
            Abbrechen
          </Button>
          <Button type="submit" form="field-form" loading={busy}>
            Anlegen
          </Button>
        </>
      }
    >
      <form id="field-form" onSubmit={save} className="space-y-4">
        <Field label="Name">
          <Input value={name} onChange={(e) => setName(e.target.value)} placeholder="z. B. Rechnungsbetrag, Garantie bis, Ordner-Nr." required autoFocus />
        </Field>
        <Field label="Typ">
          <Select value={type} onChange={(e) => setType(e.target.value as FieldType)}>
            {Object.entries(FIELD_TYPES).map(([k, v]) => (
              <option key={k} value={k}>
                {v}
              </option>
            ))}
          </Select>
        </Field>
        {type === 'select' && (
          <Field label="Auswahlmöglichkeiten" hint="Eine pro Zeile">
            <Textarea rows={4} value={options} onChange={(e) => setOptions(e.target.value)} placeholder={'offen\nbezahlt\nerstattet'} />
          </Field>
        )}
        <p className="text-xs text-muted">Das Feld gilt für alle Dokumente in diesem Bereich.</p>
      </form>
    </Modal>
  )
}

// ---------------------------------------------------------------- Verlauf

const ACTIONS: Record<string, string> = {
  'document.upload': 'Hochgeladen',
  'document.update': 'Angaben geändert',
  'document.view': 'Angesehen',
  'document.download': 'Heruntergeladen',
  'document.delete': 'Gelöscht',
  'document.send': 'Per E-Mail gesendet',
  'document.pages': 'Seiten bearbeitet',
  'document.fields': 'Felder geändert',
  'document.reprocess': 'Neu gelesen',
}

export function HistoryTab({ docId }: { docId: string }) {
  const [rows, setRows] = useState<{ at: string; action: string; detail: string; user: string | null }[] | null>(null)
  const [err, setErr] = useState('')
  const [all, setAll] = useState(false)
  useEffect(() => {
    api<typeof rows>(`/documents/${docId}/history`)
      .then(setRows)
      .catch((e) => setErr(e.status === 403 ? 'Den Verlauf sehen nur Personen, die das Dokument bearbeiten dürfen.' : friendlyError(e)))
  }, [docId])
  if (err) return <p className="px-5 py-4 text-sm text-muted">{err}</p>
  if (!rows) return <p className="px-5 py-4 text-sm text-muted">Lädt …</p>
  // Ansehen ist häufig – standardmäßig zusammenfassen
  const shown = all ? rows : rows.filter((r) => r.action !== 'document.view')
  const views = rows.length - rows.filter((r) => r.action !== 'document.view').length
  return (
    <div className="px-5 py-4">
      {shown.length === 0 && <p className="text-sm text-muted">Noch keine Einträge.</p>}
      <ol className="relative space-y-3 border-l border-line pl-4">
        {shown.map((r, i) => (
          <li key={i} className="text-sm">
            <span className="absolute -left-[5px] mt-1.5 size-2.5 rounded-full border-2 border-surface bg-accent" />
            <div className="font-medium">
              {ACTIONS[r.action] ?? r.action}
              {r.detail && r.action !== 'document.upload' && <span className="font-normal text-muted"> · {r.detail}</span>}
            </div>
            <div className="text-xs text-muted">
              {r.user ?? 'System'} · {fmtDateTime(r.at)}
            </div>
          </li>
        ))}
      </ol>
      {views > 0 && (
        <button onClick={() => setAll(!all)} className="mt-4 text-xs text-muted hover:text-fg">
          {all ? 'Ansehen ausblenden' : `${views}× angesehen – anzeigen`}
        </button>
      )}
    </div>
  )
}

// ---------------------------------------------------------------- Berechtigungen

interface Perms {
  owner: { id: string; name: string } | null
  space: { id: string; name: string; private: boolean }
  my_role: string
  view: { id: string; name: string; role: string }[]
  edit: { id: string; name: string; role: string }[]
}

export function PermissionsTab({ docId, spaces, canMove, spaceId, onMove }: { docId: string; spaces: { id: string; name: string; role: string }[]; canMove: boolean; spaceId: string; onMove: (id: string) => void }) {
  const [p, setP] = useState<Perms | null>(null)
  useEffect(() => {
    api<Perms>(`/documents/${docId}/permissions`).then(setP).catch(() => {})
  }, [docId, spaceId])
  if (!p) return <p className="px-5 py-4 text-sm text-muted">Lädt …</p>
  const people = (list: Perms['view'], empty: string) =>
    list.length === 0 ? (
      <span className="text-sm text-muted">{empty}</span>
    ) : (
      <div className="flex flex-wrap gap-1.5">
        {list.map((m) => (
          <span key={m.id} className="inline-flex items-center gap-1.5 rounded-full border border-line bg-surface-2 px-2.5 py-1 text-xs">
            {m.role === 'owner' && <Crown className="size-3 text-warn" />}
            {m.name}
          </span>
        ))}
      </div>
    )
  const editable = spaces.filter((s) => s.role !== 'viewer')
  return (
    <div className="space-y-5 px-5 py-4 text-sm">
      <div className="grid grid-cols-[110px_minmax(0,1fr)] items-center gap-3">
        <span className="text-muted">Eigentümer</span>
        <span className="font-medium">{p.owner?.name ?? '–'}</span>
        <span className="text-muted">Bereich</span>
        <span className="flex items-center gap-2">
          <span className="font-medium">{p.space.name}</span>
          <Badge tone={p.space.private ? 'neutral' : 'accent'}>{p.space.private ? 'privat' : 'geteilt'}</Badge>
        </span>
      </div>
      <div>
        <h4 className="mb-2 flex items-center gap-2 font-medium">
          <Eye className="size-4 text-muted" /> Anzeigen
        </h4>
        {people([...p.edit, ...p.view], '–')}
      </div>
      <div>
        <h4 className="mb-2 flex items-center gap-2 font-medium">
          <Pencil className="size-4 text-muted" /> Bearbeiten
        </h4>
        {people(p.edit, '–')}
        <p className="mt-1.5 text-xs text-muted">Bearbeiten schließt Anzeigen ein.</p>
      </div>
      {canMove && editable.length > 1 && (
        <Field label="Wer es sieht, ändern" hint="Das Dokument in einen anderen Bereich verschieben – z. B. von „Familie“ nach „Privat“, damit nur du es siehst.">
          <Select value={spaceId} onChange={(e) => onMove(e.target.value)}>
            {editable.map((s) => (
              <option key={s.id} value={s.id}>
                {s.name}
              </option>
            ))}
          </Select>
        </Field>
      )}
      <p className="flex items-start gap-2 rounded-lg bg-surface-2 px-3 py-2.5 text-xs text-muted">
        <Users className="mt-0.5 size-3.5 shrink-0" />
        <span>
          Wer ein Dokument sieht, ergibt sich aus seinem Bereich. Personen einladen oder Rechte ändern:{' '}
          <Link to="/settings?tab=spaces" className="text-accent">
            Bereiche & Teilen
          </Link>
          .
        </span>
      </p>
    </div>
  )
}


