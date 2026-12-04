import { useEffect, useRef, useState } from 'react'
import type { PDFDocumentProxy } from 'pdfjs-dist'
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
      : source
  return pdfjs.getDocument({ data, isEvalSupported: false }).promise
}

/**
 * Zeigt ein PDF seitenweise an (pdf.js) – funktioniert auch am Handy, wo Browser PDFs nicht
 * einbetten. Gezeichnet wird nur, was gerade im Bild ist (plus etwas Vorlauf): Die erste Seite
 * steht sofort da, auch bei dicken Dokumenten.
 */
export default function PdfView({ url }: { url: string }) {
  const box = useRef<HTMLDivElement>(null)
  const [state, setState] = useState<'loading' | 'done' | 'error'>('loading')
  const [pages, setPages] = useState(0)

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
          slot.className = 'mb-3 rounded-md bg-white/90 shadow-sm'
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
      <div ref={box} />
      {pages > MAX_PAGES && <p className="text-center text-xs text-muted">Vorschau zeigt die ersten {MAX_PAGES} von {pages} Seiten.</p>}
    </div>
  )
}
