import { useCallback, useEffect, useRef, useState } from 'react'
import type { PDFDocumentProxy, PDFPageProxy } from 'pdfjs-dist'
import { ChevronLeft, ChevronRight, X, ZoomIn } from 'lucide-react'
import { Spinner } from '../ui'

const MAX_PAGES = 300

/** Was fehlt, wenn ein Dokument nicht vollständig angezeigt werden konnte. */
export type PdfCheck = { state: 'checking'; page: number; pages: number } | { state: 'ok'; pages: number } | { state: 'bad'; pages: number[] }

/**
 * pdf.js einmal laden (eigener Teil des Programms, nur wenn ein PDF angezeigt wird).
 * Mit `lost` streng: Fehler im PDF brechen die Seite ab, statt Inhalt wegzulassen, und jede fehlende
 * Schrift und jedes fehlende Bild wird gemeldet (Seite 0 = irgendwo im Dokument).
 */
export async function openPdf(source: string | ArrayBuffer, lost?: (page: number) => void): Promise<PDFDocumentProxy> {
  const [pdfjs, { CMapFiles, FontFiles }] = await Promise.all([import('pdfjs-dist'), import('../pdfAssets')])
  const worker = (await import('../pdfWorker.ts?worker&url')).default
  pdfjs.GlobalWorkerOptions.workerSrc = worker
  const data =
    typeof source === 'string'
      ? await fetch(source, { credentials: 'same-origin' }).then((r) => {
          if (!r.ok) throw new Error(String(r.status))
          return r.arrayBuffer()
        })
      : source.slice(0) // pdf.js übernimmt den Speicher – das Original muss brauchbar bleiben
  const params = { data, isEvalSupported: false, CMapReaderFactory: CMapFiles, StandardFontDataFactory: FontFiles }
  if (!lost) return pdfjs.getDocument(params).promise

  const port = new Worker(worker, { type: 'module' })
  try {
    port.addEventListener('message', (e) => e.data?.nvLost && lost(0))
    watchPages(port, lost)
    const broken = new Promise<never>((_, reject) => port.addEventListener('error', () => reject(new Error('pdf.js startet nicht'))))
    const doc = await Promise.race([pdfjs.getDocument({ ...params, stopAtErrors: true, worker: pdfjs.PDFWorker.fromPort({ port }) }).promise, broken])
    broken.catch(() => lost(0))
    const destroy = doc.destroy.bind(doc)
    doc.destroy = () => destroy().finally(() => port.terminate())
    const getPage = doc.getPage.bind(doc)
    doc.getPage = async (n) => {
      const page = await getPage(n)
      watchObjects(page.objs, () => lost(n))
      watchObjects(page.commonObjs, () => lost(0))
      return page
    }
    return doc
  } catch (e) {
    port.terminate()
    throw e
  }
}

const STREAM_ERROR = 5 // StreamKind.ERROR in pdf.js

/**
 * Bricht das Lesen einer Seite mittendrin ab, zeichnet pdf.js nur den Teil davor und meldet trotzdem
 * Erfolg – die Seite wäre halb oder ganz leer. Deshalb hier mitlesen, welche Seite den Fehler hatte.
 */
function watchPages(port: Worker, lost: (page: number) => void) {
  const pages = new Map<number, number>()
  const post = port.postMessage.bind(port) as (message: unknown, transfer?: unknown) => void
  port.postMessage = (message: { action?: string; streamId?: number; data?: { pageIndex: number } }, transfer?: unknown) => {
    if (message?.action === 'GetOperatorList' && message.streamId && message.data) pages.set(message.streamId, message.data.pageIndex + 1)
    post(message, transfer)
  }
  // Vor pdf.js angemeldet: gemeldet, bevor die Seite als gezeichnet gilt
  port.addEventListener('message', ({ data }) => {
    if (data?.stream === STREAM_ERROR && pages.has(data.streamId)) lost(pages.get(data.streamId)!)
  })
}

type PdfObjects = { resolve(id: string, data?: unknown): void; get(id: string, callback?: unknown): unknown }
const watched = new WeakSet<object>()

/** pdf.js liefert für unlesbare Bilder `null` und für unlesbare Schriften einen Fehlertext – und zeichnet sie dann einfach nicht. */
function watchObjects(objs: PdfObjects, lost: () => void) {
  if (watched.has(objs)) return
  watched.add(objs)
  const resolve = objs.resolve.bind(objs)
  const get = objs.get.bind(objs)
  objs.resolve = (id, data) => {
    if (data == null || (typeof data === 'string' && !id.includes('_path_'))) lost()
    resolve(id, data)
  }
  objs.get = (id, callback) => {
    try {
      return get(id, callback)
    } catch (e) {
      lost() // Umriss eines Zeichens fehlt
      throw e
    }
  }
}

/** Zeichengröße für eine gewünschte Breite. Zu große Zeichenflächen bleiben im Browser ohne Fehler leer – deshalb gedeckelt. */
function fitScale(vb: { width: number; height: number }, width: number) {
  return Math.min(width / vb.width, 16_000 / vb.height, Math.sqrt(16e6 / (vb.width * vb.height)))
}

async function renderPage(page: PDFPageProxy, width: number): Promise<HTMLCanvasElement> {
  const viewport = page.getViewport({ scale: fitScale(page.getViewport({ scale: 1 }), width) })
  const canvas = document.createElement('canvas')
  canvas.width = Math.max(1, viewport.width)
  canvas.height = Math.max(1, viewport.height)
  const canvasContext = canvas.getContext('2d')
  if (!canvasContext) throw new Error('Kein Speicher zum Zeichnen')
  await page.render({ canvasContext, viewport }).promise
  return canvas
}

/** Seite nur probeweise zeichnen. Der Speicher der Zeichenfläche wird sofort frei – Handys haben davon wenig. */
async function tryPage(doc: PDFDocumentProxy, n: number) {
  const page = await doc.getPage(n)
  const canvas = await renderPage(page, 300)
  canvas.width = canvas.height = 0
  page.cleanup()
}

/**
 * Lässt sich jede Seite vollständig anzeigen? Gleich streng wie beim Unterschreiben, nur ohne Anzeige.
 * Ergebnis: betroffene Seiten (0 = irgendwo im Dokument). Lässt sich die Datei gar nicht öffnen, wirft es.
 */
export async function checkPdf(source: string, stop: AbortSignal, onPage: (page: number, pages: number) => void): Promise<number[]> {
  const bad = new Set<number>()
  const doc = await openPdf(source, (n) => bad.add(n))
  try {
    for (let i = 1; i <= doc.numPages; i++) {
      if (stop.aborted) break
      onPage(i, doc.numPages)
      await tryPage(doc, i).catch(() => bad.add(i))
    }
  } finally {
    void doc.destroy()
  }
  return [...bad].sort((a, b) => a - b)
}

/** „Seite 3“ oder „Die Seiten 3, 5“ – leer, wenn die Stelle unbekannt ist. */
export function pageNames(pages: number[]) {
  const known = pages.filter((n) => n > 0)
  if (known.length < 2) return known.length ? `Seite ${known[0]}` : ''
  return `Die Seiten ${known.slice(0, 20).join(', ')}${known.length > 20 ? ' …' : ''}`
}

/**
 * Zeigt ein PDF seitenweise an (pdf.js) – funktioniert auch am Handy, wo Browser PDFs nicht
 * einbetten. Gezeichnet wird nur, was gerade im Bild ist (plus etwas Vorlauf): Die erste Seite
 * steht sofort da, auch bei dicken Dokumenten.
 *
 * Mit `onCheck` wird zusätzlich jede Seite einmal probeweise gezeichnet und gemeldet, ob alles
 * angezeigt werden kann – niemand soll etwas unterschreiben, das er nicht sehen konnte.
 */
export default function PdfView({ url, onCheck }: { url: string | ArrayBuffer; onCheck?: (c: PdfCheck) => void }) {
  const box = useRef<HTMLDivElement>(null)
  const [state, setState] = useState<'loading' | 'done' | 'error'>('loading')
  const [pages, setPages] = useState(0)
  const docRef = useRef<PDFDocumentProxy | null>(null)
  const [zoomPage, setZoomPage] = useState<number | null>(null)
  const check = useRef(onCheck)
  check.current = onCheck
  const strict = !!onCheck
  const maxPages = strict ? Infinity : MAX_PAGES

  useEffect(() => {
    let cancelled = false
    const bad = new Set<number>()
    const lost = (n: number) => {
      if (cancelled || bad.has(n)) return
      bad.add(n)
      check.current?.({ state: 'bad', pages: [...bad].sort((a, b) => a - b) })
    }
    let observer: IntersectionObserver | null = null
    let doc: PDFDocumentProxy | null = null
    const el = box.current
    if (!el) return
    el.innerHTML = ''
    setState('loading')
    ;(async () => {
      try {
        doc = await openPdf(url, strict ? lost : undefined)
        if (cancelled) return void doc.destroy()
        docRef.current = doc
        setPages(doc.numPages)
        const width = el.clientWidth || 600
        const ratio = Math.min(window.devicePixelRatio || 1, 2)
        // Seitenformat der ersten Seite als Platzhalter für alle (meist gleich groß)
        const first = await doc.getPage(1)
        const base = first.getViewport({ scale: 1 })
        const count = Math.min(doc.numPages, maxPages)
        const drawn = new Set<number>()
        const draw = async (slot: HTMLDivElement, n: number) => {
          if (drawn.has(n) || !doc || cancelled) return
          drawn.add(n)
          try {
            const canvas = await renderPage(n === 1 ? first : await doc.getPage(n), width * ratio)
            if (cancelled) return
            canvas.style.width = '100%'
            canvas.className = 'rounded-md bg-white shadow-sm'
            slot.style.aspectRatio = ''
            slot.replaceChildren(canvas)
          } catch {
            if (cancelled) return
            lost(n)
            const note = document.createElement('p')
            note.className = 'px-4 py-10 text-center text-sm text-red-700'
            note.textContent = `Seite ${n} ließ sich nicht anzeigen – öffne die Datei, um sie zu sehen.`
            slot.replaceChildren(note)
          }
        }
        observer = new IntersectionObserver(
          (entries) => {
            for (const e of entries) {
              if (e.isIntersecting) {
                const slot = e.target as HTMLDivElement
                observer?.unobserve(slot)
                draw(slot, Number(slot.dataset.page))
              }
            }
          },
          { rootMargin: '600px 0px' },
        )
        for (let i = 1; i <= count; i++) {
          const slot = document.createElement('div')
          slot.dataset.page = String(i)
          slot.className = 'mb-3 cursor-zoom-in rounded-md bg-white/90 shadow-sm'
          // Antippen: Seite groß anzeigen (zoomen mit zwei Fingern oder Doppeltipp)
          slot.addEventListener('click', () => setZoomPage(i))
          slot.style.aspectRatio = `${base.width} / ${base.height}`
          el.appendChild(slot)
          if (i === 1) await draw(slot, 1)
          else observer.observe(slot)
        }
        if (cancelled) return
        setState('done')
        if (!strict) return
        for (let i = 2; i <= count; i++) {
          check.current?.(bad.size ? { state: 'bad', pages: [...bad].sort((a, b) => a - b) } : { state: 'checking', page: i, pages: count })
          try {
            await tryPage(doc, i)
          } catch {
            lost(i)
          }
          if (cancelled) return
        }
        if (!bad.size) check.current?.({ state: 'ok', pages: doc.numPages })
      } catch {
        if (cancelled) return
        lost(0)
        setState('error')
      }
    })()
    return () => {
      cancelled = true
      observer?.disconnect()
      docRef.current = null
      setZoomPage(null)
      doc?.destroy()
    }
  }, [url, strict, maxPages])

  return (
    <div>
      {state === 'loading' && (
        <div className="flex justify-center py-20">
          <Spinner />
        </div>
      )}
      {state === 'error' && <p className="py-10 text-center text-sm text-muted">Vorschau nicht möglich – lade die Datei herunter.</p>}
      {state === 'done' && (
        <p className="mb-2 flex items-center justify-center gap-1.5 text-[11px] text-muted">
          <ZoomIn className="size-3" /> Seite antippen zum Vergrößern
        </p>
      )}
      <div ref={box} />
      {zoomPage !== null && docRef.current && (
        <ZoomView doc={docRef.current} page={zoomPage} count={Math.min(pages, maxPages)} setPage={setZoomPage} onClose={() => setZoomPage(null)} />
      )}
      {pages > maxPages && <p className="text-center text-xs text-muted">Vorschau zeigt die ersten {MAX_PAGES} von {pages} Seiten.</p>}
    </div>
  )
}

/**
 * Seite im Vollbild: zwei Finger zoomen, Doppeltipp wechselt zwischen ganzer Seite und 2,5-fach,
 * mit einem Finger verschieben. Am PC: Strg + Mausrad oder Doppelklick.
 */
function ZoomView({ doc, page, count, setPage, onClose }: { doc: PDFDocumentProxy; page: number; count: number; setPage: (n: number) => void; onClose: () => void }) {
  const scroller = useRef<HTMLDivElement>(null)
  const canvasRef = useRef<HTMLCanvasElement>(null)
  const [zoom, setZoom] = useState(1)
  const [aspect, setAspect] = useState(1.414)
  const [sharp, setSharp] = useState(1) // Zoomstufe, für die zuletzt gezeichnet wurde
  const [failed, setFailed] = useState(false)
  const pinch = useRef<{ d: number; z: number; cx: number; cy: number } | null>(null)
  const lastTap = useRef(0)

  // Zoom um einen Punkt (Bildschirmkoordinaten): dieser Punkt bleibt unter dem Finger
  const zoomAt = useCallback((next: number, cx: number, cy: number) => {
    const el = scroller.current
    if (!el) return
    setZoom((z) => {
      const nz = Math.min(5, Math.max(1, next))
      const r = el.getBoundingClientRect()
      const px = el.scrollLeft + (cx - r.left)
      const py = el.scrollTop + (cy - r.top)
      requestAnimationFrame(() => {
        el.scrollLeft = (px * nz) / z - (cx - r.left)
        el.scrollTop = (py * nz) / z - (cy - r.top)
      })
      return nz
    })
  }, [])

  // Neue Seite: zurück auf ganze Seite
  useEffect(() => {
    setZoom(1)
    setSharp(1)
    // Nie die vorige Seite unter der neuen Seitenzahl stehen lassen
    const c = canvasRef.current
    if (c) c.width = c.height = 1
  }, [page])

  // Nach dem Zoomen schärfer neu zeichnen (gedeckelt, damit Handys nicht überlaufen)
  useEffect(() => {
    const t = setTimeout(() => setSharp(zoom), zoom > sharp ? 250 : 0)
    return () => clearTimeout(t)
  }, [zoom, sharp])

  useEffect(() => {
    let cancelled = false
    setFailed(false)
    ;(async () => {
      try {
        const p = await doc.getPage(page)
        if (cancelled || !scroller.current) return
        const vb = p.getViewport({ scale: 1 })
        setAspect(vb.height / vb.width)
        const ratio = Math.min(window.devicePixelRatio || 1, 2)
        const off = await renderPage(p, Math.min(scroller.current.clientWidth * Math.max(1, sharp) * ratio, 4000))
        if (cancelled || !canvasRef.current) return
        const c = canvasRef.current
        c.width = off.width
        c.height = off.height
        c.getContext('2d')!.drawImage(off, 0, 0)
      } catch {
        if (!cancelled) setFailed(true)
      }
    })()
    return () => {
      cancelled = true
    }
  }, [doc, page, sharp])

  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose()
      if (e.key === 'ArrowRight' && page < count) setPage(page + 1)
      if (e.key === 'ArrowLeft' && page > 1) setPage(page - 1)
    }
    document.addEventListener('keydown', key)
    return () => document.removeEventListener('keydown', key)
  }, [page, count, setPage, onClose])

  const dist = (t: React.TouchList) => Math.hypot(t[0].clientX - t[1].clientX, t[0].clientY - t[1].clientY)
  const onTouchStart = (e: React.TouchEvent) => {
    if (e.touches.length === 2) {
      pinch.current = { d: dist(e.touches), z: zoom, cx: (e.touches[0].clientX + e.touches[1].clientX) / 2, cy: (e.touches[0].clientY + e.touches[1].clientY) / 2 }
    } else if (e.touches.length === 1) {
      const now = Date.now()
      if (now - lastTap.current < 300) {
        const t = e.touches[0]
        zoomAt(zoom > 1.2 ? 1 : 2.5, t.clientX, t.clientY)
        lastTap.current = 0
      } else lastTap.current = now
    }
  }
  const onTouchMove = (e: React.TouchEvent) => {
    const p = pinch.current
    if (p && e.touches.length === 2) zoomAt((p.z * dist(e.touches)) / p.d, p.cx, p.cy)
  }
  const onTouchEnd = (e: React.TouchEvent) => {
    if (e.touches.length < 2) pinch.current = null
  }
  // Strg + Mausrad (eigener Listener: React registriert Mausrad passiv, dann zoomt sonst die ganze Seite)
  const zoomNow = useRef(zoom)
  zoomNow.current = zoom
  useEffect(() => {
    const el = scroller.current
    if (!el) return
    const wheel = (e: WheelEvent) => {
      if (!e.ctrlKey) return
      e.preventDefault()
      zoomAt(zoomNow.current * (e.deltaY < 0 ? 1.15 : 1 / 1.15), e.clientX, e.clientY)
    }
    el.addEventListener('wheel', wheel, { passive: false })
    return () => el.removeEventListener('wheel', wheel)
  }, [zoomAt])

  return (
    <div className="fixed inset-0 z-[60] flex flex-col bg-black text-white">
      <div className="nv-safe-top flex items-center justify-between gap-2 px-3 py-2">
        <button onClick={onClose} className="rounded p-2 hover:bg-white/10" aria-label="Schließen">
          <X className="size-5" />
        </button>
        <span className="text-sm tabular-nums">
          Seite {page} / {count} · {Math.round(zoom * 100)} %
        </span>
        <div className="flex">
          <button onClick={() => setPage(page - 1)} disabled={page <= 1} className="rounded p-2 hover:bg-white/10 disabled:opacity-30" aria-label="Vorherige Seite">
            <ChevronLeft className="size-5" />
          </button>
          <button onClick={() => setPage(page + 1)} disabled={page >= count} className="rounded p-2 hover:bg-white/10 disabled:opacity-30" aria-label="Nächste Seite">
            <ChevronRight className="size-5" />
          </button>
        </div>
      </div>
      <div
        ref={scroller}
        className="min-h-0 flex-1 overflow-auto overscroll-contain"
        style={{ touchAction: 'pan-x pan-y' }}
        onTouchStart={onTouchStart}
        onTouchMove={onTouchMove}
        onTouchEnd={onTouchEnd}
        onDoubleClick={(e) => zoomAt(zoom > 1.2 ? 1 : 2.5, e.clientX, e.clientY)}
      >
        {failed && <p className="px-4 py-10 text-center text-sm">Seite {page} ließ sich nicht anzeigen – öffne die Datei, um sie zu sehen.</p>}
        <div hidden={failed} style={{ width: `${zoom * 100}%` }} className="mx-auto">
          <canvas ref={canvasRef} className="block w-full bg-white" style={{ aspectRatio: `1 / ${aspect}` }} />
        </div>
      </div>
      <p className="nv-safe-bottom py-2 text-center text-[11px] text-white/50">Zwei Finger zum Zoomen · Doppeltipp: vergrößern / ganze Seite</p>
    </div>
  )
}
