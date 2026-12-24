// Minimaler Service Worker: macht die App installierbar. Dokumente und API-Antworten
// werden bewusst NICHT zwischengespeichert (vertrauliche Daten bleiben nicht im Browser-Cache).
self.addEventListener('install', () => self.skipWaiting())
self.addEventListener('activate', (e) => e.waitUntil(self.clients.claim()))
self.addEventListener('fetch', (e) => {
  const url = new URL(e.request.url)
  // Teilen-Ziel (Android: „Teilen → NexoraVault“): Dateien an die App weiterreichen.
  // Das kann auch eine fremde Webseite auslösen – hochgeladen wird deshalb erst nach Rückfrage
  // (SharedFiles in app.tsx). Dort und in shared.ts werden die Dateien auch wieder gelöscht.
  if (e.request.method === 'POST' && url.pathname === '/share') {
    e.respondWith((async () => {
      const form = await e.request.formData()
      const files = form.getAll('file').filter((f) => typeof f !== 'string')
      await caches.delete('nv-share')
      const cache = await caches.open('nv-share')
      const time = String(Date.now())
      await Promise.all(files.map((f, i) => cache.put(`/shared/${i}`, new Response(f, { headers: { 'x-name': encodeURIComponent(f.name), 'x-time': time, 'content-type': f.type } }))))
      return Response.redirect('/documents?shared=' + files.length, 303)
    })())
  }
})
