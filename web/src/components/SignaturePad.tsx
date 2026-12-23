import { useEffect, useRef } from 'react'
import { Eraser } from 'lucide-react'

export type Strokes = [number, number][][]

/** Unterschriftenfeld: mit Finger, Stift oder Maus. Liefert Linienzüge (kein Bild, kein Druck, keine Geschwindigkeit). */
export default function SignaturePad({ width, height, value, onChange }: { width: number; height: number; value: Strokes; onChange: (s: Strokes) => void }) {
  const ref = useRef<HTMLCanvasElement>(null)
  const strokes = useRef<Strokes>(value)
  const active = useRef<number | null>(null)

  const draw = () => {
    const c = ref.current
    if (!c) return
    const g = c.getContext('2d')!
    g.clearRect(0, 0, c.width, c.height)
    g.lineWidth = 7
    g.lineCap = g.lineJoin = 'round'
    g.strokeStyle = '#0d1a59'
    for (const s of strokes.current) {
      g.beginPath()
      s.forEach(([x, y], i) => (i ? g.lineTo(x, y) : g.moveTo(x, y)))
      if (s.length === 1) g.lineTo(s[0][0] + 1, s[0][1])
      g.stroke()
    }
  }
  useEffect(() => {
    strokes.current = value
    draw()
  }, [value]) // eslint-disable-line react-hooks/exhaustive-deps

  const point = (e: { clientX: number; clientY: number }): [number, number] => {
    const r = ref.current!.getBoundingClientRect()
    const clamp = (v: number, max: number) => Math.round(Math.min(max, Math.max(0, v)))
    return [clamp(((e.clientX - r.left) / r.width) * width, width), clamp(((e.clientY - r.top) / r.height) * height, height)]
  }
  return (
    <div>
      <div className="relative overflow-hidden rounded-xl border-2 border-dashed border-line bg-white">
        <canvas
          ref={ref}
          width={width}
          height={height}
          aria-label="Unterschriftenfeld"
          className="block w-full cursor-crosshair touch-none select-none"
          onPointerDown={(e) => {
            if (active.current !== null) return
            e.currentTarget.setPointerCapture(e.pointerId)
            active.current = e.pointerId
            strokes.current = [...strokes.current, [point(e)]]
            draw()
          }}
          onPointerMove={(e) => {
            if (active.current !== e.pointerId) return
            const last = strokes.current[strokes.current.length - 1]
            const p = point(e)
            const q = last[last.length - 1]
            // Kleinste Bewegungen weglassen – hält die Datenmenge klein
            if (Math.abs(p[0] - q[0]) + Math.abs(p[1] - q[1]) < 3) return
            last.push(p)
            draw()
          }}
          onPointerUp={(e) => {
            if (active.current !== e.pointerId) return
            active.current = null
            onChange(strokes.current)
          }}
          onPointerCancel={() => {
            active.current = null
            onChange(strokes.current)
          }}
        />
        <div className="pointer-events-none absolute inset-x-[8%] bottom-[22%] border-b border-zinc-300" />
        {value.length === 0 && <p className="pointer-events-none absolute inset-x-0 bottom-[6%] text-center text-xs text-zinc-400">Hier mit dem Finger unterschreiben</p>}
      </div>
      <button type="button" onClick={() => onChange([])} disabled={!value.length} className="mt-2 inline-flex min-h-11 items-center gap-1.5 text-sm text-muted hover:text-fg disabled:opacity-40">
        <Eraser className="size-4" /> Neu beginnen
      </button>
    </div>
  )
}
