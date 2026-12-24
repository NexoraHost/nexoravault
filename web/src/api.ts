import { scheduleCalendarSync } from './native'
import { nativeApp, saveInApp } from './native'
// Schlanker API-Client. Ändernde Anfragen tragen den CSRF-Header `X-NV-Request`.

export class ApiError extends Error {
  status: number
  constructor(status: number, message: string) {
    super(message)
    this.status = status
  }
}

/** Verständlicher Text, wenn der Server keinen eigenen Fehlertext mitschickt */
export function statusText(status: number): string {
  if (status === 0) return 'Keine Verbindung zum Server. Prüfe deine Internetverbindung und versuche es noch einmal.'
  if (status === 401) return 'Du bist nicht mehr angemeldet. Bitte melde dich neu an.'
  if (status === 403) return 'Dafür fehlen dir die Rechte.'
  if (status === 404) return 'Das gibt es nicht mehr – vielleicht wurde es gelöscht. Lade die Seite neu.'
  if (status === 413) return 'Das ist zu groß für den Server.'
  if (status === 429) return 'Zu viele Versuche. Warte kurz und versuche es dann noch einmal.'
  if (status === 400 || status === 422) return 'Die Eingabe wurde nicht angenommen. Lade die Seite neu und versuche es noch einmal.'
  if (status === 502 || status === 503 || status === 504) return 'Der Server ist gerade nicht erreichbar – vielleicht startet er neu. Versuche es gleich noch einmal.'
  if (status >= 500) return 'Auf dem Server ist etwas schiefgelaufen. Versuche es noch einmal – wenn es wieder passiert, sag dem Administrator Bescheid.'
  return 'Etwas ist schiefgelaufen. Bitte versuche es noch einmal.'
}

/** Fehlertext aus der Antwort – nur wenn es wirklich unser JSON ist, sonst Klartext nach Status */
function errorOf(status: number, text: string): string {
  try {
    const d = JSON.parse(text)
    if (d && typeof d.error === 'string' && d.error) return d.error
  } catch {
    /* HTML-Fehlerseite eines Proxys o. ä. */
  }
  return statusText(status)
}

async function send(url: string, init: RequestInit): Promise<Response> {
  try {
    return await fetch(url, init)
  } catch {
    // „Failed to fetch“ / „NetworkError …“ / „Load failed“
    throw new ApiError(0, statusText(0))
  }
}

let onUnauthorized: () => void = () => {}
export function setUnauthorizedHandler(fn: () => void) {
  onUnauthorized = fn
}

export async function api<T = unknown>(path: string, opts: { method?: string; body?: unknown; form?: FormData } = {}): Promise<T> {
  const headers: Record<string, string> = { 'X-NV-Request': '1' }
  let body: BodyInit | undefined
  if (opts.form) body = opts.form
  else if (opts.body !== undefined) {
    headers['Content-Type'] = 'application/json'
    body = JSON.stringify(opts.body)
  }
  const res = await send('/api' + path, { method: opts.method ?? (body ? 'POST' : 'GET'), headers, body, credentials: 'same-origin' })
  if (res.status === 401 && !path.startsWith('/auth/') && path !== '/me') onUnauthorized()
  const text = await res.text().catch(() => '')
  if (!res.ok) throw new ApiError(res.status, errorOf(res.status, text))
  // Fristen/Verträge geändert → Handy-Kalender nachziehen (nur in der App, nur wenn eingeschaltet)
  if (res.ok && (opts.method ?? (body ? 'POST' : 'GET')) !== 'GET' && /^\/(deadlines|contracts|documents|spaces)/.test(path)) scheduleCalendarSync()
  try {
    return (text ? JSON.parse(text) : null) as T
  } catch {
    throw new ApiError(res.status, statusText(502))
  }
}

/** Upload mit Fortschritt (fetch kann das nicht). */
export function upload(spaceId: string, files: File[], onProgress?: (pct: number) => void): Promise<{ files: { name: string; id: string; duplicate: boolean }[] }> {
  return new Promise((resolve, reject) => {
    const form = new FormData()
    form.append('space_id', spaceId)
    files.forEach((f) => form.append('file', f, f.name))
    const xhr = new XMLHttpRequest()
    xhr.open('POST', '/api/documents')
    xhr.setRequestHeader('X-NV-Request', '1')
    xhr.upload.onprogress = (e) => e.lengthComputable && onProgress?.(Math.round((e.loaded / e.total) * 100))
    xhr.onload = () => {
      let data: { error?: string } | null = null
      try {
        data = JSON.parse(xhr.responseText)
      } catch {
        /* leer */
      }
      if (xhr.status >= 200 && xhr.status < 300) resolve(data as never)
      else reject(new ApiError(xhr.status, data?.error ?? (xhr.status === 413 ? 'Die Datei ist zu groß für den Server.' : statusText(xhr.status))))
    }
    xhr.onerror = () => reject(new ApiError(0, 'Das Hochladen wurde unterbrochen. Prüfe deine Verbindung und versuche es noch einmal.'))
    xhr.send(form)
  })
}

export type Role = 'owner' | 'editor' | 'viewer'

export interface Me {
  id: string
  username: string
  email: string
  display_name: string
  full_name: string
  address: string
  is_admin: boolean
  notify_email: boolean
  two_factor: boolean
  has_calendar: boolean
  calendar: { created_at: string | null; last_fetch: string | null; client: string } | null
}

export interface Space {
  id: string
  name: string
  role: Role
  members: number
  documents: number
  /** Ablage-Ordner mit sprechenden Dateinamen */
  mirror: boolean
  mirror_template: string
  /** Was in diesem Bereich automatisch zugeordnet wird (sonst nur manuell) */
  auto_tags: boolean
  auto_correspondents: boolean
  auto_types: boolean
  auto_paths: boolean
  /** Von jemand anderem hinzugefügt – nie von selbst als Ziel nehmen */
  invited?: boolean
}

/** Bereich in einer Auswahl: fremde erkennbar machen, sie können wie der eigene heißen */
export const spaceLabel = (s: Pick<Space, 'name' | 'invited'>) => (s.invited ? `${s.name} (geteilt)` : s.name)

export type MatchAlgo = 'none' | 'any' | 'all' | 'literal' | 'regex' | 'fuzzy' | 'auto'

export interface MetaItem {
  id: string
  name: string
  color: string | null
  documents: number
  match_algo: MatchAlgo
  match_text: string
  match_insensitive: boolean
  is_inbox: boolean
  /** nur Speicherpfade: Vorlage */
  path: string | null
}

export interface SpaceMeta {
  tags: MetaItem[]
  correspondents: MetaItem[]
  types: MetaItem[]
  paths: MetaItem[]
}

export type MetaKind = 'tags' | 'correspondents' | 'types' | 'paths'

export interface DocRow {
  id: string
  space_id: string
  space_name: string
  title: string
  correspondent_id: string | null
  correspondent: string | null
  doc_type_id: string | null
  doc_type: string | null
  doc_date: string | null
  added_at: string
  original_name: string
  mime: string
  size: number
  has_thumb: boolean
  status: 'pending' | 'processing' | 'done' | 'failed'
  tag_ids: string | null
  snippet: string | null
  storage_path_id: string | null
  storage_path: string | null
  notes: string
  /** Erkannte Zeichen */
  chars: number
  /** Fertig, aber mit Hinweis (z. B. kein Text erkannt) */
  has_note: boolean
}

export interface DocDetail {
  document: {
    id: string
    space_id: string
    title: string
    correspondent_id: string | null
    doc_type_id: string | null
    storage_path_id: string | null
    doc_date: string | null
    added_at: string
    updated_at: string
    original_name: string
    mime: string
    size: number
    has_archive: boolean
    has_thumb: boolean
    content: string
    status: DocRow['status']
    error: string
    notes: string
    source: string
    /** Sparmodus: Texterkennung folgt nachts */
    needs_ocr: boolean
    /** Vorheriger Titel, wenn der jetzige automatisch vergeben wurde */
    title_before?: string | null
  }
  /** Automatisch erkannte Angaben (null = nichts erkannt oder abgeschaltet) */
  extracted: Extracted | null
  /** Fast gleiches, älteres Dokument (derselbe Brief zweimal gescannt?) */
  similar: { id: string; title: string; doc_date: string | null; percent: number } | null
  /** Pfad im Ablage-Ordner (wenn eingeschaltet) */
  mirror_path: string | null
  /** Kam per Post (gescannt): muss das Original aufbewahrt werden? keep = Grund, null = Papier kann weg */
  paper?: { keep: string | null } | null
  tag_ids: string[]
  role: Role
  contracts: { id: string; title: string }[]
  deadlines: { id: string; title: string; due_date: string; done_at: string | null }[]
  custom_fields: FieldValue[]
  /** Wer das Dokument hinzugefügt hat */
  owner: string | null
  sha256: string
}

export type FieldType = 'text' | 'number' | 'money' | 'date' | 'boolean' | 'url' | 'select'
export interface CustomField {
  id: string
  name: string
  data_type: FieldType
  options: string[]
}
export interface FieldValue {
  field_id: string
  value: string
}
export const FIELD_TYPES: Record<FieldType, string> = { text: 'Text', number: 'Zahl', money: 'Geldbetrag', date: 'Datum', boolean: 'Ja/Nein', url: 'Link', select: 'Auswahl' }

export interface ContractStatus {
  state: 'active' | 'cancelled' | 'ended' | 'unknown'
  cancel_by: string | null
  earliest_end: string | null
  anytime: boolean
}

export interface Contract {
  id: string
  space_id: string
  title: string
  provider: string
  provider_address: string
  category: string
  contract_number: string
  customer_number: string
  amount_cents: number
  billing_interval: 'monthly' | 'quarterly' | 'halfyearly' | 'yearly' | 'once' | 'none'
  start_date: string | null
  initial_term_months: number
  renewal_mode: 'none' | 'renew' | 'open'
  renewal_months: number
  notice_value: number
  notice_unit: 'days' | 'weeks' | 'months'
  cancelled_on: string | null
  ends_on: string | null
  remind_days: number
  notes: string
  status: ContractStatus
  monthly_cents: number
  role?: Role
  documents?: { id: string; title: string; doc_date: string | null; has_thumb: boolean }[]
}

export interface Deadline {
  id: string
  space_id: string
  title: string
  kind: 'payment' | 'warranty' | 'renewal' | 'tax' | 'other'
  due_date: string
  remind_days: number
  done_at: string | null
  document_id: string | null
  document_title: string | null
  contract_id: string | null
  notes: string
  in_calendar: boolean
}

export interface Upcoming {
  kind: 'deadline' | 'contract'
  id: string
  space_id: string
  title: string
  date: string
  remind_days: number
  detail: string
}

export interface Overview {
  today: string
  upcoming: Upcoming[]
  costs: { monthly_cents: number; yearly_cents: number; categories: { category: string; monthly_cents: number }[] }
  contracts_active: number
  documents: { total: number; processing: number; failed: number }
  recent: { id: string; title: string; doc_date: string | null; has_thumb: boolean; mime: string }[]
}

export interface Status {
  name: string
  /** nur für Angemeldete */
  version?: string
  setup_needed: boolean
  /** nur für Angemeldete */
  tools?: { ocrmypdf: boolean; tesseract: boolean; pdftoppm: boolean; pdftotext?: boolean }
  /** Ablage-Ordner möglich (nur ohne Verschlüsselung); Ort nur für Admins */
  ablage?: { available: boolean; dir: string | null }
  /** Dateien und Datenbank verschlüsselt gespeichert */
  encrypted?: boolean
  /** Admin hat den Notfall-Schlüssel noch nicht gesichert */
  key_backup_needed?: boolean
  /** E-Mail-Versand eingerichtet (Dokumente senden, Erinnerungen) */
  mail?: boolean
  /** Zeitzone des Servers, z. B. „Europe/Berlin“ */
  timezone?: string
  /** false = Server hat keine Zeitzone gesetzt (läuft auf UTC) */
  timezone_set?: boolean
}

export interface Stats {
  total: number
  size: number
  chars: number
  no_text: number
  pending: number
  failed: number
  with_sender: number
  with_type: number
  this_month: number
  kinds: { kind: string; count: number; size: number }[]
  senders: { name: string; count: number }[]
  types: { name: string; count: number }[]
  /** prev = derselbe Monat ein Jahr davor */
  months: { month: string; count: number; prev: number }[]
  years: { year: string; count: number }[]
  /** dieses Jahr bis heute und derselbe Zeitraum im Vorjahr */
  ytd: { count: number; prev: number }
}

export interface Extracted {
  kind?: 'invoice' | 'contract'
  amount_cents?: number
  amount_label?: string
  due_date?: string
  /** Art der Frist */
  due_kind?: 'payment' | 'debit' | 'objection' | 'reply'
  iban?: string
  invoice_number?: string
  customer_number?: string
  contract_number?: string
  start_date?: string
  term_months?: number
  notice_value?: number
  notice_unit?: 'days' | 'weeks' | 'months'
  renewal_months?: number
  renewal_open?: boolean
  interval?: 'monthly' | 'quarterly' | 'halfyearly' | 'yearly'
  category?: string
  end_date?: string
  paid?: boolean
  action?: 'sign' | 'submit' | 'reply' | 'appointment'
  action_date?: string
  action_hint?: string
}

export interface Suggestion {
  key: string
  kind: 'contract' | 'contract_link' | 'contract_cancel' | 'task'
  space_id: string
  document_id: string
  document_title: string
  title: string
  detail: string
  date: string | null
  contract_id?: string
  more_documents: number
  draft: Record<string, unknown>
}

export interface Notice {
  key: string
  kind: 'missing' | 'price' | 'similar' | 'contract_price'
  space_id: string
  title: string
  detail: string
  document_id: string
  date: string
}

export interface Features {
  extract: boolean
  missing: boolean
  price: boolean
  similar: boolean
  tax: boolean
  digest: boolean
  letter_pdf: boolean
  mail_import: boolean
  suggest: boolean
  update_check: boolean
  auto_detect: boolean
  auto_contract: boolean
  doc_types: boolean
  paper: boolean
  power: 'auto' | 'eco' | 'normal'
  /** always | window | idle | window_or_idle */
  ocr_schedule: 'always' | 'window' | 'idle' | 'window_or_idle'
  ocr_from: number
  ocr_to: number
  ocr_idle_percent: number
  ocr_max_wait_hours: number
  /** Archivfassung als PDF/A (wie Paperless) */
  pdfa: boolean
  /** Nichtssagende Titel durch passende ersetzen */
  auto_title: boolean
  /** Auch PDFs mit vorhandenem Text selbst neu lesen */
  ocr_redo: boolean
  /** Zusatzmodul „Verträge unterschreiben“ */
  sign: boolean
}

export interface FeatureInfo {
  features: Features
  /** machine und ocr nur für Administratoren; Zahlen sonst nur aus den eigenen Bereichen */
  machine: { memory_mb: number; cpus: number; power: 'eco' | 'normal'; workers: number }
  ocr: { busy_percent: number; allowed_now: boolean; waiting: number }
  pdfa: { available: boolean; open: number; queued: number }
  reread: { total: number; queued: number }
}

let featureCache: Promise<FeatureInfo> | null = null
/** Welche Funktionen an sind (einmal laden, nach Änderung neu) */
export function loadFeatures(force = false): Promise<FeatureInfo> {
  if (!featureCache || force)
    featureCache = api<FeatureInfo>('/settings/features').catch((e) => {
      featureCache = null
      throw e
    })
  return featureCache
}

/** Vorlage des Moduls „Verträge unterschreiben“ */
export interface SignTemplate {
  id: string
  space_id: string
  title: string
  kind: 'text' | 'pdf'
  body: string
  message: string
  days: number
  sent: number
  /** Felder, die beim Verschicken ausgefüllt werden */
  fields: string[]
  /** So viele Personen sieht der Text mindestens vor */
  people: number
}

/** Datei per POST holen (z. B. Vorschau) */
export async function postBuffer(path: string, body: unknown): Promise<ArrayBuffer> {
  const res = await send('/api' + path, { method: 'POST', headers: { 'X-NV-Request': '1', 'Content-Type': 'application/json' }, body: JSON.stringify(body), credentials: 'same-origin' })
  if (!res.ok) throw new ApiError(res.status, errorOf(res.status, await res.text().catch(() => '')))
  return res.arrayBuffer()
}

/** Datei per POST holen und herunterladen (z. B. Kündigungsschreiben als PDF) */
export async function downloadPost(path: string, body: unknown, fallbackName: string) {
  const res = await send('/api' + path, { method: 'POST', headers: { 'X-NV-Request': '1', 'Content-Type': 'application/json' }, body: JSON.stringify(body), credentials: 'same-origin' })
  if (!res.ok) throw new ApiError(res.status, errorOf(res.status, await res.text().catch(() => '')))
  const blob = await res.blob()
  const name = /filename="([^"]+)"/.exec(res.headers.get('Content-Disposition') ?? '')?.[1] ?? fallbackName
  if (nativeApp) return saveInApp(blob, name)
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = url
  a.download = name
  a.click()
  setTimeout(() => URL.revokeObjectURL(url), 10_000)
}

export interface SavedView {
  id: string
  name: string
  /** Filter als URL-Parameter der Dokumentenliste */
  query: string
  on_overview: boolean
  in_sidebar: boolean
  position: number
}

let viewCache: Promise<SavedView[]> | null = null
const viewListeners = new Set<() => void>()
export function loadViews(force = false): Promise<SavedView[]> {
  if (!viewCache || force)
    viewCache = api<SavedView[]>('/views').catch((e) => {
      viewCache = null
      throw e
    })
  return viewCache
}
/** Nach Änderungen: alle Anzeigen (Seitenleiste, Übersicht) neu laden */
export function viewsChanged() {
  viewCache = null
  viewListeners.forEach((f) => f())
}
export function onViewsChanged(f: () => void) {
  viewListeners.add(f)
  return () => {
    viewListeners.delete(f)
  }
}

export interface MailRule {
  id: string
  account_id: string
  name: string
  position: number
  enabled: boolean
  folder: string
  max_age_days: number
  only_unseen: boolean
  filter_from: string
  filter_to: string
  filter_subject: string
  filter_body: string
  filter_filename: string
  consume: 'attachments' | 'mail' | 'both'
  space_id: string
  title_from: 'subject' | 'filename'
  correspondent_mode: 'none' | 'sender' | 'fixed'
  correspondent_id: string | null
  doc_type_id: string | null
  storage_path_id: string | null
  /** Komma-Liste */
  tag_ids: string
  action: 'none' | 'seen' | 'flag' | 'move' | 'delete'
  action_folder: string
  /** Ausschlüsse, Komma = oder */
  exclude_from: string
  exclude_subject: string
  /** pdf,image,office */
  file_types: string
}

export interface MailPreview {
  total: number
  shown: number
  would: number
  documents: number
  mails: { subject: string; from: string; date: string; reason: string; files: { name: string; title: string; size: number }[] }[]
}

export interface MailAccount {
  id: string
  name: string
  host: string
  port: number
  security: 'tls' | 'starttls'
  username: string
  has_password: boolean
  enabled: boolean
  interval_min: number
  last_check: string | null
  last_error: string
  rules: MailRule[]
}

export interface MailImport {
  enabled: boolean
  accounts: MailAccount[]
  recent: { account_id: string; subject: string; sender: string; status: 'done' | 'failed'; documents: number; error: string; processed_at: string; rule: string | null }[]
}
