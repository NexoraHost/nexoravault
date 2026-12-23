import { useState } from 'react'
import { CalendarClock, FileSearch, ShieldCheck } from 'lucide-react'
import { api } from '../api'
import { Button, Field, Input } from '../ui'

export default function Login({ setup, onDone }: { setup: boolean; onDone: () => void }) {
  const [username, setUsername] = useState('')
  const [email, setEmail] = useState('')
  const [password, setPassword] = useState('')
  const [password2, setPassword2] = useState('')
  const [code, setCode] = useState('')
  const [second, setSecond] = useState(false)
  const [otp, setOtp] = useState('')
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)

  const submit = async (e: React.FormEvent) => {
    e.preventDefault()
    setError('')
    if (setup && password !== password2) return setError('Die Passwörter stimmen nicht überein')
    setBusy(true)
    try {
      if (setup) await api('/setup', { body: { username, email, password, setup_code: code } })
      else {
        const r = await api<{ ok: boolean; second_factor?: boolean }>('/auth/login', { body: { username, password, code: otp } })
        // Passwort stimmt, jetzt fehlt noch der Code vom Handy
        if (r.second_factor) return setSecond(true)
      }
      onDone()
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="grid min-h-dvh lg:grid-cols-2">
      <div className="hidden flex-col justify-between border-r border-line bg-surface p-12 lg:flex">
        <div className="flex items-center gap-3">
          <img src="/icon.svg" alt="" className="size-9" />
          <span className="text-lg font-semibold">NexoraVault</span>
        </div>
        <div className="max-w-md">
          <h1 className="text-3xl font-semibold leading-tight">Dokumente, Verträge und Fristen – an einem Ort, auf deinem Server.</h1>
          <ul className="mt-8 space-y-5 text-sm text-muted">
            <li className="flex gap-3">
              <FileSearch className="size-5 shrink-0 text-accent" />
              Jedes Dokument durchsuchbar – auch Scans und Handyfotos.
            </li>
            <li className="flex gap-3">
              <CalendarClock className="size-5 shrink-0 text-accent" />
              Kündigungsfristen und Termine im Blick, mit Erinnerung per Mail.
            </li>
            <li className="flex gap-3">
              <ShieldCheck className="size-5 shrink-0 text-accent" />
              Verschlüsselt gespeichert. Deine Daten verlassen deinen Server nicht.
            </li>
          </ul>
        </div>
        <p className="text-xs text-muted">
          Kostenlos und quelloffen – ein Projekt von{' '}
          <a href="https://nexorahost.com" target="_blank" rel="noopener" className="text-fg hover:underline">
            NexoraHost
          </a>
        </p>
      </div>
      <div className="flex items-center justify-center p-6">
        <form onSubmit={submit} className="w-full max-w-sm">
          <div className="mb-8 flex items-center gap-3 lg:hidden">
            <img src="/icon.svg" alt="" className="size-9" />
            <span className="text-lg font-semibold">NexoraVault</span>
          </div>
          <h2 className="text-2xl font-semibold">{setup ? 'Willkommen!' : 'Anmelden'}</h2>
          <p className="mt-1 text-sm text-muted">{setup ? 'Lege dein Konto an. Du wirst Administrator und kannst später weitere Personen einladen.' : 'Schön, dass du da bist.'}</p>
          <div className="mt-6 space-y-4">
            {setup && (
              <Field label="Einrichtungscode" hint="Steht auf dem Server: am Ende der Installation, mit „journalctl -u nexoravault | grep Einrichtungscode“ oder in der Datei setup-code im Datenverzeichnis. Schützt davor, dass ein Fremder schneller ist.">
                <Input value={code} onChange={(e) => setCode(e.target.value.toUpperCase())} required autoComplete="off" spellCheck={false} placeholder="XXXX-XXXX-XXXX-XXXX" className="font-mono tracking-wider" />
              </Field>
            )}
            <Field label={setup ? 'Benutzername' : 'Benutzername oder E-Mail'}>
              <Input value={username} onChange={(e) => setUsername(e.target.value)} autoComplete="username" autoFocus required />
            </Field>
            {setup && (
              <Field label="E-Mail" hint="Für Erinnerungen an Fristen. Kannst du auch später eintragen.">
                <Input type="email" value={email} onChange={(e) => setEmail(e.target.value)} autoComplete="email" />
              </Field>
            )}
            <Field label="Passwort" hint={setup ? 'Mindestens 10 Zeichen' : undefined}>
              <Input type="password" value={password} onChange={(e) => setPassword(e.target.value)} autoComplete={setup ? 'new-password' : 'current-password'} required minLength={setup ? 10 : undefined} />
            </Field>
            {setup && (
              <Field label="Passwort wiederholen">
                <Input type="password" value={password2} onChange={(e) => setPassword2(e.target.value)} autoComplete="new-password" required />
              </Field>
            )}
            {second && (
              <Field label="Code aus deiner Authenticator-App" hint="Handy nicht da? Gib einen deiner Notfallcodes ein.">
                <Input value={otp} onChange={(e) => setOtp(e.target.value)} autoComplete="one-time-code" autoFocus required className="font-mono tracking-wider" />
              </Field>
            )}
            {error && <p className="rounded-lg border border-bad/30 bg-bad/10 px-3 py-2 text-sm text-bad">{error}</p>}
            <Button type="submit" loading={busy} className="w-full">
              {setup ? 'Konto anlegen' : 'Anmelden'}
            </Button>
          </div>
        </form>
      </div>
    </div>
  )
}
