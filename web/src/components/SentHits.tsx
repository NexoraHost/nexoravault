import { useEffect, useState } from 'react'
import { Link } from 'react-router'
import { FileSignature } from 'lucide-react'
import { api } from '../api'
import { useFeatures } from '../features'

/** Suche in den Dokumenten: Hinweis auf passende Verträge, die noch auf eine Unterschrift warten */
export default function SentHits({ q, space }: { q: string; space: string | null }) {
  const sign = useFeatures()?.features.sign
  const [n, setN] = useState(0)
  useEffect(() => {
    setN(0)
    if (!sign || !q.trim()) return
    let old = false
    api<{ total: number }>(`/signatures?${new URLSearchParams({ q, space: space ?? '', state: 'open', per_page: '1' })}`)
      .then((r) => !old && setN(r.total))
      .catch(() => {})
    return () => {
      old = true
    }
  }, [q, space, sign])
  if (!n) return null
  return (
    <Link to={`/contracts/signatures?${new URLSearchParams({ q })}`} className="mb-4 flex items-center gap-2 rounded-xl border border-line bg-surface px-4 py-3 text-sm hover:bg-surface-2/50">
      <FileSignature className="size-4 shrink-0 text-accent" />
      {n === 1 ? '1 passender Vertrag wartet' : `${n} passende Verträge warten`} noch auf eine Unterschrift
    </Link>
  )
}
