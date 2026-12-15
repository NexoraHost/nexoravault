/** Brücke zur Android-App (`window.NexoraApp`); im Browser `undefined`. */
interface NativeApp {
  version(): string
  server(): string
  changeServer(): void
  saveFile(name: string, type: string, base64: string): void
}

export const nativeApp: NativeApp | undefined = (window as unknown as { NexoraApp?: NativeApp }).NexoraApp

/** Download der aktuellen Android-App (aus dem neuesten GitHub-Release). */
export const APK_URL = 'https://github.com/NexoraHost/nexoravault/releases/latest/download/nexoravault.apk'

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
