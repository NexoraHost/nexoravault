// Schlanker API-Client. Ändernde Anfragen tragen den CSRF-Header `X-NV-Request`.

export class ApiError extends Error {
  status: number
  constructor(status: number, message: string) {
    super(message)
    this.status = status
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
  const res = await fetch('/api' + path, { method: opts.method ?? (body ? 'POST' : 'GET'), headers, body, credentials: 'same-origin' })
  if (res.status === 401 && !path.startsWith('/auth/') && path !== '/me') onUnauthorized()
  const text = await res.text()
  const data = text ? JSON.parse(text) : null
  if (!res.ok) throw new ApiError(res.status, data?.error ?? `Fehler ${res.status}`)
  return data as T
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
      else reject(new ApiError(xhr.status, data?.error ?? (xhr.status === 413 ? 'Datei zu groß' : `Fehler ${xhr.status}`)))
    }
    xhr.onerror = () => reject(new ApiError(0, 'Verbindung unterbrochen'))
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
  has_calendar: boolean
}

export interface Space {
  id: string
  name: string
  role: Role
  members: number
  documents: number
}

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
}

export interface SpaceMeta {
  tags: MetaItem[]
  correspondents: MetaItem[]
  types: MetaItem[]
}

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
}

export interface DocDetail {
  document: {
    id: string
    space_id: string
    title: string
    correspondent_id: string | null
    doc_type_id: string | null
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
  }
  /** Automatisch erkannte Angaben (null = nichts erkannt oder abgeschaltet) */
  extracted: Extracted | null
  /** Fast gleiches, älteres Dokument (derselbe Brief zweimal gescannt?) */
  similar: { id: string; title: string; doc_date: string | null } | null
  tag_ids: string[]
  role: Role
  contracts: { id: string; title: string }[]
  deadlines: { id: string; title: string; due_date: string; done_at: string | null }[]
}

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
  tools?: { ocrmypdf: boolean; tesseract: boolean; pdftoppm: boolean }
  /** Dateien und Datenbank verschlüsselt gespeichert */
  encrypted?: boolean
  /** Admin hat den Notfall-Schlüssel noch nicht gesichert */
  key_backup_needed?: boolean
}

export interface Extracted {
  kind?: 'invoice' | 'contract'
  amount_cents?: number
  amount_label?: string
  due_date?: string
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
}

export interface Notice {
  key: string
  kind: 'missing' | 'price' | 'similar'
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
  power: 'auto' | 'eco' | 'normal'
  ocr_night: boolean
}

export interface FeatureInfo {
  features: Features
  machine: { memory_mb: number; cpus: number; power: 'eco' | 'normal'; workers: number }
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

/** Datei per POST holen und herunterladen (z. B. Kündigungsschreiben als PDF) */
export async function downloadPost(path: string, body: unknown, fallbackName: string) {
  const res = await fetch('/api' + path, { method: 'POST', headers: { 'X-NV-Request': '1', 'Content-Type': 'application/json' }, body: JSON.stringify(body), credentials: 'same-origin' })
  if (!res.ok) {
    const data = await res.json().catch(() => null)
    throw new ApiError(res.status, data?.error ?? `Fehler ${res.status}`)
  }
  const blob = await res.blob()
  const name = /filename="([^"]+)"/.exec(res.headers.get('Content-Disposition') ?? '')?.[1] ?? fallbackName
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = url
  a.download = name
  a.click()
  setTimeout(() => URL.revokeObjectURL(url), 10_000)
}
