import { useEffect, useMemo, useState } from 'react'
import { Link, useSearchParams } from 'react-router'
import { Handshake, Plus } from 'lucide-react'
import { api, type Contract } from '../api'
import { useApp } from '../app'
import ContractTabs from '../components/ContractTabs'
import { CATEGORIES, daysUntil, fmtDate, fmtMoney, INTERVALS, relDays } from '../format'
import { Badge, Button, Card, cx, Empty, Loading, PageHeader, useToast } from '../ui'

export function statusText(c: Contract): { text: string; tone: 'ok' | 'warn' | 'bad' | 'neutral' | 'accent' } {
  const s = c.status
  if (s.state === 'ended') return { text: `beendet${s.earliest_end ? ` am ${fmtDate(s.earliest_end)}` : ''}`, tone: 'neutral' }
  if (s.state === 'cancelled') return { text: `gekündigt – endet ${s.earliest_end ? fmtDate(s.earliest_end) : 'bald'}`, tone: 'accent' }
  if (s.state === 'unknown') return { text: 'Laufzeit fehlt', tone: 'neutral' }
  if (s.anytime) return { text: `jederzeit kündbar · frühestens zum ${fmtDate(s.earliest_end)}`, tone: 'ok' }
  if (c.renewal_mode === 'none') return { text: `endet am ${fmtDate(s.earliest_end)}`, tone: 'neutral' }
  if (s.cancel_by) {
    const d = daysUntil(s.cancel_by)
    return { text: `kündbar bis ${fmtDate(s.cancel_by)} (${relDays(s.cancel_by)})`, tone: d <= 14 ? 'bad' : d <= 45 ? 'warn' : 'neutral' }
  }
  return { text: 'läuft', tone: 'neutral' }
}

export default function Contracts() {
  const { space, spaces, revision } = useApp()
  const [list, setList] = useState<Contract[] | null>(null)
  const [showEnded, setShowEnded] = useState(false)
  const [params, setParams] = useSearchParams()
  const art = (['versicherung', 'andere'] as const).find((a) => a === params.get('art')) ?? 'alle'
  const setArt = (a: string) => {
    const next = new URLSearchParams(params)
    if (a === 'alle') next.delete('art')
    else next.set('art', a)
    setParams(next, { replace: true })
  }
  const toast = useToast()

  useEffect(() => {
    api<Contract[]>('/contracts' + (space ? `?space=${space}` : ''))
      .then(setList)
      .catch(toast.error)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [space, revision])

  const counts = useMemo(() => {
    const live = (list ?? []).filter((c) => c.status.state !== 'ended')
    const ins = live.filter((c) => c.category === 'versicherung').length
    return { alle: live.length, versicherung: ins, andere: live.length - ins }
  }, [list])

  const { active, ended, monthly } = useMemo(() => {
    const all = (list ?? []).filter((c) => (art === 'alle' ? true : art === 'versicherung' ? c.category === 'versicherung' : c.category !== 'versicherung'))
    const active = all.filter((c) => c.status.state !== 'ended')
    // Dringende Kündigungsfristen zuerst
    active.sort((a, b) => (a.status.anytime || !a.status.cancel_by ? '9' : a.status.cancel_by).localeCompare(b.status.anytime || !b.status.cancel_by ? '9' : b.status.cancel_by) || a.title.localeCompare(b.title))
    return { active, ended: all.filter((c) => c.status.state === 'ended'), monthly: active.reduce((s, c) => s + c.monthly_cents, 0) }
  }, [list, art])

  if (!list) return <Loading />
  return (
    <>
      <PageHeader
        title="Verträge"
        subtitle={active.length ? `${active.length} laufend · ${fmtMoney(monthly)} im Monat · ${fmtMoney(monthly * 12)} im Jahr` : undefined}
        actions={
          spaces.some((s) => s.role !== 'viewer') && (
            <Link to="/contracts/new">
              <Button icon={<Plus className="size-4" />}>Vertrag anlegen</Button>
            </Link>
          )
        }
      />
      <ContractTabs />
      {list.length === 0 ? (
        <Card>
          <Empty
            icon={<Handshake className="size-5" />}
            title="Noch keine Verträge"
            text="Strom, Handy, Versicherungen, Streaming, Fitnessstudio … Trag deine Verträge ein, dann erinnert dich NexoraVault rechtzeitig vor jeder Kündigungsfrist und zeigt, was dich alles zusammen kostet."
            action={
              <Link to="/contracts/new">
                <Button icon={<Plus className="size-4" />}>Ersten Vertrag anlegen</Button>
              </Link>
            }
          />
        </Card>
      ) : (
        <>
          {counts.versicherung > 0 && counts.andere > 0 && (
            <div className="mb-4 inline-flex max-w-full flex-wrap gap-1 rounded-lg border border-line p-1">
              {(
                [
                  ['alle', 'Alle'],
                  ['versicherung', 'Versicherungen'],
                  ['andere', 'Andere Verträge'],
                ] as const
              ).map(([k, label]) => (
                <button
                  key={k}
                  onClick={() => setArt(k)}
                  className={cx('rounded-md px-3 py-1.5 text-sm font-medium', art === k ? 'bg-surface-2 text-fg' : 'text-muted hover:text-fg')}
                >
                  {label} <span className="text-xs font-normal text-muted tabular-nums">{counts[k]}</span>
                </button>
              ))}
            </div>
          )}
          {art === 'versicherung' && active.length > 0 && (
            <p className="mb-3 text-sm text-muted">Versicherungen verlängern sich jedes Jahr – NexoraVault erinnert dich rechtzeitig vor jeder Kündigungsfrist, damit du Beiträge vergleichen kannst.</p>
          )}
          {active.length > 0 ? <ContractList items={active} /> : <Card className="px-5 py-6 text-sm text-muted">Keine laufenden Verträge in dieser Auswahl.</Card>}
          {ended.length > 0 && (
            <div className="mt-6">
              <button onClick={() => setShowEnded(!showEnded)} className="text-sm text-muted hover:text-fg">
                {showEnded ? 'Beendete ausblenden' : `${ended.length} beendete Verträge anzeigen`}
              </button>
              {showEnded && (
                <div className="mt-3 opacity-70">
                  <ContractList items={ended} />
                </div>
              )}
            </div>
          )}
        </>
      )}
    </>
  )
}

function ContractList({ items }: { items: Contract[] }) {
  return (
    <Card className="divide-y divide-line overflow-hidden">
      {items.map((c) => {
        const s = statusText(c)
        return (
          <Link key={c.id} to={`/contracts/${c.id}`} className="flex items-start gap-3 px-4 py-3.5 hover:bg-surface-2/50 sm:items-center sm:gap-4 sm:px-5">
            <div className="min-w-0 flex-1">
              <div className="line-clamp-2 font-medium break-words">{c.title}</div>
              <div className="line-clamp-2 text-sm text-muted sm:truncate">
                {[c.provider, CATEGORIES[c.category], c.renewal_mode === 'renew' && c.status.state === 'active' && (c.renewal_months === 12 ? 'verlängert sich jährlich' : `verlängert sich um ${c.renewal_months} Monate`)].filter(Boolean).join(' · ')}
              </div>
              <div className="mt-1.5 sm:hidden">
                <Badge tone={s.tone}>{s.text}</Badge>
              </div>
            </div>
            <div className="hidden sm:block">
              <Badge tone={s.tone}>{s.text}</Badge>
            </div>
            <div className={cx('shrink-0 text-right tabular-nums sm:w-32', c.amount_cents === 0 && 'text-muted')}>
              <div className="font-medium">{c.amount_cents ? fmtMoney(c.amount_cents) : '–'}</div>
              <div className="text-xs text-muted">{INTERVALS[c.billing_interval]}</div>
            </div>
          </Link>
        )
      })}
    </Card>
  )
}
