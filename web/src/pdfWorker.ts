// pdf.js-Worker. Meldet zusätzlich, was pdf.js sonst nur ins Protokoll schreibt:
// Zeichen einer Type3-Schrift, die sich nicht lesen lassen, fehlen sonst ohne jeden Hinweis.
import 'pdfjs-dist/build/pdf.worker.min.mjs'

const log = console.log
console.log = (...a: unknown[]) => {
  if (typeof a[0] === 'string' && a[0].includes('Type3 font resource')) self.postMessage({ nvLost: true })
  log(...a)
}
