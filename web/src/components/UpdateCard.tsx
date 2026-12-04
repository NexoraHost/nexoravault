import { useEffect, useRef, useState } from 'react'
import { ArrowUpCircle, CheckCircle2, Copy, ExternalLink, Loader2, RefreshCw } from 'lucide-react'
import { api } from '../api'
import { fmtAgo, fmtDate } from '../format'
import { Badge, Button, Card, CardHeader, useToast } from '../ui'

export interface UpdateInfo {
  current: string
  available: boolean
  mode: 'native' | 'docker' | 'watchtower' | 'manual'
  releases: string
  latest: { version: string; name: string; notes: string; url: string; published_at: string; checked_at: string; error: string } | null
  job: { status: 'queued' | 'running' | 'done' | 'failed'; detail: string; log: string } | null
}

// Für die Seitenleiste: einmal pro Sitzung nachsehen (nur Administratoren)
let cached: Promise<UpdateInfo> | null = null
export function loadUpdate(fresh = false) {
  if (!cached || fresh) cached = api<UpdateInfo>('/update')
  return cached
}

const CMDS: Record<string, string> = {
  docker: 'docker compose pull && docker compose up -d',
  manual: 'curl -fsSL https://github.com/nexorahost/nexoravault/releases/latest/download/install.sh | sudo bash',
}

export default function UpdateCard() {
  const toast = useToast()
  const [info, setInfo] = useState<UpdateInfo | null>(null)
  const [busy, setBusy] = useState<'' | 'check' | 'install'>('')
  const [waiting, setWaiting] = useState(false)
  const startVersion = useRef('')

  useEffect(() => {
    loadUpdate(true).then(setInfo).catch(toast.error)
  }, []) // eslint-disable-line react-hooks/exhaustive-deps

  // Während des Updates nachsehen; nach dem Neustart des Dienstes die Seite neu laden
  useEffect(() => {
    if (!waiting) return
    const t = setInterval(async () => {
      try {
        const i = await api<UpdateInfo>('/update')
        setInfo(i)
        if (i.current !== startVersion.current) {
          toast.ok(`Update auf ${i.current} installiert`)
          setTimeout(() => window.location.reload(), 1200)
          setWaiting(false)
        } else if (i.job?.status === 'failed') {
          setWaiting(false)
        }
      } catch {
        // Dienst startet gerade neu
      }
    }, 3000)
    return () => clearInterval(t)
  }, [waiting]) // eslint-disable-line react-hooks/exhaustive-deps

  if (!info) return null
  const l = info.latest
  const check = async () => {
    setBusy('check')
    try {
      const i = await api<UpdateInfo>('/update/check', { method: 'POST' })
      setInfo(i)
      cached = Promise.resolve(i)
      if (i.latest?.error) toast.error(i.latest.error)
      else if (!i.available) toast.ok('NexoraVault ist aktuell')
    } catch (e) {
      toast.error(e)
    } finally {
      setBusy('')
    }
  }
  const install = async () => {
    setBusy('install')
    try {
      startVersion.current = info.current
      setInfo(await api<UpdateInfo>('/update/install', { method: 'POST' }))
      setWaiting(true)
    } catch (e) {
      toast.error(e)
    } finally {
      setBusy('')
    }
  }
  const running = waiting || info.job?.status === 'queued' || info.job?.status === 'running'
  const cmd = CMDS[info.mode]

  return (
    <Card className="md:col-span-2">
      <CardHeader
        title={
          <span className="flex items-center gap-2">
            <ArrowUpCircle className="size-4 text-accent" /> Update
          </span>
        }
        subtitle={`Installiert: Version ${info.current}`}
        actions={
          <Button variant="ghost" icon={<RefreshCw className={busy === 'check' ? 'size-4 animate-spin' : 'size-4'} />} onClick={check} disabled={!!busy || running}>
            Jetzt suchen
          </Button>
        }
      />
      <div className="space-y-4 px-5 py-4 text-sm">
        {running ? (
          <div className="flex items-start gap-3 rounded-lg border border-accent/30 bg-accent/10 px-3.5 py-3">
            <Loader2 className="mt-0.5 size-4 shrink-0 animate-spin text-accent" />
            <div>
              <div className="font-medium">Update auf {l?.version} läuft …</div>
              <div className="text-xs text-muted">Das dauert meist unter einer Minute. NexoraVault startet danach neu, diese Seite lädt sich dann von selbst.</div>
            </div>
          </div>
        ) : info.available && l ? (
          <div className="rounded-lg border border-ok/30 bg-ok/10 px-3.5 py-3">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div>
                <div className="font-medium">Version {l.version} ist verfügbar</div>
                <div className="text-xs text-muted">Veröffentlicht am {fmtDate(l.published_at)}</div>
              </div>
              <div className="flex flex-wrap gap-2">
                <a href={l.url} target="_blank" rel="noopener noreferrer" className="inline-flex items-center gap-1.5 rounded-lg px-3 py-2 text-sm text-muted hover:text-fg">
                  Was ist neu <ExternalLink className="size-3.5" />
                </a>
                {(info.mode === 'native' || info.mode === 'watchtower') && (
                  <Button icon={<ArrowUpCircle className="size-4" />} loading={busy === 'install'} onClick={install}>
                    Jetzt aktualisieren
                  </Button>
                )}
              </div>
            </div>
            {cmd && (
              <div className="mt-3">
                <p className="mb-1.5 text-xs text-muted">
                  {info.mode === 'docker' ? 'Auf dem Server (im Ordner mit der docker-compose.yml) ausführen – Daten bleiben erhalten:' : 'Auf dem Server ausführen – Daten bleiben erhalten. Danach geht das nächste Update per Knopfdruck:'}
                </p>
                <div className="flex gap-2">
                  <code className="min-w-0 flex-1 overflow-x-auto whitespace-nowrap rounded-md bg-bg px-3 py-2 font-mono text-xs">{cmd}</code>
                  <Button variant="secondary" icon={<Copy className="size-4" />} onClick={() => navigator.clipboard.writeText(cmd).then(() => toast.ok('Kopiert'))} aria-label="Kopieren" />
                </div>
                {info.mode === 'docker' && <p className="mt-1.5 text-xs text-muted">Tipp: Mit Watchtower geht es auch hier per Knopfdruck – siehe docker-compose.yml.</p>}
              </div>
            )}
          </div>
        ) : (
          <div className="flex items-center gap-2 text-muted">
            <CheckCircle2 className="size-4 text-ok" />
            {l && !l.error ? 'NexoraVault ist auf dem neuesten Stand.' : l?.error ? 'Konnte nicht nachsehen.' : 'Noch nicht nachgesehen.'}
          </div>
        )}
        {info.job?.status === 'failed' && !running && (
          <div className="rounded-lg border border-bad/30 bg-bad/10 px-3.5 py-3 text-xs">
            <div className="font-medium text-bad">{info.job.detail || 'Update fehlgeschlagen'}</div>
            {info.job.log && <pre className="mt-2 max-h-40 overflow-auto whitespace-pre-wrap text-muted">{info.job.log}</pre>}
          </div>
        )}
        {info.job?.status === 'done' && !running && !info.available && <Badge tone="ok">Update auf {info.job.detail} installiert</Badge>}
        {l?.notes && info.available && (
          <details className="text-xs text-muted">
            <summary className="cursor-pointer select-none hover:text-fg">Änderungen in {l.version}</summary>
            <pre className="mt-2 max-h-64 overflow-auto whitespace-pre-wrap font-sans">{l.notes}</pre>
          </details>
        )}
        <p className="text-xs text-muted">
          {l?.checked_at ? `Zuletzt nachgesehen ${fmtAgo(l.checked_at)}. ` : ''}NexoraVault fragt dafür nur GitHub nach der neuesten Version – es werden keine Daten übertragen. Abschaltbar unter Funktionen.
        </p>
      </div>
    </Card>
  )
}
