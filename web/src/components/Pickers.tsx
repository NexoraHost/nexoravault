import { useState } from 'react'
import { Plus } from 'lucide-react'
import { invalidateMeta } from '../app'
import { api, type MetaItem } from '../api'
import { Select, TagChip, useToast } from '../ui'

const NEW = '__new__'

/** Auswahl eines Absenders oder einer Dokumentart, mit „Neu anlegen“. */
export function MetaSelect({ spaceId, kind, items, value, onChange, onCreated, placeholder, disabled }: {
  spaceId: string
  kind: 'correspondents' | 'types' | 'paths'
  items: MetaItem[]
  value: string | null
  onChange: (id: string | null) => void
  onCreated: () => void
  placeholder: string
  disabled?: boolean
}) {
  const toast = useToast()
  const pick = async (v: string) => {
    if (v !== NEW) return onChange(v || null)
    const name = window
      .prompt(kind === 'correspondents' ? 'Name des Absenders (z. B. „Stadtwerke München“)' : kind === 'paths' ? 'Name des Speicherpfads (z. B. „Nach Absender und Jahr“) – die Vorlage änderst du unter Einstellungen → Bereiche' : 'Name der Dokumentart (z. B. „Rechnung“)')
      ?.trim()
    if (!name) return
    try {
      const { id } = await api<{ id: string }>(`/spaces/${spaceId}/${kind}`, { body: kind === 'paths' ? { name, path: '{correspondent}/{created_year}/{title}', match_algo: 'none' } : { name } })
      onCreated()
      onChange(id)
    } catch (e) {
      toast.error(e)
    }
  }
  return (
    <Select value={value ?? ''} onChange={(e) => pick(e.target.value)} disabled={disabled}>
      <option value="">{placeholder}</option>
      {items.map((i) => (
        <option key={i.id} value={i.id}>
          {i.name}
        </option>
      ))}
      <option value={NEW}>+ Neu anlegen …</option>
    </Select>
  )
}

const COLORS = ['#8b5cf6', '#3b82f6', '#06b6d4', '#10b981', '#84cc16', '#f59e0b', '#f97316', '#ef4444', '#ec4899', '#64748b']

export function TagPicker({ spaceId, tags, value, onChange, onCreated, disabled }: {
  spaceId: string
  tags: MetaItem[]
  value: string[]
  onChange: (ids: string[]) => void
  onCreated: () => void
  disabled?: boolean
}) {
  const toast = useToast()
  const [adding, setAdding] = useState(false)
  const available = tags.filter((t) => !value.includes(t.id))
  const add = async (v: string) => {
    setAdding(false)
    if (!v) return
    if (v !== NEW) return onChange([...value, v])
    const name = window.prompt('Neues Tag')?.trim()
    if (!name) return
    try {
      const { id } = await api<{ id: string }>(`/spaces/${spaceId}/tags`, { body: { name, color: COLORS[tags.length % COLORS.length] } })
      invalidateMeta() // Tags gelten in allen eigenen Bereichen
      onCreated()
      onChange([...value, id])
    } catch (e) {
      toast.error(e)
    }
  }
  return (
    <div className="flex flex-wrap items-center gap-1.5">
      {value.map((id) => {
        const t = tags.find((x) => x.id === id)
        return t ? <TagChip key={id} name={t.name} color={t.color} onRemove={disabled ? undefined : () => onChange(value.filter((x) => x !== id))} /> : null
      })}
      {!disabled &&
        (adding ? (
          <Select autoFocus defaultValue="" onChange={(e) => add(e.target.value)} onBlur={() => setAdding(false)} className="h-8 w-auto! py-1 text-xs">
            <option value="">Tag wählen …</option>
            {available.map((t) => (
              <option key={t.id} value={t.id}>
                {t.name}
              </option>
            ))}
            <option value={NEW}>+ Neues Tag …</option>
          </Select>
        ) : (
          <button type="button" onClick={() => setAdding(true)} className="inline-flex items-center gap-1 rounded-full border border-dashed border-line px-2 py-0.5 text-xs text-muted hover:border-muted hover:text-fg">
            <Plus className="size-3" /> Tag
          </button>
        ))}
    </div>
  )
}
