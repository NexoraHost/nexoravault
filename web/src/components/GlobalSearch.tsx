import { useEffect, useRef, useState } from 'react'
import { useLocation, useNavigate } from 'react-router'
import { ArrowRight, FileSignature, FileText, Loader2, Search, X } from 'lucide-react'
import { api, type DocRow } from '../api'
import { fmtDate } from '../format'
import { Snippet } from './Snippet'
import { useFeatures } from '../features'
import { cx } from '../ui'

/**
 * Suche immer oben: tippen → Treffer sofort darunter (Titel, Absender, Text-Ausschnitt),
 * Enter → alle Treffer in der Dokumentenliste. Strg+K oder / springt hinein.
 */
export default function GlobalSearch({ className }: { className?: string }) {
  const nav = useNavigate()
  const loc = useLocation()
  const [q, setQ] = useState('')
  const [open, setOpen] = useState(false)
  const [items, setItems] = useState<DocRow[]>([])
  const [total, setTotal] = useState(0)
  // Verschickte, noch nicht unterschriebene Verträge (fertige sind normale Dokumente)
  const sign = useFeatures()?.features.sign
  const [sent, setSent] = useState<{ id: string; title: string; signers: { name: string }[] }[]>([])
  const [busy, setBusy] = useState(false)
  const [active, setActive] = useState(-1)
  const input = useRef<HTMLInputElement>(null)
  const box = useRef<HTMLDivElement>(null)

  // Strg+K / Cmd+K / "/" fokussiert die Suche
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const typing = e.target instanceof HTMLElement && (e.target.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(e.target.tagName))
      if ((e.key === 'k' && (e.ctrlKey || e.metaKey)) || (e.key === '/' && !typing)) {
        e.preventDefault()
        input.current?.focus()
        input.current?.select()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  // Klick außerhalb schließt die Liste
  useEffect(() => {
    const onDown = (e: MouseEvent) => {
      if (box.current && !box.current.contains(e.target as Node)) setOpen(false)
    }
    document.addEventListener('mousedown', onDown)
    return () => document.removeEventListener('mousedown', onDown)
  }, [])

  // Seitenwechsel schließt die Liste
  useEffect(() => setOpen(false), [loc.pathname])

  useEffect(() => {
    const term = q.trim()
    if (!term) {
      setItems([])
      setTotal(0)
      setSent([])
      return
    }
    setBusy(true)
    let old = false
    const t = setTimeout(() => {
      if (sign)
        api<{ items: typeof sent }>(`/signatures?state=open&per_page=3&q=${encodeURIComponent(term)}`)
          .then((r) => !old && setSent(r.items))
          .catch(() => {})
      api<{ items: DocRow[]; total: number }>(`/documents?q=${encodeURIComponent(term)}&per_page=8`)
        .then((r) => {
          setItems(r.items)
          setTotal(r.total)
          setActive(-1)
        })
        .catch(() => {})
        .finally(() => setBusy(false))
    }, 180)
    return () => {
      old = true
      clearTimeout(t)
    }
  }, [q, sign])

  const all = () => {
    const term = q.trim()
    if (!term) return
    setOpen(false)
    input.current?.blur()
    nav(`/documents?q=${encodeURIComponent(term)}`)
  }
  const go = (d: DocRow) => {
    setOpen(false)
    input.current?.blur()
    nav(`/documents/${d.id}`)
  }
  const onKey = (e: React.KeyboardEvent) => {
    if (e.key === 'ArrowDown') {
      e.preventDefault()
      setActive((a) => Math.min(a + 1, items.length - 1))
    } else if (e.key === 'ArrowUp') {
      e.preventDefault()
      setActive((a) => Math.max(a - 1, -1))
    } else if (e.key === 'Enter') {
      e.preventDefault()
      if (active >= 0 && items[active]) go(items[active])
      else all()
    } else if (e.key === 'Escape') {
      setOpen(false)
      input.current?.blur()
    }
  }

  const show = open && q.trim().length > 0
  return (
    <div ref={box} className={cx('relative', className)}>
      <div className="flex items-center gap-2 rounded-xl border border-line bg-surface px-3 focus-within:border-accent/60 focus-within:ring-2 focus-within:ring-accent/20">
        {busy ? <Loader2 className="size-4 shrink-0 animate-spin text-muted" /> : <Search className="size-4 shrink-0 text-muted" />}
        <input
          ref={input}
          value={q}
          onChange={(e) => {
            setQ(e.target.value)
            setOpen(true)
          }}
          onFocus={() => setOpen(true)}
          onKeyDown={onKey}
          placeholder="Dokumente durchsuchen – Titel, Text, Absender …"
          className="h-10 min-w-0 flex-1 bg-transparent text-sm outline-none placeholder:text-muted"
          aria-label="Dokumente durchsuchen"
          enterKeyHint="search"
          type="text"
          autoComplete="off"
        />
        {q ? (
          <button onClick={() => (setQ(''), input.current?.focus())} className="rounded p-1 text-muted hover:text-fg" aria-label="Suche leeren">
            <X className="size-4" />
          </button>
        ) : (
          <kbd className="hidden rounded border border-line px-1.5 py-0.5 font-mono text-[10px] text-muted lg:block">Strg K</kbd>
        )}
      </div>
      {show && (
        <div className="absolute inset-x-0 top-full z-50 mt-2 overflow-hidden rounded-xl border border-line bg-surface shadow-2xl">
          {items.length === 0 && sent.length === 0 && !busy ? (
            <div className="px-4 py-6 text-center text-sm text-muted">Nichts gefunden für „{q.trim()}“</div>
          ) : (
            <ul className={cx('max-h-[60vh] overflow-y-auto', items.length > 0 && 'py-1')}>
              {items.map((d, i) => (
                <li key={d.id}>
                  <button
                    onMouseEnter={() => setActive(i)}
                    onClick={() => go(d)}
                    className={cx('flex w-full items-start gap-3 px-4 py-2.5 text-left', i === active ? 'bg-surface-2' : 'hover:bg-surface-2/60')}
                  >
                    {d.has_thumb ? (
                      <img src={`/api/documents/${d.id}/thumb`} alt="" className="h-12 w-9 shrink-0 rounded border border-line bg-white object-cover object-top" loading="lazy" />
                    ) : (
                      <span className="grid h-12 w-9 shrink-0 place-items-center rounded border border-line bg-surface-2 text-muted">
                        <FileText className="size-4" />
                      </span>
                    )}
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-sm font-medium">{d.title}</span>
                      <span className="block truncate text-xs text-muted">
                        {[d.correspondent, d.doc_type, d.doc_date && fmtDate(d.doc_date), d.space_name].filter(Boolean).join(' · ')}
                      </span>
                      {d.snippet && (
                        <span className="mt-0.5 line-clamp-1 text-xs text-muted [&_mark]:rounded [&_mark]:bg-accent/25 [&_mark]:px-0.5 [&_mark]:text-fg">
                          <Snippet text={d.snippet} />
                        </span>
                      )}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          )}
          {sent.map((r) => (
            <button
              key={r.id}
              onClick={() => {
                setOpen(false)
                input.current?.blur()
                nav(`/contracts/signatures?${new URLSearchParams({ q: q.trim(), id: r.id })}`)
              }}
              className="flex w-full items-center gap-3 border-t border-line px-4 py-2.5 text-left hover:bg-surface-2/60"
            >
              <FileSignature className="size-4 shrink-0 text-accent" />
              <span className="min-w-0 flex-1">
                <span className="block truncate text-sm font-medium">{r.title}</span>
                <span className="block truncate text-xs text-muted">wartet auf Unterschrift · {r.signers.map((s) => s.name).join(', ')}</span>
              </span>
            </button>
          ))}
          {total > 0 && (
            <button onClick={all} className="flex w-full items-center justify-between border-t border-line px-4 py-2.5 text-sm font-medium text-accent hover:bg-surface-2/60">
              {total === 1 ? '1 Treffer' : `Alle ${total} Treffer anzeigen`}
              <ArrowRight className="size-4" />
            </button>
          )}
        </div>
      )}
    </div>
  )
}
