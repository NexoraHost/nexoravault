/** Brücke zur Android-App (`window.NexoraApp`); im Browser `undefined`. */
interface NativeApp {
  version(): string
  server(): string
  changeServer(): void
  saveFile(name: string, type: string, base64: string): void
  /** Eigener Live-Scanner (ab App 0.3.7); Ergebnis kommt als Ereignis `nv-app-scan` mit der Seitenzahl. */
  scanLive?(): void
  /** Handy-Kalender (ab App 0.3.8); Antworten kommen als Ereignis `nv-app-calendar`. */
  calendarStatus?(): string
  calendarSetup?(settings: string): void
  calendarSync?(deadlines: string): void
  calendarDisable?(): void
}

export const nativeApp: NativeApp | undefined = (window as unknown as { NexoraApp?: NativeApp }).NexoraApp
if (nativeApp) document.documentElement.classList.add('nv-app')

/** Die Android-App gibt es über Google Play. */
export const PLAY_URL = 'https://play.google.com/store/apps/details?id=com.nexorahost.nexoravault'

/** Im Browser erzeugte Datei in der App speichern (WebView kann keine blob:-Downloads). */
export async function saveInApp(blob: Blob, name: string) {
  const data: string = await new Promise((resolve, reject) => {
    const r = new FileReader()
    r.onload = () => resolve(String(r.result).split(',')[1] ?? '')
    r.onerror = () => reject(r.error)
    r.readAsDataURL(blob)
  })
  nativeApp?.saveFile(name, blob.type, data)
}

/** Filter für den Handy-Kalender. kinds: „contract“ = Kündigungsfristen aus Verträgen; spaces leer = alle; remind −1 = wie bei der Frist. */
export interface CalSettings {
  kinds: string[]
  spaces: string[]
  remind: number
}
export interface CalStatus {
  enabled: boolean
  permission: boolean
  settings: CalSettings
  last: string
  count?: number
  denied?: boolean
  removed?: boolean
}

export const hasCalendar = !!nativeApp?.calendarStatus

export function calendarStatus(): CalStatus | null {
  try {
    return nativeApp?.calendarStatus ? (JSON.parse(nativeApp.calendarStatus()) as CalStatus) : null
  } catch {
    return null
  }
}

let calTimer: ReturnType<typeof setTimeout> | undefined

async function getJson<T>(path: string): Promise<T> {
  const r = await fetch('/api' + path, { headers: { 'X-NV-Request': '1' }, credentials: 'same-origin' })
  if (!r.ok) throw new Error(`HTTP ${r.status}`)
  return r.json() as Promise<T>
}

type CalContract = {
  id: string
  space_id: string
  title: string
  provider: string
  renewal_mode: string
  remind_days: number
  status: { state: string; anytime?: boolean; cancel_by?: string | null; earliest_end?: string | null }
}

/** Alles für den Kalender: eigene Fristen + Kündigungsfristen/Vertragsenden (wie auf der Fristen-Seite berechnet). */
export async function calendarItems(): Promise<unknown[]> {
  const [deadlines, contracts] = await Promise.all([getJson<Record<string, unknown>[]>('/deadlines'), getJson<CalContract[]>('/contracts')])
  const out: unknown[] = [...deadlines]
  for (const c of contracts) {
    const s = c.status
    if (s.state !== 'active' || s.anytime) continue
    const end = c.renewal_mode === 'none' && s.earliest_end
    const date = end ? s.earliest_end : s.cancel_by
    if (!date) continue
    out.push({
      id: 'c-' + c.id,
      space_id: c.space_id,
      contract_id: c.id,
      kind: 'contract',
      title: end ? `Vertragsende: ${c.title}` : `Kündigungsfrist: ${c.title}`,
      due_date: date,
      remind_days: c.remind_days ?? 14,
      notes: end ? c.provider : `Bis heute kündigen, sonst verlängert sich der Vertrag${c.provider ? ` (${c.provider})` : ''}.`,
      done_at: null,
      in_calendar: true,
    })
  }
  return out
}

/** Fristen in den Handy-Kalender übernehmen (nur wenn eingeschaltet); mehrere Änderungen kurz hintereinander = ein Abgleich. */
export function scheduleCalendarSync(delay = 1500) {
  const st = calendarStatus()
  if (!st?.enabled || !st.permission) return
  clearTimeout(calTimer)
  calTimer = setTimeout(async () => {
    const items = await calendarItems().catch(() => null)
    if (items) nativeApp?.calendarSync?.(JSON.stringify(items))
  }, delay)
}
