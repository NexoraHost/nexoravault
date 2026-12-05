import { useSearchParams } from 'react-router'
import { FileType, FolderTree, Tags, UserRound } from 'lucide-react'
import { invalidateMeta, useMeta } from '../app'
import { cx, Loading, PageHeader } from '../ui'
import { MetaList, useSpacePick } from './Settings'

const KINDS = [
  { id: 'tags', label: 'Tags', icon: Tags },
  { id: 'correspondents', label: 'Absender', icon: UserRound },
  { id: 'types', label: 'Dokumentarten', icon: FileType },
  { id: 'paths', label: 'Speicherpfade', icon: FolderTree },
] as const
type Kind = (typeof KINDS)[number]['id']

/** Verwalten (wie in Paperless): Tags, Absender, Dokumentarten und Speicherpfade an einem Ort */
export default function Manage() {
  const [space, picker] = useSpacePick()
  const [params, setParams] = useSearchParams()
  const kind = (KINDS.some((k) => k.id === params.get('kind')) ? params.get('kind') : 'tags') as Kind
  const { meta, reload } = useMeta(space?.id ?? null)
  if (!space) return null
  const canEdit = space.role !== 'viewer'
  const go = (k: Kind) => {
    const next = new URLSearchParams(params)
    next.set('kind', k)
    setParams(next, { replace: true })
  }
  const current = KINDS.find((k) => k.id === kind)!
  return (
    <>
      <PageHeader title="Verwalten" subtitle="Tags, Absender, Dokumentarten und Speicherpfade – mit Regeln, wann sie automatisch vergeben werden." />
      <div className="max-w-4xl space-y-4">
        {picker}
        <div className="grid grid-cols-2 gap-1 rounded-lg border border-line p-1 sm:flex">
          {KINDS.map((k) => (
            <button
              key={k.id}
              onClick={() => go(k.id)}
              className={cx(
                'flex shrink-0 items-center gap-2 rounded-md px-3 py-1.5 text-sm font-medium',
                kind === k.id ? 'bg-surface-2 text-fg' : 'text-muted hover:text-fg',
              )}
            >
              <k.icon className="size-4" />
              {k.label}
              {meta && <span className="text-xs font-normal text-muted tabular-nums">{meta[k.id].length}</span>}
            </button>
          ))}
        </div>
        {!meta ? (
          <Loading />
        ) : (
          <MetaList
            key={space.id + kind}
            tall
            title={current.label}
            subtitle={
              kind === 'tags'
                ? space.role === 'owner'
                  ? 'Gelten in allen deinen Bereichen – einmal anlegen reicht'
                  : 'Gehören zu diesem geteilten Bereich'
                : kind === 'paths'
                  ? 'In welchem Ordner und unter welchem Namen Dokumente im Ablage-Ordner liegen'
                  : undefined
            }
            spaceId={space.id}
            kind={kind}
            items={meta[kind]}
            onChange={() => {
              if (kind === 'tags') invalidateMeta()
              reload()
            }}
            canEdit={canEdit}
            everywhere={kind === 'tags' && space.role === 'owner'}
          />
        )}
      </div>
    </>
  )
}
