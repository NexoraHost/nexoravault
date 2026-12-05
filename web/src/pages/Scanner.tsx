import { useEffect, useState } from 'react'
import { AlertTriangle, CheckCircle2, Copy, ScanLine } from 'lucide-react'
import { api, loadFeatures } from '../api'
import { useApp, useMeta } from '../app'
import { fmtDateTime } from '../format'
import { TagPicker } from '../components/Pickers'
import { Button, Card, CardHeader, Field, Select, useToast } from '../ui'

interface ScannerInfo {
  feature: boolean
  dir: string
  suggested_folder: string
  main_taken: boolean
  docker: boolean
  mine: {
    folder: string
    space_id: string
    enabled: boolean
    main: boolean
    tag_ids: string[]
    last_file: string | null
    last_at: string | null
    last_error: string
    imported: number
  } | null
}

const SHARE_CMD = 'curl -fsSL https://github.com/nexorahost/nexoravault/releases/latest/download/install.sh | sudo bash -s -- --scanner-share'

function CopyLine({ text }: { text: string }) {
  const toast = useToast()
  return (
    <div className="flex gap-2">
      <code className="min-w-0 flex-1 overflow-x-auto whitespace-nowrap rounded-md bg-bg px-3 py-2 font-mono text-xs">{text}</code>
      <Button variant="secondary" icon={<Copy className="size-4" />} onClick={() => navigator.clipboard.writeText(text).then(() => toast.ok('Kopiert'))} aria-label="Kopieren" />
    </div>
  )
}

export default function ScannerTab() {
  const { me, spaces } = useApp()
  const toast = useToast()
  const [info, setInfo] = useState<ScannerInfo | null>(null)
  const [busy, setBusy] = useState(false)
  const editable = spaces.filter((s) => s.role !== 'viewer')
  const [form, setForm] = useState({ enabled: true, space_id: '', tag_ids: [] as string[], main: false })
  const { meta, reload } = useMeta(form.space_id || null)
  const load = () =>
    api<ScannerInfo>('/scanner')
      .then((i) => {
        setInfo(i)
        setForm({
          enabled: i.mine?.enabled ?? true,
          space_id: i.mine?.space_id ?? editable[0]?.id ?? '',
          tag_ids: i.mine?.tag_ids ?? [],
          main: i.mine?.main ?? (me.is_admin && !i.main_taken),
        })
      })
      .catch(toast.error)
  useEffect(() => {
    load()
  }, []) // eslint-disable-line react-hooks/exhaustive-deps
  if (!info) return null

  const save = async (enabled: boolean) => {
    setBusy(true)
    try {
      await api('/scanner', { method: 'PUT', body: { ...form, enabled } })
      toast.ok(enabled ? 'Scanner-Ordner eingerichtet' : 'Scanner-Ordner für dich ausgeschaltet')
      await load()
    } catch (e) {
      toast.error(e)
    } finally {
      setBusy(false)
    }
  }
  const switchFeature = async (on: boolean) => {
    try {
      const f = (await loadFeatures(true)).features
      await api('/settings/features', { method: 'PUT', body: { ...f, scanner: on } })
      await loadFeatures(true)
      await load()
    } catch (e) {
      toast.error(e)
    }
  }

  const mine = info.mine
  const active = info.feature && mine?.enabled
  const folder = mine?.folder ?? info.suggested_folder

  return (
    <div className="max-w-3xl space-y-6">
      <Card>
        <CardHeader
          title={
            <span className="flex items-center gap-2">
              <ScanLine className="size-4 text-accent" /> Scanner-Ordner
            </span>
          }
          subtitle="Dein Scanner speichert in einen Netzwerkordner – NexoraVault holt die Dateien ab und legt sie in deinem Bereich ab. Kein Hochladen nötig."
        />
        <div className="space-y-4 px-5 py-4 text-sm">
          {!info.feature ? (
            me.is_admin ? (
              <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-line px-3.5 py-3">
                <span>Der Scanner-Ordner ist ausgeschaltet.</span>
                <Button onClick={() => switchFeature(true)}>Einschalten</Button>
              </div>
            ) : (
              <p className="text-muted">Der Scanner-Ordner ist ausgeschaltet. Ein Administrator kann ihn unter Einstellungen → Funktionen einschalten.</p>
            )
          ) : (
            <>
              <div className="grid gap-3 sm:grid-cols-2">
                <Field label="Scans ablegen in">
                  <Select value={form.space_id} onChange={(e) => setForm((f) => ({ ...f, space_id: e.target.value, tag_ids: [] }))}>
                    {editable.map((s) => (
                      <option key={s.id} value={s.id}>
                        {s.name}
                      </option>
                    ))}
                  </Select>
                </Field>
                <Field label="Tags für jeden Scan">
                  <TagPicker spaceId={form.space_id} tags={meta?.tags ?? []} value={form.tag_ids} onChange={(v) => setForm((f) => ({ ...f, tag_ids: v }))} onCreated={reload} />
                </Field>
              </div>
              {me.is_admin && (
                <label className="flex items-start gap-2">
                  <input type="checkbox" className="mt-1" checked={form.main} onChange={(e) => setForm((f) => ({ ...f, main: e.target.checked }))} />
                  <span>
                    Auch Dateien direkt im Hauptordner gehören mir
                    <span className="block text-xs text-muted">Für Scanner, die keinen Unterordner kennen. {info.main_taken && !mine?.main ? 'Bisher ist das bei einer anderen Person eingestellt – das wird ersetzt.' : ''}</span>
                  </span>
                </label>
              )}
              <div className="flex flex-wrap gap-2">
                <Button loading={busy} onClick={() => save(true)}>
                  {active ? 'Speichern' : 'Für mich einschalten'}
                </Button>
                {active && (
                  <Button variant="ghost" onClick={() => save(false)}>
                    Für mich ausschalten
                  </Button>
                )}
              </div>
              {active && mine && (
                <div className="space-y-1 rounded-lg border border-line px-3.5 py-3">
                  <p className="flex items-center gap-2 font-medium">
                    <CheckCircle2 className="size-4 text-ok" /> Aktiv – dein Ordner: <code className="font-mono">scanner/{folder}</code>
                    {mine.main && <span className="text-xs font-normal text-muted">(und der Hauptordner)</span>}
                  </p>
                  <p className="text-xs text-muted">
                    {mine.imported} übernommen
                    {mine.last_at ? ` · zuletzt ${fmtDateTime(mine.last_at)}: ${mine.last_file}` : ''}
                  </p>
                  {mine.last_error && (
                    <p className="flex items-start gap-1.5 text-xs text-bad">
                      <AlertTriangle className="mt-0.5 size-3.5 shrink-0" /> {mine.last_file}: {mine.last_error} (liegt jetzt im Unterordner „fehler“)
                    </p>
                  )}
                </div>
              )}
              {me.is_admin && (
                <button onClick={() => switchFeature(false)} className="text-xs text-muted hover:text-bad">
                  Scanner-Ordner für alle ausschalten
                </button>
              )}
            </>
          )}
        </div>
      </Card>

      {info.feature && (
        <Card>
          <CardHeader title="Scanner verbinden" subtitle="So kommt der Ordner ins Netzwerk – einmalig, für alle Personen gemeinsam." />
          <div className="space-y-4 px-5 py-4 text-sm">
            {info.docker ? (
              <>
                <p>
                  Bei Docker liegt der Ordner auf dem Server unter <code className="font-mono">./data/scanner</code> (neben der docker-compose.yml). Gib diesen Ordner im Netzwerk frei – z. B. mit der
                  Freigabe deines NAS/Servers – oder lass den Scanner per FTP/SFTP dort hinein speichern.
                </p>
                <p className="text-xs text-muted">Wichtig: Dateien müssen für NexoraVault lesbar und löschbar sein (Benutzer mit ID 10001 bzw. Gruppe mit Schreibrecht).</p>
              </>
            ) : (
              <>
                <p>Einmal auf dem Server ausführen – richtet den Windows-Netzwerkordner (SMB) ein und zeigt Benutzer und Passwort:</p>
                {me.is_admin ? <CopyLine text={SHARE_CMD} /> : <p className="text-muted">Das erledigt ein Administrator.</p>}
                <p>
                  Danach im Scanner (oder am PC) als Ziel eintragen: <code className="font-mono">\\SERVER\scanner\{folder}</code> – „SERVER“ ist der Name oder die IP-Adresse des Servers im Heimnetz.
                </p>
              </>
            )}
            <ul className="list-disc space-y-1 pl-5 text-xs text-muted">
              <li>Jede Person hat ihren eigenen Unterordner – Scans landen nur in dem Bereich, den sie selbst gewählt hat.</li>
              <li>Abgeholt wird, sobald der Scanner fertig geschrieben hat; danach ist die Datei aus dem Ordner weg.</li>
              <li>PDF, Bilder und Office-Dateien. Was nicht passt, landet im Unterordner „fehler“ mit einer Erklärung.</li>
              <li>Steht der Server im Internet und nicht bei dir zu Hause? Dann lieber „Scan an E-Mail“ und den E-Mail-Import nutzen – Netzwerkordner gehören nicht ins Internet.</li>
              {me.is_admin && info.dir && <li>Ordner auf dem Server: <code className="font-mono">{info.dir}</code></li>}
            </ul>
          </div>
        </Card>
      )}
    </div>
  )
}
