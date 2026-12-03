// Minimaler Service Worker: macht die App installierbar. Dokumente und API-Antworten
// werden bewusst NICHT zwischengespeichert (vertrauliche Daten bleiben nicht im Browser-Cache).
self.addEventListener('install', () => self.skipWaiting())
self.addEventListener('activate', (e) => e.waitUntil(self.clients.claim()))
self.addEventListener('fetch', (e) => {
  const url = new URL(e.request.url)
  // Teilen-Ziel (Android: „Teilen → NexoraVault“): Dateien an die App weiterreichen.
  if (e.request.method === 'POST' && url.pathname === '/share') {
    e.respondWith((async () => {
      const form = await e.request.formData()
      const files = form.getAll('file')
      const cache = await caches.open('nv-share')
      await Promise.all(files.map((f, i) => cache.put(`/shared/${i}`, new Response(f, { headers: { 'x-name': encodeURIComponent(f.name), 'content-type': f.type } }))))
      return Response.redirect('/documents?shared=' + files.length, 303)
    })())
  }
})
