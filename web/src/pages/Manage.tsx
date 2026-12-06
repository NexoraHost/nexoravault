import { useDocTypes } from '../features'
import { useSearchParams } from 'react-router'
import { FileType, FolderTree, Tags, UserRound } from 'lucide-react'
import { invalidateMeta, useApp, useMeta } from '../app'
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
  const { spaces } = useApp()
  const [params, setParams] = useSearchParams()
  const kind = (KINDS.some((k) => k.id === params.get('kind')) ? params.get('kind') : 'tags') as Kind
  const { meta, reload } = useMeta(space?.id ?? null)
  const docTypes = useDocTypes()
  if (!space) return null
  const canEdit = space.role !== 'viewer'
  const go = (k: Kind) => {
    const next = new URLSearchParams(params)
    next.set('kind', k)
    setParams(next, { replace: true })
  }
  // Speicherpfade wirken nur auf den Ablage-Ordner – sonst gar nicht erst zeigen
  const kinds = KINDS.filter((k) => (k.id !== 'paths' || space.mirror || (meta?.paths.length ?? 0) > 0) && (k.id !== 'types' || docTypes))
  const current = kinds.find((k) => k.id === kind) ?? kinds[0]
  const shown = current.id
  return (
    <>
      <PageHeader title="Verwalten" subtitle={docTypes ? 'Tags, Absender und Dokumentarten – und wann NexoraVault sie automatisch vergibt.' : 'Tags und Absender – und wann NexoraVault sie automatisch vergibt.'} />
      <div className="max-w-4xl space-y-4">
        {/* Alles gilt ohnehin in allen eigenen Bereichen → keine Bereichsauswahl nötig */}
        {kinds.every((k) => k.id === 'tags' || k.id === 'correspondents') && spaces.every((s) => s.role === 'owner') ? null : picker}
        <div className="grid grid-cols-2 gap-1 rounded-lg border border-line p-1 sm:flex">
          {kinds.map((k) => (
            <button
              key={k.id}
              onClick={() => go(k.id)}
              className={cx(
                'flex shrink-0 items-center gap-2 rounded-md px-3 py-1.5 text-sm font-medium',
                shown === k.id ? 'bg-surface-2 text-fg' : 'text-muted hover:text-fg',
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
            key={space.id + shown}
            tall
            title={current.label}
            subtitle={
              shown === 'tags'
                ? space.role === 'owner'
                  ? 'Gelten in allen deinen Bereichen – einmal anlegen reicht'
                  : 'Gehören zu diesem geteilten Bereich'
                : shown === 'correspondents'
                  ? space.role === 'owner'
                    ? 'Gelten in allen deinen Bereichen – einmal anlegen reicht'
                    : 'Gehören zu diesem geteilten Bereich'
                : shown === 'paths'
                  ? 'Nur für den Ablage-Ordner: abweichender Ordner für bestimmte Dokumente. Ohne Eintrag gilt der Ordner-Aufbau des Bereichs.'
                  : undefined
            }
            spaceId={space.id}
            kind={shown}
            items={meta[shown]}
            onChange={() => {
              if (shown === 'tags' || shown === 'correspondents') invalidateMeta()
              reload()
            }}
            canEdit={canEdit}
            everywhere={(shown === 'tags' || shown === 'correspondents') && space.role === 'owner'}
          />
        )}
      </div>
    </>
  )
}
