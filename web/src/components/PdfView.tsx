import { useCallback, useEffect, useRef, useState } from 'react'
import type { PDFDocumentProxy } from 'pdfjs-dist'
import { ChevronLeft, ChevronRight, X, ZoomIn } from 'lucide-react'
import { Spinner } from '../ui'

const MAX_PAGES = 300

/** pdf.js einmal laden (eigener Teil des Programms, nur wenn ein PDF angezeigt wird). */
export async function openPdf(source: string | ArrayBuffer): Promise<PDFDocumentProxy> {
  const pdfjs = await import('pdfjs-dist')
  const worker = (await import('pdfjs-dist/build/pdf.worker.min.mjs?url')).default
  pdfjs.GlobalWorkerOptions.workerSrc = worker
  const data =
    typeof source === 'string'
      ? await fetch(source, { credentials: 'same-origin' }).then((r) => {
          if (!r.ok) throw new Error(String(r.status))
          return r.arrayBuffer()
        })
      : source.slice(0) // pdf.js übernimmt den Speicher – das Original muss brauchbar bleiben
  return pdfjs.getDocument({ data, isEvalSupported: false }).promise
}

/**
 * Zeigt ein PDF seitenweise an (pdf.js) – funktioniert auch am Handy, wo Browser PDFs nicht
 * einbetten. Gezeichnet wird nur, was gerade im Bild ist (plus etwas Vorlauf): Die erste Seite
 * steht sofort da, auch bei dicken Dokumenten.
 */
export default function PdfView({ url }: { url: string | ArrayBuffer }) {
  const box = useRef<HTMLDivElement>(null)
  const [state, setState] = useState<'loading' | 'done' | 'error'>('loading')
  const [pages, setPages] = useState(0)
  const docRef = useRef<PDFDocumentProxy | null>(null)
  const [zoomPage, setZoomPage] = useState<number | null>(null)

  useEffect(() => {
    let cancelled = false
    let observer: IntersectionObserver | null = null
    let doc: PDFDocumentProxy | null = null
    const el = box.current
    if (!el) return
    el.innerHTML = ''
    setState('loading')
    ;(async () => {
      try {
        doc = await openPdf(url)
        if (cancelled) return
        docRef.current = doc
        setPages(doc.numPages)
        const width = el.clientWidth || 600
        const ratio = Math.min(window.devicePixelRatio || 1, 2)
        // Seitenformat der ersten Seite als Platzhalter für alle (meist gleich groß)
        const first = await doc.getPage(1)
        const base = first.getViewport({ scale: 1 })
        const count = Math.min(doc.numPages, MAX_PAGES)
        const drawn = new Set<number>()
        const draw = async (slot: HTMLDivElement, n: number) => {
          if (drawn.has(n) || !doc || cancelled) return
          drawn.add(n)
          const page = n === 1 ? first : await doc.getPage(n)
          const vb = page.getViewport({ scale: 1 })
          const viewport = page.getViewport({ scale: (width / vb.width) * ratio })
          const canvas = document.createElement('canvas')
          canvas.width = viewport.width
          canvas.height = viewport.height
          canvas.style.width = '100%'
          canvas.className = 'rounded-md bg-white shadow-sm'
          await page.render({ canvasContext: canvas.getContext('2d')!, viewport }).promise
          if (cancelled) return
          slot.style.aspectRatio = ''
          slot.replaceChildren(canvas)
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
        if (!cancelled) setState('done')
      } catch {
        if (!cancelled) setState('error')
      }
    })()
    return () => {
      cancelled = true
      observer?.disconnect()
      docRef.current = null
      setZoomPage(null)
      doc?.destroy()
    }
  }, [url])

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
        <ZoomView doc={docRef.current} page={zoomPage} count={Math.min(pages, MAX_PAGES)} setPage={setZoomPage} onClose={() => setZoomPage(null)} />
      )}
      {pages > MAX_PAGES && <p className="text-center text-xs text-muted">Vorschau zeigt die ersten {MAX_PAGES} von {pages} Seiten.</p>}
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
  }, [page])

  // Nach dem Zoomen schärfer neu zeichnen (gedeckelt, damit Handys nicht überlaufen)
  useEffect(() => {
    const t = setTimeout(() => setSharp(zoom), zoom > sharp ? 250 : 0)
    return () => clearTimeout(t)
  }, [zoom, sharp])

  useEffect(() => {
    let cancelled = false
    ;(async () => {
      const p = await doc.getPage(page)
      if (cancelled || !canvasRef.current || !scroller.current) return
      const vb = p.getViewport({ scale: 1 })
      setAspect(vb.height / vb.width)
      const ratio = Math.min(window.devicePixelRatio || 1, 2)
      const width = Math.min(scroller.current.clientWidth * Math.max(1, sharp) * ratio, 4000)
      const viewport = p.getViewport({ scale: width / vb.width })
      const off = document.createElement('canvas')
      off.width = viewport.width
      off.height = viewport.height
      await p.render({ canvasContext: off.getContext('2d')!, viewport }).promise
      if (cancelled || !canvasRef.current) return
      const c = canvasRef.current
      c.width = off.width
      c.height = off.height
      c.getContext('2d')!.drawImage(off, 0, 0)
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
        <div style={{ width: `${zoom * 100}%` }} className="mx-auto">
          <canvas ref={canvasRef} className="block w-full bg-white" style={{ aspectRatio: `1 / ${aspect}` }} />
        </div>
      </div>
      <p className="nv-safe-bottom py-2 text-center text-[11px] text-white/50">Zwei Finger zum Zoomen · Doppeltipp: vergrößern / ganze Seite</p>
    </div>
  )
}
