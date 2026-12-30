import { createContext, Fragment, Suspense, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { BrowserRouter, Link, NavLink, Navigate, Route, Routes, useLocation, useNavigate } from 'react-router'
import { Tags, ArrowUpCircle, CalendarClock, Camera, FileText, FolderLock, KeyRound, LayoutDashboard, Layers, ListFilter, LogOut, Settings as SettingsIcon, Upload as UploadIcon, Handshake, Share2, LockOpen } from 'lucide-react'
import { api, ApiError, loadViews, onViewsChanged, setUnauthorizedHandler, spaceLabel, upload, type Me, type SavedView, type Space, type SpaceMeta, type Status } from './api'
import { Button, cx, Loading, Modal, Select, ToastProvider, useToast } from './ui'
import Login from './pages/Login'
import { lazyPage, PageError } from './lazyPage'
const Overview = lazyPage(() => import('./pages/Overview'))
const Documents = lazyPage(() => import('./pages/Documents'))
const DocumentView = lazyPage(() => import('./pages/DocumentView'))
const Contracts = lazyPage(() => import('./pages/Contracts'))
const ContractEdit = lazyPage(() => import('./pages/ContractEdit'))
const Deadlines = lazyPage(() => import('./pages/Deadlines'))
const Settings = lazyPage(() => import('./pages/Settings'))
const Scan = lazyPage(() => import('./pages/Scan'))
const Manage = lazyPage(() => import('./pages/Manage'))
const Trash = lazyPage(() => import('./pages/Trash'))
const Shares = lazyPage(() => import('./pages/Shares'))
const Signatures = lazyPage(() => import('./pages/Signatures'))
const Templates = lazyPage(() => import('./pages/Templates'))
const TemplateEdit = lazyPage(() => import('./pages/Templates').then((m) => ({ default: m.TemplateEdit })))
const Sign = lazyPage(() => import('./pages/Sign'))
import { loadUpdate } from './components/UpdateCard'
import { CONTRACT_PAGES } from './components/ContractTabs'
import GlobalSearch from './components/GlobalSearch'
import { fmtSize, setTimeZone } from './format'
import { dropDrafts } from './drafts'
import { useFeatures } from './features'
import { nativeApp, scheduleCalendarSync } from './native'
import { clearShared, dropOldShared, readShared } from './shared'

interface Ctx {
  me: Me
  status: Status
  spaces: Space[]
  spacesLoaded: boolean
  /** null = alle Bereiche */
  space: string | null
  setSpace: (id: string | null) => void
  reloadSpaces: () => Promise<void>
  reloadMe: () => Promise<void>
  /** Nach geänderten Einstellungen (z. B. E-Mail-Versand), damit alle Seiten es sofort wissen */
  reloadStatus: () => Promise<void>
  /** Bereich für neue Einträge: der gewählte oder der erste bearbeitbare */
  targetSpace: Space | undefined
  /** Beim Hochladen wird nach dem Bereich gefragt („Alle Bereiche“ gewählt) */
  mustPick: boolean
  uploadFiles: (files: File[], spaceId?: string) => Promise<string[]>
  uploading: number | null
  /** Erhöht sich nach jedem Upload – Listen laden dann neu. */
  revision: number
  bump: () => void
  /** Notfall-Schlüssel wurde gesichert → Erinnerung ausblenden */
  keyBackedUp: () => void
}

const AppCtx = createContext<Ctx>(null as never)
export const useApp = () => useContext(AppCtx)

/** Stammdaten (Tags, Absender, Arten) eines Bereichs, mit Zwischenspeicher. */
const metaCache = new Map<string, Promise<SpaceMeta>>()
export function useMeta(spaceId: string | null | undefined) {
  const [meta, setMeta] = useState<SpaceMeta | null>(null)
  const [tick, setTick] = useState(0)
  useEffect(() => {
    if (!spaceId) return setMeta(null)
    let p = metaCache.get(spaceId)
    if (!p) {
      p = api<SpaceMeta>(`/spaces/${spaceId}/meta`)
      metaCache.set(spaceId, p)
      p.catch(() => metaCache.delete(spaceId))
    }
    let live = true
    p.then((m) => live && setMeta(m)).catch(() => {})
    return () => {
      live = false
    }
  }, [spaceId, tick])
  const reload = useCallback(() => {
    if (spaceId) metaCache.delete(spaceId)
    setTick((t) => t + 1)
  }, [spaceId])
  return { meta, reload }
}
/** Stammdaten aller Bereiche (für Filter über alle Bereiche hinweg). */
export function useAllMeta() {
  const { spaces } = useApp()
  const [metas, setMetas] = useState<Map<string, SpaceMeta>>(new Map())
  const [tick, setTick] = useState(0)
  const ids = spaces.map((s) => s.id).join(',')
  useEffect(() => {
    let live = true
    Promise.all(
      spaces.map((s) => {
        let p = metaCache.get(s.id)
        if (!p) {
          p = api<SpaceMeta>(`/spaces/${s.id}/meta`)
          metaCache.set(s.id, p)
          p.catch(() => metaCache.delete(s.id))
        }
        return p.then((m) => [s.id, m] as const).catch(() => null)
      }),
    ).then((list) => live && setMetas(new Map(list.filter(Boolean) as [string, SpaceMeta][])))
    return () => {
      live = false
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ids, tick])
  const reload = useCallback(() => {
    spaces.forEach((s) => metaCache.delete(s.id))
    setTick((t) => t + 1)
  }, [spaces])
  return { metas, reload }
}

/** Gespeicherte Ansichten (Seitenleiste, Übersicht) */
export function useViews() {
  const [views, setViews] = useState<SavedView[]>([])
  useEffect(() => {
    const load = () => loadViews().then(setViews).catch(() => {})
    load()
    return onViewsChanged(load)
  }, [])
  return views
}

export function invalidateMeta(spaceId?: string) {
  if (spaceId) metaCache.delete(spaceId)
  else metaCache.clear()
}

/** Erinnerung für Admins, bis der Notfall-Schlüssel gesichert ist. */
function KeyReminder() {
  const navigate = useNavigate()
  const { pathname, search } = useLocation()
  if (pathname === '/settings' && search.includes('tab=security')) return null
  return (
    <div className="mb-4 flex flex-col gap-3 rounded-xl border border-warn/40 bg-warn/10 px-4 py-3 text-sm sm:flex-row sm:items-center">
      <KeyRound className="size-5 shrink-0 text-warn" />
      <p className="flex-1">
        <strong>Notfall-Schlüssel noch nicht gesichert.</strong> Ohne ihn lassen sich deine verschlüsselten Dokumente aus einer Sicherung nicht wiederherstellen.
      </p>
      <Button variant="secondary" onClick={() => navigate('/settings?tab=security')} className="shrink-0">
        Jetzt sichern
      </Button>
    </div>
  )
}

function Shell({ me, status, onLogout, reloadMe, reloadStatus }: { me: Me; status: Status; onLogout: () => void; reloadMe: () => Promise<void>; reloadStatus: () => Promise<void> }) {
  const onDocs = useLocation().pathname === '/documents'
  const [spaces, setSpaces] = useState<Space[]>([])
  const [space, setSpaceState] = useState<string | null>(() => {
    try {
      return localStorage.getItem('nv-space') || null
    } catch {
      return null
    }
  })
  const [uploading, setUploading] = useState<number | null>(null)
  const [revision, setRevision] = useState(0)
  const [keyReminder, setKeyReminder] = useState(!!status.key_backup_needed)
  const [dragging, setDragging] = useState(false)
  const toast = useToast()
  const loaded = useRef(false)

  const reloadSpaces = useCallback(async () => {
    const s = await api<Space[]>('/spaces')
    setSpaces(s)
    loaded.current = true
  }, [])
  useEffect(() => {
    reloadSpaces().catch(() => {})
  }, [reloadSpaces])

  const setSpace = useCallback((id: string | null) => {
    setSpaceState(id)
    try {
      if (id) localStorage.setItem('nv-space', id)
      else localStorage.removeItem('nv-space')
    } catch {
      /* egal */
    }
  }, [])
  // Gewählter Bereich existiert nicht mehr → alle
  useEffect(() => {
    if (loaded.current && space && !spaces.some((s) => s.id === space)) setSpace(null)
  }, [spaces, space, setSpace])

  // Bereiche, in die jemand anderes einen eingetragen hat, nur nehmen, wenn sie ausgewählt sind
  const targetSpace = useMemo(() => spaces.find((s) => s.id === space && s.role !== 'viewer') ?? spaces.find((s) => s.role !== 'viewer' && !s.invited), [spaces, space])

  const writable = useMemo(() => spaces.filter((s) => s.role !== 'viewer'), [spaces])
  // „Alle Bereiche“ gewählt und mehrere möglich → vor dem Hochladen fragen, wohin
  const mustPick = (writable.length > 1 || writable.some((s) => s.invited)) && !writable.some((s) => s.id === space)
  const [ask, setAsk] = useState<{ files: File[]; done: (ids: string[]) => void } | null>(null)

  const doUpload = useCallback(
    async (files: File[], sid: string | undefined) => {
      if (!sid || files.length === 0) {
        toast.error('Kein Bereich mit Schreibrechten vorhanden')
        return []
      }
      setUploading(0)
      try {
        const res = await upload(sid, files, setUploading)
        const dups = res.files.filter((f) => f.duplicate).length
        const created = res.files.length - dups
        const into = spaces.length > 1 ? ` in „${spaces.find((s) => s.id === sid)?.name ?? ''}“` : ''
        toast.ok(created === 1 ? `Dokument${into} hochgeladen – Text wird erkannt` : `${created} Dokumente${into} hochgeladen${dups ? `, ${dups} waren schon vorhanden` : ''}`)
        if (created === 0 && dups) toast.ok('Diese Datei ist schon vorhanden')
        setRevision((r) => r + 1)
        return res.files.map((f) => f.id)
      } catch (e) {
        toast.error(e)
        return []
      } finally {
        setUploading(null)
      }
    },
    [spaces, toast],
  )
  const uploadFiles = useCallback(
    async (files: File[], spaceId?: string) => {
      if (!spaceId && mustPick && files.length) return new Promise<string[]>((done) => setAsk({ files, done }))
      return doUpload(files, spaceId ?? targetSpace?.id)
    },
    [mustPick, doUpload, targetSpace],
  )
  const closeAsk = useCallback(() => {
    setAsk((a) => {
      a?.done([])
      return null
    })
  }, [])

  // Datei irgendwo ins Fenster ziehen
  useEffect(() => {
    let depth = 0
    const hasFiles = (e: DragEvent) => e.dataTransfer?.types.includes('Files')
    const enter = (e: DragEvent) => {
      if (!hasFiles(e)) return
      depth++
      setDragging(true)
    }
    const leave = () => {
      depth = Math.max(0, depth - 1)
      if (depth === 0) setDragging(false)
    }
    const over = (e: DragEvent) => hasFiles(e) && e.preventDefault()
    const drop = (e: DragEvent) => {
      if (!hasFiles(e)) return
      e.preventDefault()
      depth = 0
      setDragging(false)
      const files = Array.from(e.dataTransfer?.files ?? [])
      if (files.length) uploadFiles(files)
    }
    window.addEventListener('dragenter', enter)
    window.addEventListener('dragleave', leave)
    window.addEventListener('dragover', over)
    window.addEventListener('drop', drop)
    return () => {
      window.removeEventListener('dragenter', enter)
      window.removeEventListener('dragleave', leave)
      window.removeEventListener('dragover', over)
      window.removeEventListener('drop', drop)
    }
  }, [uploadFiles])

  const ctx: Ctx = { me, status, spaces, spacesLoaded: loaded.current, space, setSpace, reloadSpaces, reloadMe, reloadStatus, targetSpace, mustPick, uploadFiles, uploading, revision, bump: () => setRevision((r) => r + 1), keyBackedUp: () => setKeyReminder(false) }

  return (
    <AppCtx.Provider value={ctx}>
      <SharedFiles />
      <CalendarAutoSync />
      <div className="min-h-dvh md:flex">
        <Sidebar onLogout={onLogout} />
        <main className="min-w-0 flex-1 pb-24 md:pb-10">
          <TopBar />
          {/* Suche immer oben – auf jeder Seite */}
          {/* Handy: auf der Dokumente-Seite hat die Liste ihr eigenes Suchfeld – nicht zwei übereinander */}
          <div className={cx('sticky top-[53px] z-20 border-b border-line bg-bg/85 px-4 py-2.5 backdrop-blur md:top-0 md:block md:px-8 md:py-3', onDocs && 'hidden')}>
            <GlobalSearch className="mx-auto max-w-6xl" />
          </div>
          <div className="mx-auto max-w-6xl px-4 pt-4 md:px-8 md:pt-6">
            {keyReminder && <KeyReminder />}
            <div className="md:hidden">
              <SpacePicker className="mb-4" />
            </div>
            {/* Seiten werden erst beim Öffnen geladen – der Start bleibt klein */}
            <PageError>
            <Suspense fallback={<Loading />}>
            <Routes>
              <Route path="/" element={<Overview />} />
              <Route path="/documents" element={<Documents />} />
              <Route path="/documents/:id" element={<DocumentView />} />
              <Route path="/contracts" element={<Contracts />} />
              <Route path="/contracts/new" element={<ContractEdit />} />
              <Route path="/contracts/:id" element={<ContractEdit />} />
              <Route path="/deadlines" element={<Deadlines />} />
              <Route path="/deadlines/:id" element={<Deadlines />} />
              <Route path="/scan" element={<Scan />} />
              <Route path="/trash" element={<Trash />} />
              <Route path="/shares" element={<Shares />} />
              <Route path="/contracts/signatures" element={<Signatures />} />
              <Route path="/contracts/templates" element={<Templates />} />
              <Route path="/contracts/templates/new" element={<TemplateEdit key="new" />} />
              <Route path="/contracts/templates/:id" element={<TemplateEdit />} />
              <Route path="/manage" element={<Manage />} />
              <Route path="/settings/*" element={<Settings />} />
              <Route path="*" element={<Navigate to="/" replace />} />
            </Routes>
            </Suspense>
            </PageError>
          </div>
        </main>
        <BottomNav />
      </div>
      {dragging && (
        <div className="pointer-events-none fixed inset-0 z-50 grid place-items-center bg-accent/10 backdrop-blur-[2px]">
          <div className="rounded-2xl border-2 border-dashed border-accent bg-surface px-10 py-8 text-center shadow-2xl">
            <UploadIcon className="mx-auto mb-3 size-8 text-accent" />
            <p className="font-semibold">Loslassen zum Hochladen</p>
            {!mustPick && spaces.length > 1 && <p className="mt-1 text-sm text-muted">in „{targetSpace?.name ?? '–'}“</p>}
          </div>
        </div>
      )}
      <Modal open={!!ask} onClose={closeAsk} title={ask && ask.files.length > 1 ? `${ask.files.length} Dateien – in welchen Bereich?` : 'In welchen Bereich?'}>
        <div className="space-y-2">
          {writable.map((s) => (
            <button
              key={s.id}
              onClick={() => {
                const a = ask
                setAsk(null)
                if (a) doUpload(a.files, s.id).then(a.done)
              }}
              className="flex w-full items-center gap-3 rounded-lg border border-line px-4 py-3 text-left hover:border-accent hover:bg-surface-2"
            >
              <FolderLock className="size-4 shrink-0 text-accent" />
              <span className="flex-1 font-medium">{spaceLabel(s)}</span>
              <span className="text-xs text-muted">{s.members > 1 && !s.invited ? `geteilt · ` : ''}{s.documents} {s.documents === 1 ? 'Dokument' : 'Dokumente'}</span>
            </button>
          ))}
        </div>
        <p className="mt-3 text-xs text-muted">Tipp: Wählst du links einen Bereich aus, landet alles ohne Nachfrage direkt dort.</p>
      </Modal>
      {uploading !== null && (
        <div className="fixed inset-x-0 top-0 z-[60] h-1 bg-surface-2">
          <div className="h-full bg-accent transition-all" style={{ width: `${Math.max(uploading, 5)}%` }} />
        </div>
      )}
    </AppCtx.Provider>
  )
}

const NAV = [
  { to: '/', label: 'Übersicht', icon: LayoutDashboard, end: true },
  { to: '/documents', label: 'Dokumente', icon: FileText },
  { to: '/contracts', label: 'Verträge', icon: Handshake },
  { to: '/deadlines', label: 'Fristen', icon: CalendarClock },
  { to: '/manage', label: 'Verwalten', icon: Tags },
  { to: '/settings', label: 'Einstellungen', icon: SettingsIcon },
]

function Logo({ compact }: { compact?: boolean }) {
  return (
    <div className="flex min-w-0 items-center gap-2.5">
      <img src="/icon.svg" alt="" className="size-8 shrink-0" />
      <div className="min-w-0 leading-tight">
        <div className="truncate font-semibold">NexoraVault</div>
        {!compact && <div className="text-[11px] text-muted">Dokumente · Verträge · Fristen</div>}
      </div>
    </div>
  )
}

function SpacePicker({ className }: { className?: string }) {
  const { spaces, space, setSpace } = useApp()
  if (spaces.length < 2) return null
  return (
    <Select value={space ?? ''} onChange={(e) => setSpace(e.target.value || null)} className={className} aria-label="Bereich">
      <option value="">Alle Bereiche</option>
      {spaces.map((s) => (
        <option key={s.id} value={s.id}>
          {s.name}
        </option>
      ))}
    </Select>
  )
}

function UploadButtons({ compact }: { compact?: boolean }) {
  const { uploadFiles, uploading, spaces, targetSpace, mustPick } = useApp()
  const nav = useNavigate()
  const fileRef = useRef<HTMLInputElement>(null)
  const pick = (e: React.ChangeEvent<HTMLInputElement>) => {
    const files = Array.from(e.target.files ?? [])
    e.target.value = ''
    if (files.length) uploadFiles(files)
  }
  return (
    <div className={cx('flex gap-2', compact ? '' : 'flex-col')}>
      <input ref={fileRef} type="file" multiple hidden accept="application/pdf,image/*,.txt,.doc,.docx,.odt,.xls,.xlsx,.eml" onChange={pick} />
      <Button icon={<UploadIcon className="size-4" />} onClick={() => fileRef.current?.click()} loading={uploading !== null} className={compact ? 'px-3' : 'w-full'} aria-label="Hochladen">
        {compact ? <span className="hidden min-[400px]:inline">Hochladen</span> : 'Hochladen'}
      </Button>
      <Button variant="secondary" icon={<Camera className="size-4" />} onClick={() => nav('/scan')} className={cx(compact ? 'px-3' : 'w-full', 'md:hidden')} aria-label="Scannen">
        {compact ? <span className="hidden min-[400px]:inline">Scannen</span> : 'Scannen'}
      </Button>
      {!compact && spaces.length > 1 && (
        <p className="px-1 text-center text-[11px] text-muted">{mustPick ? 'Du wählst beim Hochladen den Bereich' : `landet in „${targetSpace?.name}“`}</p>
      )}
    </div>
  )
}

function SpaceList() {
  const { spaces, space, setSpace } = useApp()
  const nav = useNavigate()
  const { pathname } = useLocation()
  const pick = (id: string | null) => {
    setSpace(id)
    // Bereich wählen zeigt dessen Dokumente (außer man ist gerade bei Verträgen/Fristen)
    if (!['/contracts', '/deadlines'].some((p) => pathname.startsWith(p))) nav('/documents')
  }
  const item = (active: boolean) => cx('flex w-full items-center gap-2 rounded-lg px-3 py-1.5 text-left text-sm transition-colors', active ? 'bg-surface-2 text-fg' : 'text-muted hover:bg-surface-2/60 hover:text-fg')
  // Allein mit einem Bereich: nichts zu wählen – die Liste würde nur verwirren
  if (spaces.length < 2 && spaces.every((s) => s.members <= 1)) return null
  return (
    <div>
      <div className="mb-1 flex items-center justify-between px-3 text-[11px] font-semibold uppercase tracking-wide text-muted">
        Bereiche
        <NavLink to="/settings?tab=spaces" className="normal-case tracking-normal hover:text-fg" title="Bereiche verwalten und teilen">
          verwalten & teilen
        </NavLink>
      </div>
      {spaces.length > 1 && (
        <button onClick={() => pick(null)} className={item(space === null)}>
          <Layers className="size-4 shrink-0" />
          <span className="flex-1 truncate">Alle Bereiche</span>
        </button>
      )}
      {spaces.map((s) => (
        <div key={s.id} className="group relative">
          <button onClick={() => pick(s.id)} className={item(space === s.id || spaces.length === 1)} title={s.role === 'viewer' ? 'Nur ansehen' : undefined}>
            <FolderLock className="size-4 shrink-0" />
            <span className="flex-1 truncate">{s.name}</span>
            {s.members > 1 && <span className="text-[10px] text-muted group-hover:invisible" title={`${s.members} Personen`}>geteilt</span>}
            <span className={cx('text-xs tabular-nums text-muted', s.role === 'owner' && 'group-hover:invisible')}>{s.documents}</span>
          </button>
          {s.role === 'owner' && (
            <NavLink
              to={`/settings?tab=spaces&space=${s.id}`}
              className="absolute right-1.5 top-1/2 hidden -translate-y-1/2 items-center gap-1 rounded-md px-1.5 py-0.5 text-[11px] text-muted hover:bg-surface hover:text-fg group-hover:flex"
              title={`„${s.name}“ mit anderen teilen`}
            >
              <Share2 className="size-3.5" /> Freigeben
            </NavLink>
          )}
        </div>
      ))}
    </div>
  )
}

function ViewList() {
  const views = useViews().filter((v) => v.in_sidebar)
  const { pathname, search } = useLocation()
  if (!views.length) return null
  return (
    <div>
      <div className="mb-1 px-3 text-[11px] font-semibold uppercase tracking-wide text-muted">Ansichten</div>
      {views.map((v) => {
        const active = pathname === '/documents' && new URLSearchParams(search).get('view') === v.id
        return (
          <NavLink
            key={v.id}
            to={`/documents?${v.query}${v.query ? '&' : ''}view=${v.id}`}
            className={cx('flex items-center gap-2 rounded-lg px-3 py-1.5 text-sm transition-colors', active ? 'bg-surface-2 text-fg' : 'text-muted hover:bg-surface-2/60 hover:text-fg')}
          >
            <ListFilter className="size-4 shrink-0" />
            <span className="truncate">{v.name}</span>
          </NavLink>
        )
      })}
    </div>
  )
}

function Sidebar({ onLogout }: { onLogout: () => void }) {
  const { me } = useApp()
  const sign = useFeatures()?.features.sign
  return (
    <aside className="sticky top-0 hidden h-dvh w-64 shrink-0 flex-col border-r border-line bg-surface/60 px-4 py-5 md:flex">
      <Logo />
      <nav className="mt-6 flex flex-col gap-0.5">
        {NAV.map((n) => (
          <Fragment key={n.to}>
          <NavLink
            to={n.to}
            end={n.end}
            className={({ isActive }) => cx('flex items-center gap-3 rounded-lg px-3 py-2 text-sm font-medium transition-colors', isActive ? 'bg-surface-2 text-fg' : 'text-muted hover:bg-surface-2/60 hover:text-fg')}
          >
            <n.icon className="size-4" />
            {n.label}
          </NavLink>
          {n.to === '/contracts' && sign && (
            <div className="mb-1 ml-5 flex flex-col gap-0.5 border-l border-line pl-3">
              {CONTRACT_PAGES.map((p) => (
                <NavLink key={p.to} to={p.to} end={p.to === '/contracts'} className={({ isActive }) => cx('rounded-lg px-3 py-1.5 text-sm transition-colors', isActive ? 'font-medium text-accent' : 'text-muted hover:bg-surface-2/60 hover:text-fg')}>
                  {p.label}
                </NavLink>
              ))}
            </div>
          )}
          </Fragment>
        ))}
      </nav>
      <div className="mt-4">
        <UploadButtons />
      </div>
      <div className="-mx-1 mt-6 min-h-0 flex-1 space-y-5 overflow-y-auto px-1 pb-4">
        <SpaceList />
        <ViewList />
      </div>
      {me.is_admin && <UpdatePill />}
      <div className="flex items-center justify-between gap-2 border-t border-line pt-4 text-sm">
        <div className="min-w-0">
          <div className="truncate font-medium">{me.display_name || me.username}</div>
          <div className="truncate text-xs text-muted">{me.is_admin ? 'Administrator' : me.username}</div>
        </div>
        <button onClick={onLogout} className="rounded-md p-2 text-muted hover:bg-surface-2 hover:text-fg" title="Abmelden" aria-label="Abmelden">
          <LogOut className="size-4" />
        </button>
      </div>
    </aside>
  )
}

function UpdatePill() {
  const [v, setV] = useState('')
  useEffect(() => {
    loadUpdate()
      .then((i) => setV(i.available && i.latest ? i.latest.version : ''))
      .catch(() => {})
  }, [])
  if (!v) return null
  return (
    <Link to="/settings?tab=about" className="mb-3 flex items-center gap-2 rounded-lg border border-ok/30 bg-ok/10 px-3 py-2 text-xs font-medium text-ok hover:bg-ok/15">
      <ArrowUpCircle className="size-4" /> Update auf {v} verfügbar
    </Link>
  )
}

/** In der App: deutlich zeigen, wenn die Verbindung nicht verschlüsselt ist (http, nur im Heimnetz erlaubt). */
function InsecureChip() {
  if (!nativeApp || location.protocol !== 'http:') return null
  return (
    <Link
      to="/settings?tab=about"
      className="grid size-7 shrink-0 place-items-center rounded-full bg-warn/15 text-warn"
      title="Verbindung unverschlüsselt (http) – nur im Heimnetz unbedenklich"
      aria-label="Verbindung unverschlüsselt"
    >
      <LockOpen className="size-4" />
    </Link>
  )
}

function TopBar() {
  return (
    <div className="sticky top-0 z-30 flex items-center justify-between gap-3 border-b border-line bg-bg/85 px-4 py-2.5 backdrop-blur md:hidden">
      <div className="flex min-w-0 items-center gap-2">
        <Logo compact />
        <InsecureChip />
      </div>
      <UploadButtons compact />
    </div>
  )
}

/** Handy: 5 Punkte – „Verwalten“ liegt unter „Mehr“ (Einstellungen). */
function BottomNav() {
  const { pathname } = useLocation()
  return (
    <nav className="nv-safe-bottom fixed inset-x-0 bottom-0 z-40 grid grid-cols-[repeat(5,minmax(0,1fr))] border-t border-line bg-surface/95 backdrop-blur md:hidden">
      {NAV.filter((n) => n.to !== '/manage').map((n) => (
        <NavLink key={n.to} to={n.to} end={n.end} className={({ isActive }) => cx(isActive || (n.to === '/settings' && pathname.startsWith('/manage')) ? 'text-accent' : 'text-muted', 'flex flex-col items-center gap-0.5 pb-1.5 pt-2 text-[11px] font-medium')}>
          <n.icon className="size-5 shrink-0" />
          <span className="max-w-full truncate px-0.5">{n.label === 'Einstellungen' ? 'Mehr' : n.label}</span>
        </NavLink>
      ))}
    </nav>
  )
}

/** Handy-Kalender beim Start und beim Zurückkehren in die App abgleichen. */
function CalendarAutoSync() {
  useEffect(() => {
    scheduleCalendarSync(800)
    const onVis = () => document.visibilityState === 'visible' && scheduleCalendarSync(800)
    document.addEventListener('visibilitychange', onVis)
    return () => document.removeEventListener('visibilitychange', onVis)
  }, [])
  return null
}

/**
 * Über „Teilen → NexoraVault“ empfangene Dateien: immer erst zeigen und fragen. Auch fremde Webseiten
 * und Apps können etwas herüberreichen, und vielleicht hat jemand anderes geteilt.
 */
function SharedFiles() {
  const { me, uploadFiles, targetSpace, mustPick, spacesLoaded } = useApp()
  const loc = useLocation()
  const nav = useNavigate()
  const n = Number(new URLSearchParams(loc.search).get('shared') || 0)
  const [files, setFiles] = useState<File[] | null>(null)
  const taken = useRef('')
  const toast = useToast()
  useEffect(() => {
    // Die App gibt jede Datei nur einmal heraus – pro Aufruf also nur einmal lesen
    if (!(n > 0) || taken.current === loc.key) return
    taken.current = loc.key
    readShared(n)
      .catch(() => [])
      .then((f) => {
        if (f.length) return setFiles(f)
        clearShared()
        nav('/documents', { replace: true })
        toast.error('Die geteilten Dateien sind nicht mehr da. Bitte teile sie noch einmal.')
      })
  }, [n, loc.key]) // eslint-disable-line react-hooks/exhaustive-deps
  const close = useCallback(() => {
    setFiles(null)
    clearShared()
    nav('/documents', { replace: true })
  }, [nav])
  if (!files) return null
  const many = files.length > 1
  return (
    <Modal
      open
      onClose={close}
      title={many ? `${files.length} geteilte Dateien hochladen?` : 'Geteilte Datei hochladen?'}
      footer={
        <>
          <Button variant="ghost" onClick={close}>
            Verwerfen
          </Button>
          <Button
            disabled={!targetSpace && !mustPick}
            icon={<UploadIcon className="size-4" />}
            onClick={() => {
              close()
              uploadFiles(files)
            }}
          >
            Hochladen
          </Button>
        </>
      }
    >
      <ul className="max-h-60 space-y-1.5 overflow-y-auto text-sm">
        {files.map((f, i) => (
          <li key={i} className="flex items-center gap-2.5">
            <FileText className="size-4 shrink-0 text-accent" />
            <span className="min-w-0 flex-1 break-words">{f.name}</span>
            <span className="shrink-0 text-xs text-muted">{fmtSize(f.size)}</span>
          </li>
        ))}
      </ul>
      <p className="mt-4 text-sm text-muted">
        {targetSpace || mustPick
          ? `${mustPick ? 'Den Bereich wählst du im nächsten Schritt' : `Landet in „${targetSpace?.name}“`}, angemeldet als ${me.display_name || me.username}. Hast du nichts geteilt, wähle „Verwerfen“.`
          : spacesLoaded && 'Du hast in keinem Bereich Schreibrechte – hochladen geht deshalb nicht.'}
      </p>
    </Modal>
  )
}

function Gate() {
  const [status, setStatus] = useState<Status | null>(null)
  const [me, setMe] = useState<Me | null | undefined>(undefined)
  // War auf dieser Seite schon jemand angemeldet? Dann liegen noch dessen Daten im Speicher.
  const used = useRef(false)
  const toast = useToast()
  const loadMe = useCallback(async () => {
    try {
      const m = await api<Me>('/me')
      used.current = true
      dropDrafts(m.id)
      setMe(m)
    } catch {
      setMe(null)
    }
  }, [])
  useEffect(() => {
    api<Status>('/status').then(setStatus).catch(() => {})
    loadMe()
    setUnauthorizedHandler(() => {
      clearShared()
      setMe(null)
    })
    dropOldShared().catch(() => {})
  }, [loadMe])
  const logout = async () => {
    try {
      await api('/auth/logout', { method: 'POST' })
    } catch (e) {
      // Ohne Antwort des Servers gilt die Anmeldung weiter – das darf nicht nach „abgemeldet“ aussehen
      if (!(e instanceof ApiError && e.status === 401)) return toast.error('Abmelden hat nicht geklappt – du bist noch angemeldet. Bitte versuche es gleich noch einmal.')
    }
    invalidateMeta()
    dropDrafts()
    await clearShared()
    setMe(null)
  }
  if (status) setTimeZone(status.timezone, status.timezone_set)
  if (!status || me === undefined) return <Loading />
  if (!me)
    return (
      <Login
        setup={status.setup_needed}
        onDone={async () => {
          // Neu laden: nichts vom vorigen Nutzer (Ansichten, Tags, Zwischenspeicher) bleibt stehen
          if (used.current) return location.reload()
          // Nach der Anmeldung liefert der Server auch Version und Werkzeuge
          setStatus(await api<Status>('/status').catch(() => ({ ...status, setup_needed: false })))
          await loadMe()
        }}
      />
    )
  return <Shell me={me} status={status} onLogout={logout} reloadMe={loadMe} reloadStatus={() => api<Status>('/status').then(setStatus).catch(() => {})} />
}

export default function App() {
  return (
    <BrowserRouter>
      <ToastProvider>
        {/* Seite für Empfänger ohne Konto (Verträge unterschreiben) – ohne Anmeldung, ohne den Rest der App */}
        {location.pathname === '/sign' ? (
          <Suspense fallback={<Loading />}>
            <Sign />
          </Suspense>
        ) : (
          <Gate />
        )}
      </ToastProvider>
    </BrowserRouter>
  )
}

export function Section({ title, children, actions }: { title: string; children: ReactNode; actions?: ReactNode }) {
  return (
    <section className="mb-8">
      <div className="mb-3 flex items-center justify-between gap-3">
        <h2 className="text-sm font-semibold text-muted">{title}</h2>
        {actions}
      </div>
      {children}
    </section>
  )
}

export { FolderLock }
