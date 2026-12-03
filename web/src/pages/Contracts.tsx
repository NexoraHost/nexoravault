import { useEffect, useMemo, useState } from 'react'
import { Link } from 'react-router'
import { Handshake, Plus } from 'lucide-react'
import { api, type Contract } from '../api'
import { useApp } from '../app'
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
  const { space, revision, targetSpace } = useApp()
  const [list, setList] = useState<Contract[] | null>(null)
  const [showEnded, setShowEnded] = useState(false)
  const toast = useToast()

  useEffect(() => {
    api<Contract[]>('/contracts' + (space ? `?space=${space}` : ''))
      .then(setList)
      .catch(toast.error)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [space, revision])

  const { active, ended, monthly } = useMemo(() => {
    const all = list ?? []
    const active = all.filter((c) => c.status.state !== 'ended')
    // Dringende Kündigungsfristen zuerst
    active.sort((a, b) => (a.status.anytime || !a.status.cancel_by ? '9' : a.status.cancel_by).localeCompare(b.status.anytime || !b.status.cancel_by ? '9' : b.status.cancel_by) || a.title.localeCompare(b.title))
    return { active, ended: all.filter((c) => c.status.state === 'ended'), monthly: active.reduce((s, c) => s + c.monthly_cents, 0) }
  }, [list])

  if (!list) return <Loading />
  return (
    <>
      <PageHeader
        title="Verträge"
        subtitle={active.length ? `${active.length} laufend · ${fmtMoney(monthly)} im Monat · ${fmtMoney(monthly * 12)} im Jahr` : undefined}
        actions={
          targetSpace && (
            <Link to="/contracts/new">
              <Button icon={<Plus className="size-4" />}>Vertrag anlegen</Button>
            </Link>
          )
        }
      />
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
          <ContractList items={active} />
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
          <Link key={c.id} to={`/contracts/${c.id}`} className="flex flex-wrap items-center gap-x-4 gap-y-1 px-5 py-3.5 hover:bg-surface-2/50">
            <div className="min-w-0 flex-1 basis-60">
              <div className="truncate font-medium">{c.title}</div>
              <div className="truncate text-sm text-muted">{[c.provider, CATEGORIES[c.category]].filter(Boolean).join(' · ')}</div>
            </div>
            <Badge tone={s.tone}>{s.text}</Badge>
            <div className={cx('w-32 text-right tabular-nums', c.amount_cents === 0 && 'text-muted')}>
              <div className="font-medium">{c.amount_cents ? fmtMoney(c.amount_cents) : '–'}</div>
              <div className="text-xs text-muted">{INTERVALS[c.billing_interval]}</div>
            </div>
          </Link>
        )
      })}
    </Card>
  )
}
