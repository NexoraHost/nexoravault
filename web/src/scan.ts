// Handy als Scanner: Blatt im Foto finden, gerade ziehen, aufhellen, als PDF zusammenfügen.
// Läuft komplett im Browser (keine Bibliothek, nichts verlässt das Gerät außer dem fertigen PDF).

export type Pt = { x: number; y: number }
export type Quad = [Pt, Pt, Pt, Pt] // oben links, oben rechts, unten rechts, unten links
export type Filter = 'doc' | 'color' | 'bw'

/** Foto laden und auf höchstens `max` Pixel lange Seite verkleinern (Ausrichtung laut Kamera) */
export async function loadPhoto(file: Blob, max = 2400): Promise<HTMLCanvasElement> {
  const url = URL.createObjectURL(file)
  try {
    const img = new Image()
    img.src = url
    await img.decode()
    const s = Math.min(1, max / Math.max(img.naturalWidth, img.naturalHeight))
    const c = document.createElement('canvas')
    c.width = Math.round(img.naturalWidth * s)
    c.height = Math.round(img.naturalHeight * s)
    c.getContext('2d')!.drawImage(img, 0, 0, c.width, c.height)
    return c
  } finally {
    URL.revokeObjectURL(url)
  }
}

/**
 * Ecken des Blatts finden: Papier ist hell und fast farblos, der Untergrund meist dunkler.
 * Größte zusammenhängende helle Fläche → ihre vier äußersten Punkte. Findet sich nichts
 * Sinnvolles, kommt ein Rahmen knapp innerhalb des Fotos zurück (zum Selbst-Zurechtziehen).
 */
export function findPaper(src: HTMLCanvasElement): { quad: Quad; found: boolean } {
  const W = src.width
  const H = src.height
  const s = Math.min(1, 320 / Math.max(W, H))
  const w = Math.max(8, Math.round(W * s))
  const h = Math.max(8, Math.round(H * s))
  const c = document.createElement('canvas')
  c.width = w
  c.height = h
  const ctx = c.getContext('2d', { willReadFrequently: true })!
  ctx.drawImage(src, 0, 0, w, h)
  const d = ctx.getImageData(0, 0, w, h).data
  const lum = new Float32Array(w * h)
  const sat = new Float32Array(w * h)
  const hist = new Array<number>(256).fill(0)
  for (let i = 0; i < w * h; i++) {
    const r = d[i * 4], g = d[i * 4 + 1], b = d[i * 4 + 2]
    const mx = Math.max(r, g, b), mn = Math.min(r, g, b)
    lum[i] = 0.299 * r + 0.587 * g + 0.114 * b
    sat[i] = mx === 0 ? 0 : (mx - mn) / mx
    hist[Math.round(lum[i])]++
  }
  // Otsu-Schwelle: trennt hell (Papier) und dunkel (Tisch) am besten
  const total = w * h
  let sum = 0
  for (let t = 0; t < 256; t++) sum += t * hist[t]
  let sumB = 0, wB = 0, best = 0, thr = 128
  for (let t = 0; t < 256; t++) {
    wB += hist[t]
    if (!wB) continue
    const wF = total - wB
    if (!wF) break
    sumB += t * hist[t]
    const mB = sumB / wB, mF = (sum - sumB) / wF
    const between = wB * wF * (mB - mF) ** 2
    if (between > best) {
      best = between
      thr = t
    }
  }
  const mask = new Uint8Array(w * h)
  for (let i = 0; i < w * h; i++) mask[i] = lum[i] > thr && sat[i] < 0.35 ? 1 : 0
  // Größte zusammenhängende Fläche (4er-Nachbarschaft)
  const label = new Int32Array(w * h)
  const stack = new Int32Array(w * h)
  let bestLabel = 0, bestSize = 0, next = 0
  for (let i = 0; i < w * h; i++) {
    if (!mask[i] || label[i]) continue
    next++
    let sp = 0, size = 0
    stack[sp++] = i
    label[i] = next
    while (sp) {
      const p = stack[--sp]
      size++
      const x = p % w, y = (p - x) / w
      const nb = [x > 0 ? p - 1 : -1, x < w - 1 ? p + 1 : -1, y > 0 ? p - w : -1, y < h - 1 ? p + w : -1]
      for (const q of nb) {
        if (q >= 0 && mask[q] && !label[q]) {
          label[q] = next
          stack[sp++] = q
        }
      }
    }
    if (size > bestSize) {
      bestSize = size
      bestLabel = next
    }
  }
  const inset = (f: number): Quad => [
    { x: W * f, y: H * f },
    { x: W * (1 - f), y: H * f },
    { x: W * (1 - f), y: H * (1 - f) },
    { x: W * f, y: H * (1 - f) },
  ]
  // Zu klein (nichts gefunden) oder fast das ganze Foto (Blatt füllt alles aus / heller Tisch)
  if (bestSize < total * 0.12 || bestSize > total * 0.97) return { quad: inset(0.04), found: false }
  let tl = 0, tr = 0, br = 0, bl = 0
  let vTl = Infinity, vTr = -Infinity, vBr = -Infinity, vBl = Infinity
  for (let i = 0; i < w * h; i++) {
    if (label[i] !== bestLabel) continue
    const x = i % w, y = (i - x) / w
    if (x + y < vTl) { vTl = x + y; tl = i }
    if (x + y > vBr) { vBr = x + y; br = i }
    if (x - y > vTr) { vTr = x - y; tr = i }
    if (x - y < vBl) { vBl = x - y; bl = i }
  }
  const pt = (i: number): Pt => ({ x: ((i % w) + 0.5) / s, y: (Math.floor(i / w) + 0.5) / s })
  const quad: Quad = [pt(tl), pt(tr), pt(br), pt(bl)]
  // Ein echtes Blatt ist ein Viereck mit ordentlicher Fläche
  if (area(quad) < W * H * 0.1) return { quad: inset(0.04), found: false }
  return { quad, found: true }
}

function area(q: Quad): number {
  let a = 0
  for (let i = 0; i < 4; i++) {
    const p = q[i], n = q[(i + 1) % 4]
    a += p.x * n.y - n.x * p.y
  }
  return Math.abs(a) / 2
}

const dist = (a: Pt, b: Pt) => Math.hypot(a.x - b.x, a.y - b.y)

/** Lineares Gleichungssystem (Gauß), für die Perspektive */
function solve(A: number[][], b: number[]): number[] {
  const n = b.length
  const M = A.map((row, i) => [...row, b[i]])
  for (let c = 0; c < n; c++) {
    let piv = c
    for (let r = c + 1; r < n; r++) if (Math.abs(M[r][c]) > Math.abs(M[piv][c])) piv = r
    ;[M[c], M[piv]] = [M[piv], M[c]]
    for (let r = 0; r < n; r++) {
      if (r === c || M[c][c] === 0) continue
      const f = M[r][c] / M[c][c]
      for (let k = c; k <= n; k++) M[r][k] -= f * M[c][k]
    }
  }
  return M.map((row, i) => row[n] / (row[i] || 1))
}

/** Perspektive: Punkt im Ergebnis (u, v) → Punkt im Foto */
function homography(q: Quad, w: number, h: number) {
  const dst: Pt[] = [{ x: 0, y: 0 }, { x: w, y: 0 }, { x: w, y: h }, { x: 0, y: h }]
  const A: number[][] = []
  const b: number[] = []
  for (let i = 0; i < 4; i++) {
    const { x: u, y: v } = dst[i]
    const { x, y } = q[i]
    A.push([u, v, 1, 0, 0, 0, -u * x, -v * x])
    b.push(x)
    A.push([0, 0, 0, u, v, 1, -u * y, -v * y])
    b.push(y)
  }
  const [a, bb, c, d, e, f, g, hh] = solve(A, b)
  return (u: number, v: number): [number, number] => {
    const z = g * u + hh * v + 1
    return [(a * u + bb * v + c) / z, (d * u + e * v + f) / z]
  }
}

/** Blatt gerade ziehen und Filter anwenden. Ergebnis höchstens `max` Pixel lang. */
export function flatten(src: HTMLCanvasElement, q: Quad, filter: Filter, max = 2000): HTMLCanvasElement {
  let w = Math.max(dist(q[0], q[1]), dist(q[3], q[2]))
  let h = Math.max(dist(q[0], q[3]), dist(q[1], q[2]))
  const s = Math.min(1, max / Math.max(w, h))
  w = Math.max(1, Math.round(w * s))
  h = Math.max(1, Math.round(h * s))
  const map = homography(q, w, h)
  const S = src.getContext('2d', { willReadFrequently: true })!.getImageData(0, 0, src.width, src.height)
  const sd = S.data
  const SW = src.width, SH = src.height
  const out = document.createElement('canvas')
  out.width = w
  out.height = h
  const octx = out.getContext('2d')!
  const O = octx.createImageData(w, h)
  const od = O.data
  for (let v = 0; v < h; v++) {
    for (let u = 0; u < w; u++) {
      let [x, y] = map(u + 0.5, v + 0.5)
      x = Math.min(SW - 1.001, Math.max(0, x - 0.5))
      y = Math.min(SH - 1.001, Math.max(0, y - 0.5))
      const x0 = x | 0, y0 = y | 0, fx = x - x0, fy = y - y0
      const i00 = (y0 * SW + x0) * 4, i10 = i00 + 4, i01 = i00 + SW * 4, i11 = i01 + 4
      const o = (v * w + u) * 4
      for (let k = 0; k < 3; k++) {
        const top = sd[i00 + k] * (1 - fx) + sd[i10 + k] * fx
        const bot = sd[i01 + k] * (1 - fx) + sd[i11 + k] * fx
        od[o + k] = top * (1 - fy) + bot * fy
      }
      od[o + 3] = 255
    }
  }
  enhance(O, filter)
  octx.putImageData(O, 0, 0)
  return out
}

/**
 * Aufhellen wie ein Scanner: Schatten und ungleichmäßiges Licht herausrechnen (durch den
 * geglätteten Hintergrund teilen), dann Kontrast. „doc“ grau, „bw“ schwarz-weiß, „color“ farbig.
 */
function enhance(img: ImageData, filter: Filter) {
  const { width: w, height: h, data: d } = img
  const lum = new Float32Array(w * h)
  for (let i = 0; i < w * h; i++) lum[i] = 0.299 * d[i * 4] + 0.587 * d[i * 4 + 1] + 0.114 * d[i * 4 + 2]
  // Hintergrund: Helligkeit in groben Kacheln (heller Wert = Papier), weich überblendet
  const T = Math.max(16, Math.round(Math.max(w, h) / 24))
  const gw = Math.ceil(w / T), gh = Math.ceil(h / T)
  const grid = new Float32Array(gw * gh)
  for (let gy = 0; gy < gh; gy++) {
    for (let gx = 0; gx < gw; gx++) {
      const vals: number[] = []
      for (let y = gy * T; y < Math.min(h, (gy + 1) * T); y += 2) for (let x = gx * T; x < Math.min(w, (gx + 1) * T); x += 2) vals.push(lum[y * w + x])
      vals.sort((a, b) => a - b)
      grid[gy * gw + gx] = vals[Math.floor(vals.length * 0.9)] ?? 255
    }
  }
  // Kacheln einmal glätten, damit Text in der Kachel den Hintergrund nicht verfälscht
  const smooth = new Float32Array(gw * gh)
  for (let gy = 0; gy < gh; gy++)
    for (let gx = 0; gx < gw; gx++) {
      let s = 0, n = 0
      for (let dy = -1; dy <= 1; dy++)
        for (let dx = -1; dx <= 1; dx++) {
          const x = gx + dx, y = gy + dy
          if (x >= 0 && y >= 0 && x < gw && y < gh) {
            s += Math.max(grid[y * gw + x], grid[gy * gw + gx] * 0.85)
            n++
          }
        }
      smooth[gy * gw + gx] = Math.max(40, s / n)
    }
  const bg = (x: number, y: number) => {
    const fx = Math.min(gw - 1, Math.max(0, x / T - 0.5)), fy = Math.min(gh - 1, Math.max(0, y / T - 0.5))
    const x0 = Math.floor(fx), y0 = Math.floor(fy), x1 = Math.min(gw - 1, x0 + 1), y1 = Math.min(gh - 1, y0 + 1)
    const ax = fx - x0, ay = fy - y0
    const t = smooth[y0 * gw + x0] * (1 - ax) + smooth[y0 * gw + x1] * ax
    const b = smooth[y1 * gw + x0] * (1 - ax) + smooth[y1 * gw + x1] * ax
    return t * (1 - ay) + b * ay
  }
  const curve = (v: number) => {
    // Papier → weiß, Schrift kräftiger
    const t = Math.min(1, Math.max(0, (v - 0.12) / 0.78))
    return 255 * Math.pow(t, 1.6)
  }
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++) {
      const i = y * w + x
      const b = bg(x, y)
      if (filter === 'color') {
        for (let k = 0; k < 3; k++) d[i * 4 + k] = Math.min(255, Math.max(0, (d[i * 4 + k] / b) * 255 * 1.02))
      } else {
        const v = curve(Math.min(1.2, lum[i] / b))
        const g = filter === 'bw' ? (v > 150 ? 255 : 0) : Math.min(255, v)
        d[i * 4] = d[i * 4 + 1] = d[i * 4 + 2] = g
      }
    }
}

/** Um 90° drehen */
export function rotate(c: HTMLCanvasElement): HTMLCanvasElement {
  const o = document.createElement('canvas')
  o.width = c.height
  o.height = c.width
  const ctx = o.getContext('2d')!
  ctx.translate(o.width, 0)
  ctx.rotate(Math.PI / 2)
  ctx.drawImage(c, 0, 0)
  return o
}

export function toJpeg(c: HTMLCanvasElement, quality = 0.82): Promise<Blob> {
  return new Promise((ok, fail) => c.toBlob((b) => (b ? ok(b) : fail(new Error('Bild konnte nicht gespeichert werden'))), 'image/jpeg', quality))
}

/** Mehrere JPEG-Seiten als ein PDF (jede Seite A4-breit, Höhe nach Bild) */
export async function makePdf(pages: { jpeg: Blob; w: number; h: number }[]): Promise<Blob> {
  const enc = new TextEncoder()
  const parts: (Uint8Array | string)[] = []
  const offsets: number[] = []
  let pos = 0
  const add = (p: Uint8Array | string) => {
    const bytes = typeof p === 'string' ? enc.encode(p) : p
    parts.push(bytes)
    pos += bytes.length
  }
  const obj = (n: number) => offsets[n] = pos
  add('%PDF-1.4\n%\xE2\xE3\xCF\xD3\n')
  const n = pages.length
  // 1 Katalog, 2 Seitenbaum, je Seite: Seite, Bild, Inhalt
  const pageId = (i: number) => 3 + i * 3
  obj(1)
  add('1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n')
  obj(2)
  add(`2 0 obj\n<< /Type /Pages /Count ${n} /Kids [${pages.map((_, i) => `${pageId(i)} 0 R`).join(' ')}] >>\nendobj\n`)
  for (let i = 0; i < n; i++) {
    const p = pages[i]
    const pw = 595.28
    const ph = Math.round((pw * p.h) / p.w * 100) / 100
    const id = pageId(i)
    obj(id)
    add(`${id} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 ${pw} ${ph}] /Resources << /XObject << /Im0 ${id + 1} 0 R >> >> /Contents ${id + 2} 0 R >>\nendobj\n`)
    const data = new Uint8Array(await p.jpeg.arrayBuffer())
    obj(id + 1)
    add(`${id + 1} 0 obj\n<< /Type /XObject /Subtype /Image /Width ${p.w} /Height ${p.h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length ${data.length} >>\nstream\n`)
    add(data)
    add('\nendstream\nendobj\n')
    const content = `q ${pw} 0 0 ${ph} 0 0 cm /Im0 Do Q`
    obj(id + 2)
    add(`${id + 2} 0 obj\n<< /Length ${content.length} >>\nstream\n${content}\nendstream\nendobj\n`)
  }
  const size = 3 + n * 3
  const xref = pos
  let table = `xref\n0 ${size}\n0000000000 65535 f \n`
  for (let i = 1; i < size; i++) table += `${String(offsets[i]).padStart(10, '0')} 00000 n \n`
  add(table)
  add(`trailer\n<< /Size ${size} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`)
  return new Blob(parts as BlobPart[], { type: 'application/pdf' })
}
