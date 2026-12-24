import { useEffect, useRef, useState } from 'react'
import { useNavigate } from 'react-router'
import { ArrowDown, ArrowUp, Camera, Check, FileUp, ImagePlus, Maximize, RotateCw, ScanLine, Trash2, X } from 'lucide-react'
import { useApp } from '../app'
import { spaceLabel } from '../api'
import { findPaper, flatten, loadPhoto, makePdf, rotate, toJpeg, type Filter, type Quad } from '../scan'
import { Button, Card, cx, Field, Input, PageHeader, Select, Spinner, useToast } from '../ui'
import { nativeApp } from '../native'

type Page = { id: number; canvas: HTMLCanvasElement; url: string }
type Edit = { photo: HTMLCanvasElement; preview: string; quad: Quad; found: boolean }

const FILTERS: { key: Filter; label: string }[] = [
  { key: 'doc', label: 'Dokument' },
  { key: 'color', label: 'Farbe' },
  { key: 'bw', label: 'Schwarz-weiß' },
]

function loadFilter(): Filter {
  try {
    const f = localStorage.getItem('nv-scan-filter')
    if (f === 'doc' || f === 'color' || f === 'bw') return f
  } catch {
    /* egal */
  }
  return 'doc'
}

const thumb = (c: HTMLCanvasElement) => c.toDataURL('image/jpeg', 0.6)
let seq = 0

/** Handy als Scanner: Seiten fotografieren, Blatt wird erkannt und gerade gezogen, alles als ein PDF hochladen */
export default function Scan() {
  const { spaces, targetSpace, uploadFiles } = useApp()
  const toast = useToast()
  const nav = useNavigate()
  const camRef = useRef<HTMLInputElement>(null)
  const galRef = useRef<HTMLInputElement>(null)
  const editable = spaces.filter((s) => s.role !== 'viewer')
  const [pages, setPages] = useState<Page[]>([])
  // Schutz vor versehentlichem Schließen/Neuladen mit noch nicht hochgeladenen Seiten
  useEffect(() => {
    if (!pages.length) return
    const warn = (e: BeforeUnloadEvent) => e.preventDefault()
    window.addEventListener('beforeunload', warn)
    return () => window.removeEventListener('beforeunload', warn)
  }, [pages.length])
  const [edit, setEdit] = useState<Edit | null>(null)
  const [queue, setQueue] = useState<File[]>([])
  const [filter, setFilter] = useState<Filter>(loadFilter)
  const [busy, setBusy] = useState('')
  const [spaceId, setSpaceId] = useState(targetSpace?.id ?? '')
  const [name, setName] = useState('')

  useEffect(() => {
    try {
      localStorage.setItem('nv-scan-filter', filter)
    } catch {
      /* egal */
    }
  }, [filter])

  // Nächstes Foto aus der Warteschlange (Galerie mit mehreren Bildern) zum Zurechtziehen öffnen
  useEffect(() => {
    if (edit || busy || queue.length === 0) return
    const [file, ...rest] = queue
    setQueue(rest)
    setBusy('Blatt suchen …')
    ;(async () => {
      try {
        const photo = await loadPhoto(file)
        const { quad, found } = findPaper(photo)
        const small = document.createElement('canvas')
        const s = Math.min(1, 1200 / Math.max(photo.width, photo.height))
        small.width = Math.round(photo.width * s)
        small.height = Math.round(photo.height * s)
        small.getContext('2d')!.drawImage(photo, 0, 0, small.width, small.height)
        setEdit({ photo, preview: small.toDataURL('image/jpeg', 0.8), quad, found })
      } catch {
        toast.error('Das Foto konnte nicht geöffnet werden.')
      } finally {
        setBusy('')
      }
    })()
  }, [queue, edit, busy, toast])

  // Android-App: eigener Scanner mit Livebild. Fotos + erkannte Ecken holen, gleich gerade ziehen.
  const live = typeof nativeApp?.scanLive === 'function'
  const filterRef = useRef(filter)
  filterRef.current = filter
  useEffect(() => {
    if (!live) return
    const onScan = (e: Event) => {
      const n = Number((e as CustomEvent).detail) || 0
      if (!n) return
      setBusy('Seiten übernehmen …')
      ;(async () => {
        const manual: File[] = []
        const added: Page[] = []
        for (let i = 0; i < n; i++) {
          try {
            const r = await fetch(`/__app_scan/${i}`, { cache: 'no-store' })
            if (!r.ok) continue
            const blob = await r.blob()
            const nums = (r.headers.get('x-quad') || '').split(',').map(Number).filter((x) => Number.isFinite(x))
            if (nums.length !== 8) {
              manual.push(new File([blob], `seite-${i + 1}.jpg`, { type: 'image/jpeg' }))
              continue
            }
            const photo = await loadPhoto(blob)
            const quad = [0, 1, 2, 3].map((k) => ({ x: nums[k * 2] * photo.width, y: nums[k * 2 + 1] * photo.height })) as Quad
            const canvas = flatten(photo, quad, filterRef.current)
            added.push({ id: ++seq, canvas, url: thumb(canvas) })
          } catch {
            /* Seite überspringen */
          }
        }
        setPages((p) => [...p, ...added])
        // Ohne erkanntes Blatt: wie bisher Ecken selbst ziehen
        if (manual.length) setQueue((q) => [...q, ...manual])
        setBusy('')
      })()
    }
    window.addEventListener('nv-app-scan', onScan)
    return () => window.removeEventListener('nv-app-scan', onScan)
  }, [live])
  // Scannen-Knopf in der App: Kamera gleich öffnen
  useEffect(() => {
    if (live) nativeApp?.scanLive?.()
  }, [live])
  const shoot = () => (live ? nativeApp?.scanLive?.() : camRef.current?.click())

  const pick = (e: React.ChangeEvent<HTMLInputElement>) => {
    const files = Array.from(e.target.files ?? []).filter((f) => f.type.startsWith('image/'))
    e.target.value = ''
    if (files.length) setQueue((q) => [...q, ...files])
  }

  const accept = async () => {
    if (!edit) return
    setBusy('Gerade ziehen …')
    // Kurz Luft holen lassen, damit die Anzeige „Gerade ziehen …“ erscheint
    await new Promise((r) => setTimeout(r, 30))
    try {
      const canvas = flatten(edit.photo, edit.quad, filter)
      setPages((p) => [...p, { id: ++seq, canvas, url: thumb(canvas) }])
      setEdit(null)
    } catch {
      toast.error('Das hat nicht geklappt – bitte noch einmal fotografieren.')
    } finally {
      setBusy('')
    }
  }

  const turn = (id: number) =>
    setPages((list) =>
      list.map((p) => {
        if (p.id !== id) return p
        const canvas = rotate(p.canvas)
        return { ...p, canvas, url: thumb(canvas) }
      }),
    )
  const move = (i: number, d: number) =>
    setPages((list) => {
      const n = [...list]
      const j = i + d
      if (j < 0 || j >= n.length) return list
      ;[n[i], n[j]] = [n[j], n[i]]
      return n
    })

  const upload = async () => {
    if (!pages.length || !spaceId) return
    setBusy('PDF erstellen …')
    try {
      const jpegs = []
      for (const p of pages) jpegs.push({ jpeg: await toJpeg(p.canvas), w: p.canvas.width, h: p.canvas.height })
      const pdf = await makePdf(jpegs)
      const stamp = new Date().toISOString().slice(0, 16).replace('T', ' ').replace(':', '-')
      const clean = name.trim().replace(/[\\/:*?"<>|]+/g, ' ').slice(0, 100)
      const file = new File([pdf], `${clean || `Scan ${stamp}`}.pdf`, { type: 'application/pdf' })
      setBusy('Hochladen …')
      const ids = await uploadFiles([file], spaceId)
      // Fehlgeschlagen oder abgebrochen: Seiten behalten, damit man es nochmal versuchen kann
      if (!ids.length) return
      setPages([])
      setName('')
      nav(`/documents/${ids[0]}`)
    } catch (e) {
      toast.error(e)
    } finally {
      setBusy('')
    }
  }

  if (edit) return <Cropper edit={edit} setEdit={setEdit} filter={filter} setFilter={setFilter} busy={busy} onAccept={accept} onRetake={() => {
    setEdit(null)
    shoot()
  }} inputs={<Inputs camRef={camRef} galRef={galRef} pick={pick} />} />

  return (
    <>
      <PageHeader title="Scannen" subtitle="Brief fotografieren – NexoraVault findet das Blatt, zieht es gerade und macht ein PDF daraus." />
      <Inputs camRef={camRef} galRef={galRef} pick={pick} />
      <div className="max-w-3xl space-y-4">
        <Card>
          <div className="space-y-4 p-5">
            <div className="grid grid-cols-2 gap-2">
              <Button className="py-4" icon={<Camera className="size-5" />} onClick={shoot} disabled={!!busy}>
                {pages.length ? "Nächste Seite" : "Fotografieren"}
              </Button>
              <Button variant="secondary" className="py-4" icon={<ImagePlus className="size-5" />} onClick={() => galRef.current?.click()} disabled={!!busy}>
                Aus Fotos
              </Button>
            </div>
            {busy && (
              <p className="flex items-center gap-2 text-sm text-muted">
                <Spinner className="size-4" /> {busy}
              </p>
            )}
            {pages.length === 0 && !busy && (
              <ul className="list-disc space-y-1 pl-5 text-xs text-muted">
                <li>Blatt auf einen dunklen Untergrund legen, ganz im Bild, möglichst ohne Schatten.</li>
                {live && <li>Die Kamera löst von selbst aus, sobald das Blatt ruhig liegt – einfach Seite für Seite auflegen.</li>}
                <li>Mehrere Seiten nacheinander fotografieren – sie werden zu einem PDF.</li>
                <li>Die Schrift wird danach auf dem Server erkannt (durchsuchbar).</li>
              </ul>
            )}
          </div>
        </Card>

        {pages.length > 0 && (
          <Card>
            <div className="grid grid-cols-2 gap-3 p-4 sm:grid-cols-3">
              {pages.map((p, i) => (
                <div key={p.id} className="overflow-hidden rounded-lg border border-line bg-surface-2">
                  <div className="relative">
                    <img src={p.url} alt={`Seite ${i + 1}`} className="aspect-[3/4] w-full bg-white object-contain" />
                    <span className="absolute left-1.5 top-1.5 rounded bg-black/60 px-1.5 py-0.5 text-xs text-white">{i + 1}</span>
                  </div>
                  <div className="flex justify-between border-t border-line px-1 py-1">
                    <IconBtn label="Nach vorne" onClick={() => move(i, -1)} disabled={i === 0}>
                      <ArrowUp className="size-4" />
                    </IconBtn>
                    <IconBtn label="Nach hinten" onClick={() => move(i, 1)} disabled={i === pages.length - 1}>
                      <ArrowDown className="size-4" />
                    </IconBtn>
                    <IconBtn label="Drehen" onClick={() => turn(p.id)}>
                      <RotateCw className="size-4" />
                    </IconBtn>
                    <IconBtn label="Seite entfernen" onClick={() => setPages((l) => l.filter((x) => x.id !== p.id))}>
                      <Trash2 className="size-4" />
                    </IconBtn>
                  </div>
                </div>
              ))}
            </div>
            <div className="space-y-3 border-t border-line p-4">
              <div className="grid gap-3 sm:grid-cols-2">
                <Field label="Name (optional)">
                  <Input value={name} onChange={(e) => setName(e.target.value)} placeholder="z. B. Brief Finanzamt" />
                </Field>
                <Field label="Ablegen in">
                  <Select value={spaceId} onChange={(e) => setSpaceId(e.target.value)}>
                    {!spaceId && (
                      <option value="" disabled>
                        Bitte wählen
                      </option>
                    )}
                    {editable.map((s) => (
                      <option key={s.id} value={s.id}>
                        {spaceLabel(s)}
                      </option>
                    ))}
                  </Select>
                </Field>
              </div>
              <Button className="w-full py-3" icon={<FileUp className="size-5" />} onClick={upload} loading={busy === 'PDF erstellen …' || busy === 'Hochladen …'} disabled={!spaceId}>
                {pages.length === 1 ? '1 Seite hochladen' : `${pages.length} Seiten als ein PDF hochladen`}
              </Button>
            </div>
          </Card>
        )}
      </div>
    </>
  )
}

function Inputs({ camRef, galRef, pick }: { camRef: React.RefObject<HTMLInputElement | null>; galRef: React.RefObject<HTMLInputElement | null>; pick: (e: React.ChangeEvent<HTMLInputElement>) => void }) {
  return (
    <>
      <input ref={camRef} type="file" hidden accept="image/*" capture="environment" onChange={pick} />
      <input ref={galRef} type="file" hidden multiple accept="image/*" onChange={pick} data-scan="gallery" />
    </>
  )
}

function IconBtn({ label, onClick, disabled, children }: { label: string; onClick: () => void; disabled?: boolean; children: React.ReactNode }) {
  return (
    <button type="button" aria-label={label} title={label} onClick={onClick} disabled={disabled} className="rounded p-1.5 text-muted hover:bg-surface hover:text-fg disabled:opacity-30">
      {children}
    </button>
  )
}

/** Ecken zurechtziehen: vier Griffe auf dem Foto */
function Cropper({
  edit,
  setEdit,
  filter,
  setFilter,
  busy,
  onAccept,
  onRetake,
  inputs,
}: {
  edit: Edit
  setEdit: (e: Edit | null) => void
  filter: Filter
  setFilter: (f: Filter) => void
  busy: string
  onAccept: () => void
  onRetake: () => void
  inputs: React.ReactNode
}) {
  const svgRef = useRef<SVGSVGElement>(null)
  const [drag, setDrag] = useState<number | null>(null)
  const W = edit.photo.width
  const H = edit.photo.height
  const r = Math.max(W, H) / 28

  const toPhoto = (e: React.PointerEvent) => {
    const svg = svgRef.current!
    const m = svg.getScreenCTM()
    if (!m) return null
    const p = new DOMPoint(e.clientX, e.clientY).matrixTransform(m.inverse())
    return { x: Math.min(W, Math.max(0, p.x)), y: Math.min(H, Math.max(0, p.y)) }
  }
  const down = (e: React.PointerEvent) => {
    const p = toPhoto(e)
    if (!p) return
    // Nächste Ecke greifen (großzügig, Finger sind breit)
    let best = -1
    let bd = Infinity
    edit.quad.forEach((q, i) => {
      const d = Math.hypot(q.x - p.x, q.y - p.y)
      if (d < bd) {
        bd = d
        best = i
      }
    })
    if (bd < r * 4) {
      setDrag(best)
      ;(e.target as Element).setPointerCapture?.(e.pointerId)
    }
  }
  const moveTo = (e: React.PointerEvent) => {
    if (drag === null) return
    const p = toPhoto(e)
    if (!p) return
    const quad = [...edit.quad] as Quad
    quad[drag] = p
    setEdit({ ...edit, quad })
  }
  const pts = edit.quad.map((q) => `${q.x},${q.y}`).join(' ')
  const full: Quad = [
    { x: 0, y: 0 },
    { x: W, y: 0 },
    { x: W, y: H },
    { x: 0, y: H },
  ]

  return (
    <div className="fixed inset-0 z-50 flex flex-col bg-black text-white">
      {inputs}
      <div className="flex items-center justify-between gap-2 px-3 py-2.5">
        <button onClick={() => setEdit(null)} className="rounded p-2 hover:bg-white/10" aria-label="Abbrechen">
          <X className="size-5" />
        </button>
        <span className="text-sm">{edit.found ? 'Ecken prüfen' : 'Ecken auf das Blatt ziehen'}</span>
        <button onClick={() => setEdit({ ...edit, quad: full })} className="flex items-center gap-1.5 rounded px-2 py-2 text-xs hover:bg-white/10" title="Ganzes Foto verwenden">
          <Maximize className="size-4" /> Ganzes Foto
        </button>
      </div>
      <div className="relative min-h-0 flex-1 touch-none select-none px-3">
        <svg
          ref={svgRef}
          viewBox={`0 0 ${W} ${H}`}
          preserveAspectRatio="xMidYMid meet"
          className="h-full w-full"
          onPointerDown={down}
          onPointerMove={moveTo}
          onPointerUp={() => setDrag(null)}
          onPointerCancel={() => setDrag(null)}
        >
          <image href={edit.preview} x={0} y={0} width={W} height={H} />
          <path d={`M0 0H${W}V${H}H0Z M${pts.split(' ').join(' L')}Z`} fill="rgba(0,0,0,0.55)" fillRule="evenodd" />
          <polygon points={pts} fill="none" stroke="#60a5fa" strokeWidth={r / 5} />
          {edit.quad.map((q, i) => (
            <circle key={i} cx={q.x} cy={q.y} r={r} fill={drag === i ? 'rgba(96,165,250,0.6)' : 'rgba(96,165,250,0.25)'} stroke="#fff" strokeWidth={r / 6} />
          ))}
        </svg>
      </div>
      <div className="nv-safe-bottom space-y-3 px-3 pb-3 pt-3">
        <div className="flex justify-center gap-1 rounded-lg bg-white/10 p-1">
          {FILTERS.map((f) => (
            <button
              key={f.key}
              onClick={() => setFilter(f.key)}
              className={cx('flex-1 rounded-md px-2 py-1.5 text-xs font-medium', filter === f.key ? 'bg-white text-black' : 'text-white/80')}
            >
              {f.label}
            </button>
          ))}
        </div>
        <div className="grid grid-cols-2 gap-2">
          <Button variant="secondary" icon={<Camera className="size-4" />} onClick={onRetake} disabled={!!busy}>
            Neu aufnehmen
          </Button>
          <Button icon={busy ? <Spinner className="size-4" /> : <Check className="size-4" />} onClick={onAccept} disabled={!!busy}>
            {busy ? busy : 'Übernehmen'}
          </Button>
        </div>
        <p className="flex items-center justify-center gap-1.5 text-[11px] text-white/50">
          <ScanLine className="size-3" /> Wird nur hier auf dem Gerät bearbeitet
        </p>
      </div>
    </div>
  )
}
