import { useEffect, useState } from 'react'
import { Check, Leaf, X } from 'lucide-react'
import { api } from '../api'
import { Button, Card, CardHeader, useToast } from '../ui'

type Paper = {
  enabled: boolean
  year?: { year: string; paper: number; digital: number }
  years?: { year: string; paper: number; digital: number }[]
  months?: { month: string; paper: number; digital: number }[]
  senders?: { name: string; count: number; last: string; again: boolean }[]
  switched?: number
}

const MONTHS = ['Jan', 'Feb', 'Mär', 'Apr', 'Mai', 'Jun', 'Jul', 'Aug', 'Sep', 'Okt', 'Nov', 'Dez']

/** „Weniger Papier“: was kam per Post, was digital – und wer auf Online-Post umstellen könnte */
export default function PaperCard({ space, revision }: { space: string | null; revision: number }) {
  const [p, setP] = useState<Paper | null>(null)
  const toast = useToast()
  const load = () =>
    api<Paper>('/paper' + (space ? `?space=${space}` : ''))
      .then(setP)
      .catch(() => setP(null))
  useEffect(() => {
    load()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [space, revision])
  if (!p?.enabled || !p.year || !p.months) return null
  const total12 = p.months.reduce((s, m) => s + m.paper + m.digital, 0)
  if (total12 === 0) return null
  const { paper, digital } = p.year
  const yearTotal = paper + digital
  const pct = yearTotal ? Math.round((digital / yearTotal) * 100) : 0
  // Immer die letzten 12 Monate zeigen, auch leere
  const now = new Date()
  const months = Array.from({ length: 12 }, (_, i) => {
    const d = new Date(now.getFullYear(), now.getMonth() - 11 + i, 1)
    const key = `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}`
    return p.months!.find((m) => m.month === key) ?? { month: key, paper: 0, digital: 0 }
  })
  const max = Math.max(1, ...months.map((m) => m.paper + m.digital))
  const rate = (y: { paper: number; digital: number }) => (y.paper + y.digital ? Math.round((y.digital / (y.paper + y.digital)) * 100) : 0)
  const years = (p.years ?? []).filter((y) => y.paper + y.digital > 0)
  const prevYear = years.find((y) => y.year === String(Number(p.year!.year) - 1))
  const change = prevYear ? pct - rate(prevYear) : null
  const mark = async (name: string, state: 'switched' | 'impossible') => {
    try {
      await api('/paper/senders', { method: 'POST', body: { name, state } })
      toast.ok(state === 'switched' ? `Super – „${name}“ als umgestellt gemerkt` : `„${name}“ wird nicht mehr vorgeschlagen`)
      load()
    } catch (e) {
      toast.error(e)
    }
  }
  return (
    <Card>
      <CardHeader
        title={
          <span className="flex items-center gap-2">
            <Leaf className="size-4 text-emerald-500" /> Weniger Papier
          </span>
        }
        subtitle="Was per Post kam und was schon digital – und wo du auf Online-Post umstellen kannst."
      />
      <div className="grid gap-6 px-5 py-4 md:grid-cols-2">
        <div>
          <div className="flex items-baseline gap-2">
            <span className="text-2xl font-semibold tabular-nums">{pct} %</span>
            <span className="text-sm text-muted">papierlos in {p.year.year}</span>
          </div>
          <div className="mt-1 text-sm text-muted">
            {digital} digital · {paper} per Post{p.switched ? ` · ${p.switched} Absender umgestellt` : ''}
            {change !== null && (
              <span className={change > 0 ? 'ml-1 text-ok' : change < 0 ? 'ml-1 text-warn' : 'ml-1'}>
                · {change > 0 ? '+' : ''}
                {change} Punkte ggü. {prevYear!.year}
              </span>
            )}
          </div>
          <div className="mt-2 h-2 overflow-hidden rounded-full bg-amber-500/30">
            <div className="h-full rounded-full bg-emerald-500" style={{ width: `${pct}%` }} />
          </div>
          <div className="mt-4 flex h-20 items-end gap-1.5" aria-label="Je Monat: digital und per Post">
            {months.map((m) => {
              const t = m.paper + m.digital
              return (
                <div key={m.month} className="flex min-w-0 flex-1 flex-col items-center gap-1" title={`${m.digital} digital, ${m.paper} per Post`}>
                  <div className="flex w-full flex-col justify-end overflow-hidden rounded-t" style={{ height: `${Math.max(t ? 4 : 1, (t / max) * 56)}px`, opacity: t ? 1 : 0.25 }}>
                    <div className="bg-amber-500/80" style={{ flexGrow: m.paper || 0 }} />
                    <div className="bg-emerald-500/80" style={{ flexGrow: m.digital || (t ? 0 : 1) }} />
                  </div>
                  <span className="text-[10px] text-muted">{MONTHS[Number(m.month.slice(5, 7)) - 1]}</span>
                </div>
              )
            })}
          </div>
          <div className="mt-2 flex gap-4 text-xs text-muted">
            <span className="flex items-center gap-1.5"><span className="size-2 rounded-full bg-emerald-500" /> digital</span>
            <span className="flex items-center gap-1.5"><span className="size-2 rounded-full bg-amber-500" /> per Post</span>
          </div>
          {years.length > 1 && (
            <div className="mt-4">
              <div className="mb-1.5 text-xs font-semibold text-muted">Jahresvergleich (papierlos)</div>
              <div className="space-y-1">
                {years.map((y) => (
                  <div key={y.year} className="flex items-center gap-2 text-xs" title={`${y.digital} digital, ${y.paper} per Post`}>
                    <span className={y.year === p.year!.year ? 'w-10 font-medium tabular-nums' : 'w-10 tabular-nums text-muted'}>{y.year}</span>
                    <div className="h-2 flex-1 overflow-hidden rounded-full bg-amber-500/25">
                      <div className="h-full rounded-full bg-emerald-500" style={{ width: `${rate(y)}%` }} />
                    </div>
                    <span className="w-10 text-right tabular-nums text-muted">{rate(y)} %</span>
                  </div>
                ))}
              </div>
            </div>
          )}
        </div>
        <div>
          <div className="mb-2 text-xs font-semibold text-muted">Auf Online-Post umstellen</div>
          {p.senders && p.senders.length > 0 ? (
            <ul className="space-y-2">
              {p.senders.map((s) => (
                <li key={s.name} className="rounded-lg border border-line px-3 py-2">
                  <div className="text-sm font-medium">{s.name}</div>
                  <div className="text-xs text-muted">
                    {s.again ? 'kommt trotz Umstellung weiter per Post – noch mal im Kundenportal prüfen' : `${s.count} Briefe per Post in 12 Monaten – im Kundenportal „Online-Rechnung“ oder „elektronisches Postfach“ wählen`}
                  </div>
                  <div className="mt-2 flex gap-2">
                    <Button variant="secondary" className="px-2.5 py-1 text-xs" icon={<Check className="size-3.5" />} onClick={() => mark(s.name, 'switched')}>
                      Umgestellt
                    </Button>
                    <Button variant="ghost" className="px-2.5 py-1 text-xs" icon={<X className="size-3.5" />} onClick={() => mark(s.name, 'impossible')}>
                      Geht nicht
                    </Button>
                  </div>
                </li>
              ))}
            </ul>
          ) : (
            <p className="text-sm text-muted">
              Gerade kein Absender, der dir regelmäßig Papier schickt.{paper > 0 ? ' Sobald jemand öfter per Post schreibt, steht er hier.' : ' Weiter so!'}
            </p>
          )}
        </div>
      </div>
    </Card>
  )
}
