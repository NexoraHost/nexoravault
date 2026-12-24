import { nativeApp } from './native'

// Über „Teilen → NexoraVault“ empfangene Dateien. In der installierten Web-App legt sie der Service
// Worker (public/sw.js) in den Browser-Cache, die Android-App liefert sie selbst aus.

const CACHE = 'nv-share'
/** So lange warten geteilte Dateien höchstens auf ihre Rückfrage (z. B. bis man sich angemeldet hat) */
const MAX_AGE = 15 * 60_000
const MAX_FILES = 500

const expired = (r: Response) => !(Date.now() - Number(r.headers.get('x-time') || 0) < MAX_AGE)

/** Alle wartenden Dateien aus dem Browser löschen (hochgeladen, verworfen, abgemeldet). */
export async function clearShared() {
  if ('caches' in window) await caches.delete(CACHE).catch(() => {})
}

/** Liegen gebliebene Dateien löschen. */
export async function dropOldShared() {
  if (!('caches' in window) || !(await caches.has(CACHE).catch(() => false))) return
  const all = await (await caches.open(CACHE)).matchAll()
  if (all.every(expired)) await clearShared()
}

/** Geteilte Dateien lesen; gelöscht werden sie erst mit `clearShared`. */
export async function readShared(n: number): Promise<File[]> {
  if (!nativeApp && !('caches' in window)) return []
  const cache = nativeApp ? null : await caches.open(CACHE)
  const files: File[] = []
  for (let i = 0; i < Math.min(n, MAX_FILES); i++) {
    // Android-App: liefert die geteilten Dateien selbst unter /__app_shared/<n>
    const r = cache ? await cache.match(`/shared/${i}`) : await fetch(`/__app_shared/${i}`, { cache: 'no-store' }).then((x) => (x.ok ? x : undefined))
    if (!r || (cache && expired(r))) continue
    const blob = await r.blob()
    files.push(new File([blob], decodeURIComponent(r.headers.get('x-name') || `geteilt-${i}`), { type: r.headers.get('x-type') || blob.type }))
  }
  return files
}
