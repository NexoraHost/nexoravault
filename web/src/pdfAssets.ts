// Zeichentabellen (CMaps) und Ersatzschriften von pdf.js. Ohne sie fehlt Text in PDFs, die sie voraussetzen.
const files = {
  ...import.meta.glob<string>('/node_modules/pdfjs-dist/cmaps/*', { eager: true, query: '?url&no-inline', import: 'default' }),
  ...import.meta.glob<string>('/node_modules/pdfjs-dist/standard_fonts/*', { eager: true, query: '?url&no-inline', import: 'default' }),
}
const urls = new Map(Object.entries(files).map(([path, url]) => [path.slice(path.lastIndexOf('/') + 1), url]))

async function load(name: string): Promise<Uint8Array> {
  const url = urls.get(name)
  if (!url) throw new Error(`${name} fehlt`)
  const r = await fetch(url)
  if (!r.ok) throw new Error(`${name}: HTTP ${r.status}`)
  return new Uint8Array(await r.arrayBuffer())
}

export class CMapFiles {
  async fetch({ name }: { name: string }) {
    return { cMapData: await load(`${name}.bcmap`), isCompressed: true }
  }
}
export class FontFiles {
  fetch({ filename }: { filename: string }) {
    return load(filename)
  }
}
