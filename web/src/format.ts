export function fmtDate(d: string | null | undefined): string {
  if (!d) return '–'
  const [y, m, day] = d.slice(0, 10).split('-')
  return `${day}.${m}.${y}`
}

/** „gerade eben“, „vor 3 Std.“, „vor 2 Tagen“ – für Zeitstempel (ISO, UTC) */
export function fmtAgo(d: string | null | undefined): string {
  if (!d) return '–'
  const s = (Date.now() - new Date(d).getTime()) / 1000
  if (!isFinite(s)) return '–'
  if (s < 90) return 'gerade eben'
  if (s < 3600) return `vor ${Math.round(s / 60)} Min.`
  if (s < 86400) return `vor ${Math.round(s / 3600)} Std.`
  const days = Math.round(s / 86400)
  return days === 1 ? 'gestern' : `vor ${days} Tagen`
}

export function fmtMoney(cents: number): string {
  return (cents / 100).toLocaleString('de-DE', { style: 'currency', currency: 'EUR' })
}

export function fmtSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`
}

/** Tage von heute bis zum Datum (negativ = vorbei). */
export function daysUntil(d: string): number {
  const today = new Date()
  today.setHours(0, 0, 0, 0)
  const target = new Date(d.slice(0, 10) + 'T00:00:00')
  return Math.round((target.getTime() - today.getTime()) / 86400000)
}

export function relDays(d: string): string {
  const n = daysUntil(d)
  if (n === 0) return 'heute'
  if (n === 1) return 'morgen'
  if (n === -1) return 'gestern'
  if (n < 0) return `vor ${-n} Tagen`
  if (n < 60) return `in ${n} Tagen`
  return `in ${Math.round(n / 30)} Monaten`
}

export const CATEGORIES: Record<string, string> = {
  'strom-gas': 'Strom & Gas',
  'internet-telefon': 'Internet & Telefon',
  mobilfunk: 'Mobilfunk',
  versicherung: 'Versicherung',
  streaming: 'Streaming',
  software: 'Software & Apps',
  fitness: 'Fitness & Sport',
  miete: 'Miete & Wohnen',
  kredit: 'Kredit & Finanzen',
  auto: 'Auto & Mobilität',
  zeitung: 'Zeitung & Magazine',
  verein: 'Verein & Mitgliedschaft',
  sonstiges: 'Sonstiges',
}

export const INTERVALS: Record<string, string> = {
  monthly: 'monatlich',
  quarterly: 'vierteljährlich',
  halfyearly: 'halbjährlich',
  yearly: 'jährlich',
  once: 'einmalig',
  none: 'kostenlos',
}

export const DEADLINE_KINDS: Record<string, string> = {
  payment: 'Zahlung',
  warranty: 'Garantie',
  renewal: 'Verlängerung / Ablauf',
  tax: 'Steuer & Behörde',
  other: 'Sonstiges',
}
