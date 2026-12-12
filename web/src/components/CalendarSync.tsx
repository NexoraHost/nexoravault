import { useEffect, useRef, useState, type ReactNode } from "react";
import { Link, useNavigate } from "react-router";
import { Apple, CalendarCheck, Copy, ExternalLink, Mail, RefreshCw, Server, Unplug } from "lucide-react";
import { api } from "../api";
import { fmtAgo } from "../format";
import { Button, Card, CardHeader, confirmAction, cx, Field, Input, useToast } from "../ui";

type Provider = "" | "caldav" | "microsoft" | "google" | "mail";
type SyncStatus = {
  provider: Provider;
  account: string;
  error: string;
  synced_at: string | null;
  count: number;
  pending: number;
  available: { microsoft: boolean; google: boolean; mail: boolean };
  warning?: string;
};
type Choice = "icloud" | "caldav" | "microsoft" | "google" | "mail";

const NAMES: Record<Exclude<Provider, "">, string> = {
  caldav: "CalDAV-Kalender",
  microsoft: "Microsoft Outlook",
  google: "Google Kalender",
  mail: "E-Mail-Einladungen",
};

function GoogleIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-5" aria-hidden>
      <path fill="#4285F4" d="M22.6 12.2c0-.8-.1-1.6-.2-2.3H12v4.4h6a5.1 5.1 0 0 1-2.2 3.4v2.8h3.6c2-1.9 3.2-4.7 3.2-8.3z" />
      <path fill="#34A853" d="M12 23c3 0 5.5-1 7.4-2.7l-3.6-2.8c-1 .7-2.3 1.1-3.8 1.1-2.9 0-5.4-2-6.3-4.7H2v2.9A11 11 0 0 0 12 23z" />
      <path fill="#FBBC05" d="M5.7 13.9a6.6 6.6 0 0 1 0-4.2V6.8H2a11 11 0 0 0 0 9.9l3.7-2.8z" />
      <path fill="#EA4335" d="M12 5.4c1.6 0 3.1.6 4.3 1.7l3.2-3.2A11 11 0 0 0 2 6.8l3.7 2.9C6.6 7.2 9.1 5.4 12 5.4z" />
    </svg>
  );
}

function MicrosoftIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-5" aria-hidden>
      <path fill="#F25022" d="M2 2h9.5v9.5H2z" />
      <path fill="#7FBA00" d="M12.5 2H22v9.5h-9.5z" />
      <path fill="#00A4EF" d="M2 12.5h9.5V22H2z" />
      <path fill="#FFB900" d="M12.5 12.5H22V22h-9.5z" />
    </svg>
  );
}

/** Fristen direkt in den Kalender: Apple, Google, Microsoft, CalDAV oder per E-Mail – ohne offene Ports. */
export default function CalendarSyncCard({ isAdmin }: { isAdmin: boolean }) {
  const toast = useToast();
  const [s, setS] = useState<SyncStatus | null>(null);
  const [choice, setChoice] = useState<Choice | null>(null);
  const load = () => api<SyncStatus>("/me/calendar-sync").then(setS).catch(() => {});
  useEffect(() => {
    load();
    const t = setInterval(load, 15000);
    return () => clearInterval(t);
  }, []);
  if (!s) return null;
  const connected = (r: SyncStatus) => {
    setS(r);
    setChoice(null);
    toast.ok("Verbunden – die Fristen erscheinen in den nächsten Minuten im Kalender");
  };

  return (
    <Card>
      <CardHeader
        title="Fristen in deinen Kalender"
        subtitle="NexoraVault trägt Fristen und Kündigungstermine selbst in deinen Kalender ein und hält sie aktuell. Dafür muss NexoraVault nicht aus dem Internet erreichbar sein."
      />
      <div className="space-y-4 px-5 py-4 text-sm">
        {s.provider ? (
          <Connected s={s} setS={setS} />
        ) : choice === null ? (
          <Choose s={s} isAdmin={isAdmin} onChoose={setChoice} />
        ) : (
          <>
            {choice === "icloud" && <CaldavForm icloud onDone={connected} />}
            {choice === "caldav" && <CaldavForm onDone={connected} />}
            {choice === "microsoft" && <MicrosoftLogin onDone={connected} />}
            {choice === "google" && <GoogleLogin onDone={connected} />}
            {choice === "mail" && <MailForm onDone={connected} />}
            <Button variant="ghost" onClick={() => setChoice(null)}>
              Zurück
            </Button>
          </>
        )}
      </div>
    </Card>
  );
}

function Choose({ s, isAdmin, onChoose }: { s: SyncStatus; isAdmin: boolean; onChoose: (c: Choice) => void }) {
  const nav = useNavigate();
  // Noch nicht eingerichtet: Admin kommt direkt zur Einrichtung, alle anderen sehen den Hinweis
  const tile = (c: Choice, icon: ReactNode, name: string, hint: string, ok = true) => (
    <button
      key={c}
      type="button"
      disabled={!ok && !isAdmin}
      onClick={() => (ok ? onChoose(c) : nav("/settings?tab=calendarapps"))}
      className={cx(
        "flex items-start gap-3 rounded-lg border border-line bg-surface-2 px-3.5 py-3 text-left transition-colors",
        ok || isAdmin ? "hover:border-accent/60" : "cursor-not-allowed opacity-55",
      )}
    >
      <span className="mt-0.5 grid size-5 shrink-0 place-items-center">{icon}</span>
      <span className="min-w-0">
        <span className="block font-medium">{name}</span>
        <span className="block text-xs text-muted">{hint}</span>
      </span>
    </button>
  );
  const missing = !s.available.google || !s.available.microsoft;
  return (
    <>
      <p className="text-muted">Wo sollen deine Fristen erscheinen?</p>
      <div className="grid gap-2 sm:grid-cols-2">
        {tile("icloud", <Apple className="size-5" />, "Apple iCloud", "iPhone, iPad, Mac")}
        {tile("google", <GoogleIcon />, "Google Kalender", s.available.google ? "Mit Google anmelden" : isAdmin ? "Einmal einrichten (ca. 10 Min.) →" : "Noch nicht eingerichtet", s.available.google)}
        {tile("microsoft", <MicrosoftIcon />, "Microsoft Outlook", s.available.microsoft ? "Outlook.com, Microsoft 365" : isAdmin ? "Einmal einrichten (ca. 5 Min.) →" : "Noch nicht eingerichtet", s.available.microsoft)}
        {tile("caldav", <Server className="size-5 text-muted" />, "Anderer Kalender (CalDAV)", "Nextcloud, Synology, mailbox.org, Posteo …")}
      </div>
      {missing && (
        <p className="text-xs text-muted">
          {isAdmin ? (
            <>
              Google und Microsoft brauchen einmalig eine App-Freigabe beim Anbieter –{" "}
              <Link to="/settings?tab=calendarapps" className="text-accent hover:underline">
                unter Kalender-Anbieter einrichten
              </Link>
              .
            </>
          ) : (
            "Google und Microsoft muss der Administrator einmal unter Einstellungen → Kalender-Anbieter freischalten."
          )}
        </p>
      )}
      {s.available.mail && (
        <button type="button" onClick={() => onChoose("mail")} className="text-xs text-muted hover:text-fg">
          Dein Kalender ist nicht dabei? <span className="text-accent">Termine als E-Mail-Einladung schicken</span>
        </button>
      )}
    </>
  );
}

function Connected({ s, setS }: { s: SyncStatus; setS: (s: SyncStatus) => void }) {
  const toast = useToast();
  const [busy, setBusy] = useState(false);
  const act = async (path: string, method: string, msg: string) => {
    setBusy(true);
    try {
      const r = await api<SyncStatus>(path, { method });
      setS(r);
      if (r.warning) toast.error(r.warning);
      else toast.ok(msg);
    } catch (e) {
      toast.error(e);
    } finally {
      setBusy(false);
    }
  };
  const name = s.provider ? NAMES[s.provider] : "";
  return (
    <>
      <div className={cx("flex items-start gap-3 rounded-lg border px-3.5 py-3", s.error ? "border-bad/30 bg-bad/10" : "border-ok/30 bg-ok/10")}>
        <span className={cx("mt-1.5 size-2.5 shrink-0 rounded-full", s.error ? "bg-bad" : "bg-ok")} />
        <div className="min-w-0">
          <div className="font-medium">
            Verbunden mit {name}
            {s.account && <span className="font-normal text-muted"> · {s.account}</span>}
          </div>
          {s.error ? (
            <div className="text-xs text-bad">{s.error}</div>
          ) : (
            <div className="text-xs text-muted">
              {s.count === 1 ? "1 Termin" : `${s.count} Termine`} im Kalender „NexoraVault Fristen“
              {s.pending > 0 && ` · ${s.pending} ${s.pending === 1 ? "kommt" : "kommen"} gleich dazu`}
              {s.synced_at ? ` · abgeglichen ${fmtAgo(s.synced_at)}` : " · wird in den nächsten Minuten abgeglichen"}
            </div>
          )}
        </div>
      </div>
      <p className="text-xs text-muted">
        Neue Fristen kommen von selbst dazu, Änderungen werden übernommen, erledigte verschwinden. Eigene Fristen erscheinen, wenn bei der Frist „Im Kalender“ an ist.
      </p>
      <div className="flex flex-wrap gap-2">
        <Button variant="secondary" icon={<RefreshCw className="size-4" />} disabled={busy} onClick={() => act("/me/calendar-sync/sync", "POST", "Abgleich gestartet")}>
          Jetzt abgleichen
        </Button>
        <Button variant="ghost" disabled={busy} onClick={() => act("/me/calendar-sync/resend", "POST", "Alle Termine werden neu eingetragen")}>
          Alle neu eintragen
        </Button>
        <Button
          variant="ghost"
          icon={<Unplug className="size-4" />}
          disabled={busy}
          onClick={() => {
            if (
              confirmAction(
                s.provider === "mail"
                  ? "Trennen? Für alle kommenden Termine gehen Absagen raus, sie verschwinden aus deinem Kalender."
                  : "Trennen? Der Kalender „NexoraVault Fristen“ wird bei deinem Anbieter gelöscht. Deine Fristen in NexoraVault bleiben.",
              )
            )
              act("/me/calendar-sync", "DELETE", "Getrennt");
          }}
        >
          Trennen
        </Button>
      </div>
    </>
  );
}

function CaldavForm({ icloud, onDone }: { icloud?: boolean; onDone: (s: SyncStatus) => void }) {
  const toast = useToast();
  const [f, setF] = useState({ url: "", username: "", password: "" });
  const [busy, setBusy] = useState(false);
  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    try {
      onDone(await api<SyncStatus>("/me/calendar-sync/caldav", { method: "POST", body: { preset: icloud ? "icloud" : "custom", ...f } }));
    } catch (err) {
      toast.error(err);
    } finally {
      setBusy(false);
    }
  };
  return (
    <form onSubmit={submit} className="space-y-3">
      {icloud ? (
        <div className="rounded-lg bg-surface-2 px-3.5 py-3 text-xs text-muted">
          <p className="mb-1.5 font-medium text-fg">So bekommst du das Passwort (einmalig, 1 Minute):</p>
          <ol className="list-decimal space-y-0.5 pl-4">
            <li>
              <a href="https://account.apple.com/account/manage" target="_blank" rel="noopener noreferrer" className="text-accent hover:underline">
                account.apple.com
              </a>{" "}
              öffnen und anmelden
            </li>
            <li>„Anmelden und Sicherheit“ → „App-spezifische Passwörter“ → „+“</li>
            <li>Als Namen „NexoraVault“ eingeben – Apple zeigt ein Passwort wie abcd-efgh-ijkl-mnop</li>
            <li>Dieses Passwort unten eintragen (nicht dein normales Apple-Passwort)</li>
          </ol>
        </div>
      ) : (
        <Field
          label="Adresse des Kalender-Servers"
          hint={
            <>
              Zum Beispiel Nextcloud: https://cloud.example.com/remote.php/dav · Synology: https://nas:5001/caldav/ · mailbox.org: https://dav.mailbox.org/ · Posteo:
              https://posteo.de:8443/ · Fastmail: https://caldav.fastmail.com/
            </>
          }
        >
          <Input value={f.url} onChange={(e) => setF({ ...f, url: e.target.value })} placeholder="https://" required />
        </Field>
      )}
      <Field label={icloud ? "Apple-ID (E-Mail-Adresse)" : "Benutzer"}>
        <Input value={f.username} onChange={(e) => setF({ ...f, username: e.target.value })} autoComplete="off" required />
      </Field>
      <Field label={icloud ? "App-spezifisches Passwort" : "Passwort"} hint={icloud ? undefined : "Wenn möglich ein eigenes App-Passwort anlegen statt des Hauptpassworts"}>
        <Input type="password" value={f.password} onChange={(e) => setF({ ...f, password: e.target.value })} autoComplete="new-password" required />
      </Field>
      <Button type="submit" loading={busy} icon={<CalendarCheck className="size-4" />}>
        Verbinden
      </Button>
      {busy && <p className="text-xs text-muted">Verbinde und lege den Kalender „NexoraVault Fristen“ an …</p>}
    </form>
  );
}

function MicrosoftLogin({ onDone }: { onDone: (s: SyncStatus) => void }) {
  const toast = useToast();
  const [code, setCode] = useState<{ user_code: string; verification_uri: string; interval: number } | null>(null);
  const [state, setState] = useState<"idle" | "waiting" | "expired" | "declined">("idle");
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const start = async () => {
    try {
      const c = await api<{ user_code: string; verification_uri: string; interval: number }>("/me/calendar-sync/microsoft/start", { method: "POST" });
      setCode(c);
      setState("waiting");
      const poll = async () => {
        try {
          const r = await api<SyncStatus & { state: string }>("/me/calendar-sync/microsoft/poll", { method: "POST" });
          if (r.state === "done") return onDone(r);
          if (r.state === "expired" || r.state === "declined") return setState(r.state);
          timer.current = setTimeout(poll, Math.max(c.interval, 3) * 1000);
        } catch (e) {
          toast.error(e);
          setState("idle");
        }
      };
      timer.current = setTimeout(poll, Math.max(c.interval, 3) * 1000);
    } catch (e) {
      toast.error(e);
    }
  };
  if (state === "idle" || !code)
    return (
      <div className="space-y-3">
        <p className="text-muted">Du bekommst gleich einen kurzen Code. Den gibst du bei Microsoft ein und meldest dich dort an – fertig.</p>
        <Button icon={<MicrosoftIcon />} onClick={start}>
          Mit Microsoft anmelden
        </Button>
      </div>
    );
  return (
    <div className="space-y-3">
      <ol className="list-decimal space-y-1 pl-4 text-muted">
        <li>
          <a href={code.verification_uri} target="_blank" rel="noopener noreferrer" className="inline-flex items-center gap-1 text-accent hover:underline">
            {code.verification_uri.replace(/^https?:\/\//, "")} öffnen <ExternalLink className="size-3.5" />
          </a>
        </li>
        <li>Diesen Code eingeben und mit deinem Microsoft-Konto anmelden:</li>
      </ol>
      <div className="flex items-center gap-2">
        <span className="rounded-lg border border-line bg-surface-2 px-4 py-2 font-mono text-2xl font-semibold tracking-widest">{code.user_code}</span>
        <Button variant="secondary" icon={<Copy className="size-4" />} aria-label="Code kopieren" onClick={() => navigator.clipboard.writeText(code.user_code).then(() => toast.ok("Kopiert"))} />
      </div>
      {state === "waiting" && <p className="text-xs text-muted">Warte auf deine Anmeldung bei Microsoft … Diese Seite merkt es von selbst.</p>}
      {state === "expired" && (
        <p className="text-xs text-warn">
          Der Code ist abgelaufen.{" "}
          <button type="button" className="text-accent hover:underline" onClick={start}>
            Neuen Code holen
          </button>
        </p>
      )}
      {state === "declined" && <p className="text-xs text-warn">Die Anmeldung wurde bei Microsoft abgelehnt.</p>}
    </div>
  );
}

function GoogleLogin({ onDone }: { onDone: (s: SyncStatus) => void }) {
  const toast = useToast();
  const [opened, setOpened] = useState(false);
  const [response, setResponse] = useState("");
  const [busy, setBusy] = useState(false);
  const open = async () => {
    // Fenster sofort öffnen (sonst blockt der Browser das Pop-up), Adresse danach setzen
    const w = window.open("about:blank", "_blank");
    try {
      const r = await api<{ url: string }>("/me/calendar-sync/google/start", { method: "POST" });
      if (w) w.location.href = r.url;
      else window.location.href = r.url;
      setOpened(true);
    } catch (e) {
      w?.close();
      toast.error(e);
    }
  };
  const finish = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    try {
      onDone(await api<SyncStatus>("/me/calendar-sync/google/finish", { method: "POST", body: { response } }));
    } catch (err) {
      toast.error(err);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="space-y-3">
      <ol className="list-decimal space-y-1 pl-4 text-muted">
        <li>Bei Google anmelden und den Zugriff auf den Kalender erlauben.</li>
        <li>
          Danach zeigt der Browser <b className="text-fg">„Die Website ist nicht erreichbar“</b> – das ist richtig so.
        </li>
        <li>Die komplette Adresse aus der Adresszeile dieser Fehlerseite kopieren und hier einfügen.</li>
      </ol>
      <Button variant={opened ? "secondary" : "primary"} icon={<GoogleIcon />} onClick={open}>
        Mit Google anmelden
      </Button>
      {opened && (
        <form onSubmit={finish} className="space-y-2">
          <Field label="Adresse aus der Adresszeile" hint="Beginnt mit http://127.0.0.1:53682/?state=…">
            <Input value={response} onChange={(e) => setResponse(e.target.value)} placeholder="http://127.0.0.1:53682/?state=…&code=…" required />
          </Field>
          <Button type="submit" loading={busy} icon={<CalendarCheck className="size-4" />}>
            Verbinden
          </Button>
        </form>
      )}
      <p className="text-xs text-muted">NexoraVault bekommt nur Zugriff auf den eigenen Kalender „NexoraVault Fristen“, nicht auf deine übrigen Termine.</p>
    </div>
  );
}

function MailForm({ onDone }: { onDone: (s: SyncStatus) => void }) {
  const toast = useToast();
  const [to, setTo] = useState("");
  const [busy, setBusy] = useState(false);
  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    try {
      onDone(await api<SyncStatus>("/me/calendar-sync/mail", { method: "POST", body: { to } }));
    } catch (err) {
      toast.error(err);
    } finally {
      setBusy(false);
    }
  };
  return (
    <form onSubmit={submit} className="space-y-3">
      <p className="text-muted">
        Jede Frist kommt als Termin-Einladung an diese Adresse; die meisten Kalender tragen sie von selbst ein. Änderungen und Absagen kommen ebenfalls per E-Mail.
      </p>
      <Field label="An diese Adresse" hint="Leer lassen = deine Adresse aus „Mein Konto“">
        <Input type="email" value={to} onChange={(e) => setTo(e.target.value)} placeholder="name@example.com" />
      </Field>
      <Button type="submit" loading={busy} icon={<Mail className="size-4" />}>
        Einschalten
      </Button>
    </form>
  );
}

type Apps = {
  microsoft_client_id: string;
  google_client_id: string;
  has_google_secret: boolean;
  from_env: { microsoft: boolean; google: boolean };
  google_redirect: string;
};

/** Administrator: App-Freigaben für Microsoft und Google (einmalig je Installation). */
export function CalendarAppsTab() {
  const toast = useToast();
  const [a, setA] = useState<Apps | null>(null);
  const [f, setF] = useState({ microsoft_client_id: "", google_client_id: "", google_client_secret: "" });
  useEffect(() => {
    api<Apps>("/settings/calendar-apps").then((r) => {
      setA(r);
      setF({ microsoft_client_id: r.microsoft_client_id, google_client_id: r.google_client_id, google_client_secret: "" });
    });
  }, []);
  if (!a) return null;
  const save = async () => {
    try {
      const r = await api<Apps>("/settings/calendar-apps", { method: "PUT", body: f });
      setA(r);
      setF({ ...f, google_client_secret: "" });
      toast.ok("Gespeichert");
    } catch (e) {
      toast.error(e);
    }
  };
  const step = (n: number, text: ReactNode) => (
    <li className="flex gap-2">
      <span className="grid size-5 shrink-0 place-items-center rounded-full bg-accent/15 text-[11px] font-semibold text-accent">{n}</span>
      <span>{text}</span>
    </li>
  );
  const ext = (href: string, label: string) => (
    <a href={href} target="_blank" rel="noopener noreferrer" className="text-accent hover:underline">
      {label}
    </a>
  );
  return (
    <div className="space-y-6">
      <p className="text-sm text-muted">
        Apple iCloud und andere CalDAV-Kalender funktionieren ohne Einrichtung. Für Google und Microsoft braucht jede Installation einmal eine eigene App-Freigabe beim
        Anbieter – danach meldet sich jeder Nutzer nur noch mit seinem Konto an. Es muss dafür kein Port offen sein.
      </p>
      <Card>
        <CardHeader title={<span className="inline-flex items-center gap-2"><MicrosoftIcon /> Microsoft (Outlook.com, Microsoft 365)</span>} subtitle="Kostenlos, etwa 5 Minuten" />
        <div className="space-y-4 px-5 py-4 text-sm">
          <ol className="space-y-2 text-muted">
            {step(1, <>{ext("https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade", "Microsoft Entra – App-Registrierungen")} öffnen (mit einem beliebigen Microsoft-Konto anmelden) → „Neue Registrierung“</>)}
            {step(2, <>Name „NexoraVault“, unterstützte Kontotypen: <b className="text-fg">„Konten in einem beliebigen Organisationsverzeichnis und persönliche Microsoft-Konten“</b>, Umleitungs-URI leer lassen → „Registrieren“</>)}
            {step(3, <>Links „Authentifizierung“ → ganz unten <b className="text-fg">„Öffentliche Clientflows zulassen“ auf „Ja“</b> → Speichern</>)}
            {step(4, <>Links „API-Berechtigungen“ → „Berechtigung hinzufügen“ → Microsoft Graph → Delegierte Berechtigungen → <b className="text-fg">Calendars.ReadWrite</b> → Hinzufügen</>)}
            {step(5, <>Auf „Übersicht“ die <b className="text-fg">Anwendungs-ID (Client)</b> kopieren und hier eintragen</>)}
          </ol>
          <Field label="Anwendungs-ID (Client)" hint={a.from_env.microsoft ? "Wird über NV_MICROSOFT_CLIENT_ID gesetzt" : undefined}>
            <Input value={f.microsoft_client_id} disabled={a.from_env.microsoft} onChange={(e) => setF({ ...f, microsoft_client_id: e.target.value })} placeholder="12345678-abcd-…" />
          </Field>
        </div>
      </Card>
      <Card>
        <CardHeader title={<span className="inline-flex items-center gap-2"><GoogleIcon /> Google Kalender</span>} subtitle="Kostenlos, etwa 10 Minuten" />
        <div className="space-y-4 px-5 py-4 text-sm">
          <ol className="space-y-2 text-muted">
            {step(1, <>{ext("https://console.cloud.google.com/projectcreate", "Google Cloud Console")}: neues Projekt „NexoraVault“ anlegen</>)}
            {step(2, <>{ext("https://console.cloud.google.com/apis/library/calendar-json.googleapis.com", "Google Calendar API")} öffnen → „Aktivieren“</>)}
            {step(3, <>{ext("https://console.cloud.google.com/auth/overview", "Google Auth Platform")} → „Jetzt starten“: App-Name „NexoraVault“, deine E-Mail, Zielgruppe <b className="text-fg">„Extern“</b></>)}
            {step(4, <>Unter „Zielgruppe“ <b className="text-fg">„App veröffentlichen“</b> (Status „In Produktion“) – sonst meldet Google die Verbindung nach 7 Tagen ab</>)}
            {step(5, <>Unter „Clients“ → „Client erstellen“ → Anwendungstyp <b className="text-fg">„Desktop-App“</b> → Client-ID und Clientschlüssel hier eintragen</>)}
          </ol>
          <p className="rounded-lg bg-surface-2 px-3 py-2 text-xs text-muted">
            Bei der Anmeldung zeigt Google „Diese App wurde nicht von Google überprüft“ – über „Erweitert“ → „Weiter zu NexoraVault“ geht es weiter. Das liegt daran, dass jede
            Installation ihre eigene App hat; NexoraVault bekommt nur Zugriff auf den eigenen Kalender „NexoraVault Fristen“.
          </p>
          <Field label="Client-ID" hint={a.from_env.google ? "Wird über NV_GOOGLE_CLIENT_ID gesetzt" : undefined}>
            <Input value={f.google_client_id} disabled={a.from_env.google} onChange={(e) => setF({ ...f, google_client_id: e.target.value })} placeholder="….apps.googleusercontent.com" />
          </Field>
          <Field label="Clientschlüssel" hint={a.has_google_secret ? "Gespeichert – leer lassen, um ihn zu behalten" : undefined}>
            <Input type="password" value={f.google_client_secret} disabled={a.from_env.google} onChange={(e) => setF({ ...f, google_client_secret: e.target.value })} placeholder={a.has_google_secret ? "••••••••" : "GOCSPX-…"} autoComplete="new-password" />
          </Field>
        </div>
      </Card>
      <Button onClick={save}>Speichern</Button>
    </div>
  );
}
