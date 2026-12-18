/** Brücke zur Android-App (`window.NexoraApp`); im Browser `undefined`. */
interface NativeApp {
  version(): string
  server(): string
  changeServer(): void
  saveFile(name: string, type: string, base64: string): void
  /** Eigener Live-Scanner (ab App 0.3.7); Ergebnis kommt als Ereignis `nv-app-scan` mit der Seitenzahl. */
  scanLive?(): void
}

export const nativeApp: NativeApp | undefined = (window as unknown as { NexoraApp?: NativeApp }).NexoraApp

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
