import { useEffect, useRef, useState } from 'react'
import { Spinner } from '../ui'

const MAX_PAGES = 40

/** Zeigt ein PDF seitenweise an (pdf.js) – funktioniert auch am Handy, wo Browser PDFs nicht einbetten. */
export default function PdfView({ url }: { url: string }) {
  const box = useRef<HTMLDivElement>(null)
  const [state, setState] = useState<'loading' | 'done' | 'error'>('loading')
  const [pages, setPages] = useState(0)

  useEffect(() => {
    let cancelled = false
    const el = box.current
    if (!el) return
    el.innerHTML = ''
    setState('loading')
    ;(async () => {
      try {
        const pdfjs = await import('pdfjs-dist')
        const worker = (await import('pdfjs-dist/build/pdf.worker.min.mjs?url')).default
        pdfjs.GlobalWorkerOptions.workerSrc = worker
        const data = await fetch(url, { credentials: 'same-origin' }).then((r) => {
          if (!r.ok) throw new Error(String(r.status))
          return r.arrayBuffer()
        })
        const doc = await pdfjs.getDocument({ data, isEvalSupported: false }).promise
        if (cancelled) return
        setPages(doc.numPages)
        const width = el.clientWidth || 600
        const ratio = Math.min(window.devicePixelRatio || 1, 2)
        for (let i = 1; i <= Math.min(doc.numPages, MAX_PAGES); i++) {
          const page = await doc.getPage(i)
          if (cancelled) return
          const base = page.getViewport({ scale: 1 })
          const viewport = page.getViewport({ scale: (width / base.width) * ratio })
          const canvas = document.createElement('canvas')
          canvas.width = viewport.width
          canvas.height = viewport.height
          canvas.style.width = '100%'
          canvas.className = 'mb-3 rounded-md bg-white shadow-sm'
          el.appendChild(canvas)
          await page.render({ canvasContext: canvas.getContext('2d')!, viewport }).promise
          if (i === 1) setState('done')
        }
        setState('done')
      } catch {
        if (!cancelled) setState('error')
      }
    })()
    return () => {
      cancelled = true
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
