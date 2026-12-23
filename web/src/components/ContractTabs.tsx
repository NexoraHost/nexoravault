import { NavLink } from 'react-router'
import { useFeatures } from '../features'
import { cx } from '../ui'

export const CONTRACT_PAGES = [
  { to: '/contracts', label: 'Meine Verträge' },
  { to: '/contracts/signatures', label: 'Unterschriften' },
  { to: '/contracts/templates', label: 'Vorlagen' },
]

/** Unterpunkte des Vertragsbereichs (Handy; am Rechner stehen sie im Menü links) */
export default function ContractTabs() {
  if (!useFeatures()?.features.sign) return null
  return (
    <nav className="mb-4 flex gap-1 rounded-lg border border-line p-1 md:hidden">
      {CONTRACT_PAGES.map((p) => (
        <NavLink key={p.to} to={p.to} end className={({ isActive }) => cx('flex-auto rounded-md px-1 py-1.5 text-center text-[13px] font-medium min-[360px]:text-sm', isActive ? 'bg-surface-2 text-fg' : 'text-muted')}>
          {p.label === 'Meine Verträge' ? 'Verträge' : p.label}
        </NavLink>
      ))}
    </nav>
  )
}
