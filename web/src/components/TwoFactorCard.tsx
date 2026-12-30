import { useState } from 'react'
import { Copy, ShieldCheck, Smartphone } from 'lucide-react'
import { api } from '../api'
import { useApp } from '../app'
import { copyText } from '../clipboard'
import { Badge, Button, Card, CardHeader, Field, Input, useToast } from '../ui'

/** Mein Konto: Zwei-Faktor-Anmeldung ein- und ausschalten */
export default function TwoFactorCard() {
  const { me, reloadMe } = useApp()
  const toast = useToast()
  const [step, setStep] = useState<'idle' | 'password' | 'scan' | 'codes' | 'off'>('idle')
  const [password, setPassword] = useState('')
  const [code, setCode] = useState('')
  const [setup, setSetup] = useState<{ secret: string; svg: string; uri: string } | null>(null)
  const [codes, setCodes] = useState<string[]>([])
  const [busy, setBusy] = useState(false)
  const run = (f: () => Promise<void>) => async (e: React.FormEvent) => {
    e.preventDefault()
    setBusy(true)
    try {
      await f()
      setCode('')
    } catch (err) {
      toast.error(err)
    } finally {
      setBusy(false)
    }
  }
  const start = run(async () => {
    setSetup(await api('/me/2fa/start', { body: { password } }))
    setPassword('')
    setStep('scan')
  })
  const enable = run(async () => {
    setCodes((await api<{ recovery_codes: string[] }>('/me/2fa/enable', { body: { code } })).recovery_codes)
    setSetup(null)
    setStep('codes')
    await reloadMe()
  })
  const disable = run(async () => {
    await api('/me/2fa/disable', { body: { password, code } })
    setPassword('')
    setStep('idle')
    toast.ok('Zwei-Faktor-Anmeldung ausgeschaltet')
    await reloadMe()
  })
  const back = (
    <Button variant="ghost" onClick={() => (setStep('idle'), setPassword(''), setCode(''))}>
      Abbrechen
    </Button>
  )
  const codeField = (label: string) => (
    <Field label={label}>
      <Input value={code} onChange={(e) => setCode(e.target.value)} autoComplete="one-time-code" required className="font-mono tracking-wider" />
    </Field>
  )
  const passwordField = (
    <Field label="Dein Passwort">
      <Input type="password" value={password} onChange={(e) => setPassword(e.target.value)} autoComplete="current-password" required autoFocus />
    </Field>
  )
  return (
    <Card>
      <CardHeader title="Zwei-Faktor-Anmeldung" subtitle="Zusätzlich zum Passwort ein Code vom Handy. Wichtig, wenn NexoraVault aus dem Internet erreichbar ist." actions={<Badge tone={me.two_factor ? 'ok' : 'neutral'}>{me.two_factor ? 'an' : 'aus'}</Badge>} />
      <div className="px-5 py-4 text-sm">
        {step === 'idle' &&
          (me.two_factor ? (
            <Button variant="ghost" onClick={() => setStep('off')}>
              Ausschalten
            </Button>
          ) : (
            <Button icon={<ShieldCheck className="size-4" />} onClick={() => setStep('password')}>
              Einrichten
            </Button>
          ))}
        {step === 'password' && (
          <form onSubmit={start} className="space-y-3">
            {passwordField}
            <div className="flex gap-2">
              <Button type="submit" loading={busy}>
                Weiter
              </Button>
              {back}
            </div>
          </form>
        )}
        {step === 'scan' && setup && (
          <form onSubmit={enable} className="space-y-3">
            <p>
              Du brauchst eine Authenticator-App auf dem Handy, z. B. Aegis, Google oder Microsoft Authenticator. NexoraVault bringt keine eigene mit. Scanne damit diesen Code:
            </p>
            <img src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(setup.svg)}`} alt="QR-Code für die Authenticator-App" className="size-48 rounded-lg bg-white p-2" />
            <div className="space-y-2 rounded-lg border border-line p-3">
              <p className="font-medium">Authenticator-App auf diesem Gerät?</p>
              <div className="flex flex-wrap gap-2">
                {/* Nur am Handy: Am PC gibt es dafür meist kein Programm, der Klick täte nichts */}
                <a href={setup.uri} className="hidden min-h-10 items-center justify-center gap-2 rounded-lg bg-accent px-4 py-2 font-medium text-on-accent [@media(pointer:coarse)]:inline-flex">
                  <Smartphone className="size-4" /> In Authenticator-App öffnen
                </a>
                <Button type="button" variant="secondary" icon={<Copy className="size-4" />} onClick={() => copyText(setup.secret).then(() => toast.ok('Schlüssel kopiert')).catch(toast.error)}>
                  Schlüssel kopieren
                </Button>
              </div>
              <p className="text-xs text-muted">
                Öffnet sich nichts? Kopiere den Schlüssel und füge ihn in der App über „+“ → „Schlüssel eingeben“ (zeitbasiert) ein: <span className="font-mono break-all text-fg select-all">{setup.secret}</span>
              </p>
            </div>
            {codeField('6-stelliger Code aus der App')}
            <div className="flex gap-2">
              <Button type="submit" loading={busy}>
                Einschalten
              </Button>
              {back}
            </div>
          </form>
        )}
        {step === 'codes' && (
          <div className="space-y-3">
            <p>
              <strong>Notfallcodes aufschreiben.</strong> Damit kommst du hinein, wenn das Handy weg ist. Jeder gilt einmal, und sie werden nur jetzt angezeigt.
            </p>
            <pre className="rounded-lg border border-line bg-bg p-3 font-mono text-sm leading-7 select-all">{codes.join('\n')}</pre>
            <Button onClick={() => (setCodes([]), setStep('idle'))}>Ich habe sie gesichert</Button>
          </div>
        )}
        {step === 'off' && (
          <form onSubmit={disable} className="space-y-3">
            {passwordField}
            {codeField('Code aus der App oder Notfallcode')}
            <div className="flex gap-2">
              <Button type="submit" variant="danger" loading={busy}>
                Ausschalten
              </Button>
              {back}
            </div>
          </form>
        )}
      </div>
    </Card>
  )
}
