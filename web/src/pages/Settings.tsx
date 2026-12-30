import { useEffect, useState } from "react";
import { Link, useSearchParams } from "react-router";
import {
  ArrowLeft, ArrowRight,
  FileText,
  X,
  Info,
  Share2,
  Tags,
  UserRound,
  Calculator,
  Cpu,
  FileCheck,
  ScanText,
  Lightbulb,
  Moon,
  Check,
  Download,
  FolderOpen,
  Inbox,
  Printer,
  Sheet,
  Wand2,
  Database,
  FolderLock,
  KeyRound,
  LogOut,
  Mail,
  Plus,
  ShieldCheck,
  Trash2,
  UserPlus,
  Users,
  Smartphone,
} from "lucide-react";
import { PLAY_URL, nativeApp, hasCalendar, calendarItems, calendarStatus, type CalStatus, type CalSettings } from "../native";
import { DEADLINE_KINDS } from "../format";
import {
  api,
  ApiError,
  FIELD_TYPES,
  loadFeatures,
  spaceLabel,
  type CustomField,
  type FeatureInfo,
  type Features,
  type MatchAlgo,
  type MetaItem,
  type Space,
} from "../api";
import { NewFieldModal, useFields } from "../components/DocTools";
import MailImportTab from "./MailImport";
import UpdateCard from "../components/UpdateCard";
import TwoFactorCard from "../components/TwoFactorCard";
import { useDocTypes, useFeatures } from "../features";
import { invalidateMeta, useApp, useMeta } from "../app";
import { currentTimeZone, fmtDate, fmtDateTime } from "../format";
import {
  Badge,
  Button,
  Card,
  CardHeader,
  confirmAction,
  cx,
  Field,
  Input,
  Modal,
  PageHeader,
  Select,
  TagChip,
  Textarea,
  useToast,
} from "../ui";

type TabId =
  | "account"
  | "mailimport"
  | "spaces"
  | "assign"
  | "fields"
  | "import"
  | "features"
  | "power"
  | "users"
  | "security"
  | "mail"
  | "about";

/** Einstellungen, nach Themen sortiert. Alte Links (?tab=…) funktionieren weiter. */
const GROUPS: { title: string; admin?: boolean; tabs: { id: TabId; label: string; icon: React.ReactNode; admin?: boolean }[] }[] = [
  {
    title: "Persönlich",
    tabs: [
      { id: "account", label: "Mein Konto", icon: <UserRound className="size-4" /> },
      { id: "mailimport", label: "E-Mail-Import", icon: <Inbox className="size-4" /> },
    ],
  },
  {
    title: "Bereiche (Ordner)",
    tabs: [
      { id: "spaces", label: "Bereiche & Freigaben", icon: <Share2 className="size-4" /> },
      { id: "assign", label: "Zuordnung", icon: <Tags className="size-4" /> },
      { id: "fields", label: "Felder & Ablage", icon: <FolderOpen className="size-4" /> },
    ],
  },
  {
    title: "Daten",
    tabs: [{ id: "import", label: "Import & Export", icon: <Database className="size-4" /> }],
  },
  {
    title: "Verwaltung",
    admin: true,
    tabs: [
      { id: "features", label: "Funktionen", icon: <Lightbulb className="size-4" /> },
      { id: "power", label: "Texterkennung", icon: <Cpu className="size-4" /> },
      { id: "users", label: "Nutzer", icon: <Users className="size-4" /> },
      { id: "security", label: "Sicherheit", icon: <ShieldCheck className="size-4" /> },
      { id: "mail", label: "E-Mail-Versand", icon: <Mail className="size-4" /> },
    ],
  },
  {
    title: "System",
    tabs: [{ id: "about", label: "Über & Update", icon: <Info className="size-4" /> }],
  },
];

function MenuRow({ to, icon, label, hint }: { to: string; icon: React.ReactNode; label: string; hint?: string }) {
  return (
    <Link to={to} className="flex min-h-12 items-center gap-3 px-4 py-3 text-sm hover:bg-surface-2/50">
      <span className="shrink-0 text-accent">{icon}</span>
      <span className="min-w-0 flex-1">
        <span className="block font-medium">{label}</span>
        {hint && <span className="block text-xs text-muted">{hint}</span>}
      </span>
      <ArrowRight className="size-4 shrink-0 text-muted" />
    </Link>
  );
}

export default function Settings() {
  const { me } = useApp();
  const [params, setParams] = useSearchParams();
  const groups = GROUPS.filter((g) => !g.admin || me.is_admin).map((g) => ({ ...g, tabs: g.tabs.filter((t) => !t.admin || me.is_admin) }));
  const all = groups.flatMap((g) => g.tabs);
  const wanted = (params.get("tab") ?? "account") as TabId;
  const tab = all.some((t) => t.id === wanted) ? wanted : "account";
  const chosen = params.get("tab") === tab;
  const current = all.find((t) => t.id === tab)!;
  const go = (id: string) => setParams({ tab: id }, { replace: true });
  return (
    <>
      <PageHeader title="Einstellungen" />
      <div className="grid grid-cols-1 gap-6 lg:grid-cols-[230px_minmax(0,1fr)]">
        {/* Handy/Tablet: erst die Übersicht aller Punkte, dann der gewählte */}
        {chosen ? (
          <Link to="/settings" className="flex items-center gap-2 text-sm font-medium text-accent lg:hidden">
            <ArrowLeft className="size-4" /> Alle Einstellungen
          </Link>
        ) : (
          <nav className="space-y-5 lg:hidden" aria-label="Einstellungen">
            {groups.map((g) => (
              <div key={g.title}>
                <p className="mb-1.5 px-1 text-[11px] font-semibold uppercase tracking-wider text-muted">{g.title}</p>
                <Card className="divide-y divide-line overflow-hidden">
                  {g.tabs.map((t) => (
                    <MenuRow key={t.id} to={`/settings?tab=${t.id}`} icon={t.icon} label={t.label} />
                  ))}
                </Card>
              </div>
            ))}
            <div className="md:hidden">
              <p className="mb-1.5 px-1 text-[11px] font-semibold uppercase tracking-wider text-muted">Ordnung</p>
              <Card className="overflow-hidden">
                <MenuRow to="/manage" icon={<Tags className="size-4" />} label="Verwalten" hint="Tags, Absender und Dokumentarten" />
              </Card>
            </div>
            {!me.is_admin && <p className="px-1 text-xs text-muted">E-Mail-Versand, Nutzer und Sicherheit sieht nur ein Administrator.</p>}
          </nav>
        )}
        <nav className="hidden lg:block">
          <div className="sticky top-24 space-y-5">
            {groups.map((g) => (
              <div key={g.title}>
                <p className="mb-1.5 px-3 text-[11px] font-semibold uppercase tracking-wider text-muted">{g.title}</p>
                {g.tabs.map((t) => (
                  <button
                    key={t.id}
                    onClick={() => go(t.id)}
                    className={cx(
                      "flex w-full items-center gap-2.5 rounded-lg px-3 py-2 text-left text-sm",
                      tab === t.id ? "bg-surface-2 font-medium text-fg" : "text-muted hover:bg-surface-2/50 hover:text-fg",
                    )}
                  >
                    {t.icon}
                    {t.label}
                  </button>
                ))}
              </div>
            ))}
          </div>
        </nav>
        <div className={cx("min-w-0", !chosen && "hidden lg:block")}>
          <h2 className="mb-4 text-lg font-semibold">{current.label}</h2>
          {tab === "account" && <Account />}
          {tab === "mailimport" && <MailImportTab />}
          {tab === "spaces" && <Spaces />}
          {tab === "assign" && <AssignTab />}
          {tab === "fields" && <SpaceFieldsTab />}
          {tab === "import" && (
            <div className="space-y-6">
              <Export />
              <TaxExport />
              <Import />
            </div>
          )}
          {tab === "features" && me.is_admin && <FeaturesTab part="smart" />}
          {tab === "power" && me.is_admin && <FeaturesTab part="power" />}
          {tab === "security" && me.is_admin && <Security />}
          {tab === "users" && me.is_admin && <UsersTab />}
          {tab === "mail" && me.is_admin && <MailTab />}
          {tab === "about" && <About />}
        </div>
      </div>
    </>
  );
}

// ---------------------------------------------------------------- Bereich wählen

/** Für Seiten, die sich auf einen Bereich beziehen (Zuordnung, Felder): gemerkte Auswahl */
export function useSpacePick(): [Space | undefined, React.ReactNode] {
  const { spaces, space: active } = useApp();
  const [params, setParams] = useSearchParams();
  const id = params.get("space") ?? active ?? spaces[0]?.id;
  const current = spaces.find((s) => s.id === id) ?? spaces[0];
  const picker =
    spaces.length > 1 ? (
      <Field label="Bereich">
        <Select
          value={current?.id ?? ""}
          onChange={(e) => {
            const next = new URLSearchParams(params);
            next.set("space", e.target.value);
            setParams(next, { replace: true });
          }}
          className="sm:w-80!"
        >
          {spaces.map((s) => (
            <option key={s.id} value={s.id}>
              {s.name}
            </option>
          ))}
        </Select>
      </Field>
    ) : null;
  return [current, picker];
}

// ---------------------------------------------------------------- Zuordnung

const AUTO_KINDS: { key: "tags" | "correspondents" | "types" | "paths"; field: keyof Space; label: string; hint: string }[] = [
  { key: "tags", field: "auto_tags", label: "Tags", hint: "nach Regeln und Gelerntem vergeben" },
  { key: "correspondents", field: "auto_correspondents", label: "Absender", hint: "aus Briefkopf, Firmenname und Gelerntem – neue werden angelegt" },
  { key: "types", field: "auto_types", label: "Dokumentarten", hint: "Rechnung, Mahnung, Vertrag, Bescheid … – neue werden angelegt" },
  { key: "paths", field: "auto_paths", label: "Speicherpfade (Ablage-Ordner)", hint: "Dokumente nach Regeln in Ordner einsortieren" },
];

function AssignTab() {
  const [space, picker] = useSpacePick();
  const docTypes = useDocTypes();
  const { reloadSpaces } = useApp();
  const toast = useToast();
  if (!space) return null;
  const canEdit = space.role !== "viewer";
  const setAuto = async (key: (typeof AUTO_KINDS)[number]["key"], on: boolean) => {
    const body = {
      tags: space.auto_tags,
      correspondents: space.auto_correspondents,
      types: space.auto_types,
      paths: space.auto_paths,
      [key]: on,
    };
    try {
      await api(`/spaces/${space.id}/auto`, { method: "PUT", body });
      await reloadSpaces();
    } catch (e) {
      toast.error(e);
    }
  };
  return (
    <div className="space-y-6">
      {picker}
      <Card>
        <CardHeader title="Automatisch oder von Hand" subtitle="Was NexoraVault bei neuen Dokumenten in diesem Bereich selbst zuordnen darf. Von Hand ändern geht immer." />
        <ul className="divide-y divide-line">
          {AUTO_KINDS.filter((k) => (k.key !== "paths" || space.mirror) && (k.key !== "types" || docTypes)).map((k) => {
            const on = space[k.field] as boolean;
            return (
              <li key={k.key} className="flex flex-col gap-2 px-5 py-3.5 sm:flex-row sm:items-center sm:justify-between sm:gap-4">
                <div className="min-w-0">
                  <p className="text-sm font-medium">{k.label}</p>
                  <p className="mt-0.5 text-xs text-muted">{on ? `Automatisch – ${k.hint}` : "Nur manuell – NexoraVault ordnet nichts selbst zu"}</p>
                </div>
                <div className="flex shrink-0 self-start rounded-lg border border-line p-0.5 text-xs font-medium sm:self-auto">
                  {[
                    [true, "Automatisch"],
                    [false, "Nur manuell"],
                  ].map(([v, l]) => (
                    <button
                      key={String(v)}
                      disabled={!canEdit}
                      onClick={() => on !== v && setAuto(k.key, v as boolean)}
                      className={cx("rounded-md px-2.5 py-1.5 disabled:opacity-60", on === v ? "bg-accent text-white" : "text-muted hover:text-fg")}
                    >
                      {l as string}
                    </button>
                  ))}
                </div>
              </li>
            );
          })}
        </ul>
        <p className="border-t border-line px-5 py-3 text-xs text-muted">
          Steht eine Art auf „automatisch“, lässt sich bei jedem einzelnen Eintrag (unten) noch festlegen, wie er erkannt wird – oder dass er nie automatisch vergeben wird („Zuordnung: keine“).
        </p>
      </Card>
      <Link
        to={`/manage?space=${space.id}`}
        className="flex items-center justify-between gap-3 rounded-xl border border-line bg-surface px-5 py-4 text-sm hover:border-accent/50"
      >
        <span>
          <span className="block font-medium">Tags, Absender und Dokumentarten</span>
          <span className="block text-xs text-muted">anlegen, umbenennen, Regeln festlegen – jetzt unter „Verwalten“</span>
        </span>
        <ArrowRight className="size-4 shrink-0 text-muted" />
      </Link>
    </div>
  );
}

function SpaceFieldsTab() {
  const [space, picker] = useSpacePick();
  if (!space) return null;
  return (
    <div className="space-y-6">
      {picker}
      <FieldsCard space={space} />
      <MirrorCard space={space} />
    </div>
  );
}

function Account() {
  const { me, reloadMe } = useApp();
  const toast = useToast();
  const [form, setForm] = useState({
    display_name: me.display_name,
    email: me.email,
    full_name: me.full_name,
    address: me.address,
    notify_email: me.notify_email,
  });
  const [pw, setPw] = useState({ current: "", new: "" });
  const save = async () => {
    try {
      await api("/me", { method: "PUT", body: form });
      await reloadMe();
      toast.ok("Gespeichert");
    } catch (e) {
      toast.error(e);
    }
  };
  const changePw = async (e: React.FormEvent) => {
    e.preventDefault();
    try {
      await api("/me/password", { method: "PUT", body: pw });
      setPw({ current: "", new: "" });
      toast.ok("Passwort geändert");
    } catch (err) {
      toast.error(err);
    }
  };
  return (
    <div className="grid grid-cols-1 gap-6 lg:grid-cols-2">
      <Card>
        <CardHeader title="Profil" />
        <div className="space-y-4 px-5 py-4">
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <Field label="Anzeigename">
              <Input
                value={form.display_name}
                onChange={(e) =>
                  setForm({ ...form, display_name: e.target.value })
                }
              />
            </Field>
            <Field label="E-Mail" hint="Für Erinnerungen">
              <Input
                type="email"
                value={form.email}
                onChange={(e) => setForm({ ...form, email: e.target.value })}
              />
            </Field>
          </div>
          <Field
            label="Vollständiger Name"
            hint="Absender in Kündigungsschreiben"
          >
            <Input
              value={form.full_name}
              onChange={(e) => setForm({ ...form, full_name: e.target.value })}
              placeholder="Max Mustermann"
            />
          </Field>
          <Field label="Anschrift">
            <Textarea
              rows={2}
              value={form.address}
              onChange={(e) => setForm({ ...form, address: e.target.value })}
              placeholder={"Musterstraße 1\n12345 Musterstadt"}
            />
          </Field>
          <label className="flex items-center gap-2 text-sm">
            <input
              type="checkbox"
              checked={form.notify_email}
              onChange={(e) =>
                setForm({ ...form, notify_email: e.target.checked })
              }
              className="size-4 accent-[var(--color-accent)]"
            />
            Per E-Mail an Fristen erinnern
          </label>
          <Button onClick={save}>Speichern</Button>
        </div>
      </Card>
      <div className="space-y-6">
        <TwoFactorCard />
        <Card>
          <CardHeader title="Passwort & Sitzungen" />
          <form onSubmit={changePw} className="space-y-3 px-5 py-4">
            <Field label="Aktuelles Passwort">
              <Input
                type="password"
                value={pw.current}
                onChange={(e) => setPw({ ...pw, current: e.target.value })}
                autoComplete="current-password"
                required
              />
            </Field>
            <Field label="Neues Passwort" hint="Mindestens 10 Zeichen">
              <Input
                type="password"
                value={pw.new}
                onChange={(e) => setPw({ ...pw, new: e.target.value })}
                autoComplete="new-password"
                required
                minLength={10}
              />
            </Field>
            <div className="flex flex-wrap gap-2">
              <Button
                type="submit"
                variant="secondary"
                icon={<KeyRound className="size-4" />}
              >
                Passwort ändern
              </Button>
              <Button
                variant="ghost"
                icon={<LogOut className="size-4" />}
                onClick={async () => {
                  const r = await api<{ ended: number }>(
                    "/auth/logout-others",
                    { method: "POST" },
                  );
                  toast.ok(
                    r.ended
                      ? `${r.ended} andere Sitzung(en) abgemeldet`
                      : "Keine anderen Sitzungen",
                  );
                }}
              >
                Überall sonst abmelden
              </Button>
            </div>
          </form>
        </Card>
      </div>
    </div>
  );
}

interface Member {
  user_id: string;
  username: string;
  display_name: string;
  role: "owner" | "editor" | "viewer";
}

const ROLES = {
  owner: "Besitzer",
  editor: "Bearbeiten",
  viewer: "Nur ansehen",
};

function Spaces() {
  const { spaces, reloadSpaces } = useApp();
  const toast = useToast();
  const [params] = useSearchParams();
  const [selected, setSelected] = useState<string | null>(params.get("space"));
  const current = spaces.find((s) => s.id === selected) ?? spaces[0];
  const create = async () => {
    const name = window
      .prompt("Name des neuen Bereichs (z. B. „Familie“, „Firma“, „Haus“)")
      ?.trim();
    if (!name) return;
    try {
      const { id } = await api<{ id: string }>("/spaces", { body: { name } });
      await reloadSpaces();
      setSelected(id);
    } catch (e) {
      toast.error(e);
    }
  };
  return (
    <div className="grid grid-cols-1 gap-6 lg:grid-cols-[260px_minmax(0,1fr)]">
      <div>
        <Card className="overflow-hidden">
          {spaces.map((s) => (
            <button
              key={s.id}
              onClick={() => setSelected(s.id)}
              className={cx(
                "flex w-full items-center justify-between gap-2 border-b border-line px-4 py-3 text-left text-sm last:border-0",
                current?.id === s.id ? "bg-surface-2" : "hover:bg-surface-2/50",
              )}
            >
              <span className="flex min-w-0 items-center gap-2">
                <FolderLock className="size-4 shrink-0 text-muted" />
                <span className="truncate font-medium">{s.name}</span>
              </span>
              <span className="text-xs text-muted">
                {s.members > 1 ? `${s.members} Personen` : "nur du"}
              </span>
            </button>
          ))}
        </Card>
        <Button
          variant="secondary"
          icon={<Plus className="size-4" />}
          onClick={create}
          className="mt-3 w-full"
        >
          Neuer Bereich
        </Button>
        <p className="mt-3 text-xs text-muted">
          Ein Bereich ist eine eigene Ablage mit eigenen Dokumenten, Verträgen
          und Fristen. Allein brauchst du nur einen. Weitere lohnen sich, wenn
          du Dinge strikt trennen willst (z. B. privat und Firma) oder einen
          Teil mit anderen teilen willst (z. B. „Haushalt“ mit der Familie) –
          jeder sieht nur die Bereiche, in die er eingeladen wurde. Für Arten
          wie „Rechnung“ besser Tags oder Dokumentarten nehmen.
        </p>
      </div>
      {current && <SpaceDetail key={current.id} space={current} />}
    </div>
  );
}

function SpaceDetail({ space }: { space: Space }) {
  const { me, reloadSpaces } = useApp();
  const toast = useToast();
  const [members, setMembers] = useState<Member[]>([]);
  const [directory, setDirectory] = useState<
    { id: string; username: string; display_name: string }[]
  >([]);
  const [audit, setAudit] = useState<
    | {
        at: string;
        username: string | null;
        action: string;
        title: string | null;
      }[]
    | null
  >(null);
  const [addUser, setAddUser] = useState("");
  const [addRole, setAddRole] = useState("editor");
  const owner = space.role === "owner";

  const load = () =>
    api<Member[]>(`/spaces/${space.id}/members`)
      .then(setMembers)
      .catch(toast.error);
  useEffect(() => {
    load();
    if (owner)
      api<typeof directory>("/users/directory")
        .then(setDirectory)
        .catch(() => {});
  }, [space.id]); // eslint-disable-line react-hooks/exhaustive-deps

  const setRole = async (user: string, role: string) => {
    try {
      await api(`/spaces/${space.id}/members/${user}`, {
        method: "PUT",
        body: { role },
      });
      load();
      reloadSpaces();
    } catch (e) {
      toast.error(e);
    }
  };
  const removeMember = async (m: Member) => {
    const self = m.user_id === me.id;
    if (
      !confirmAction(
        self
          ? `„${space.name}“ verlassen? Du siehst die Dokumente darin dann nicht mehr.`
          : `${m.display_name || m.username} aus „${space.name}“ entfernen?`,
      )
    )
      return;
    try {
      await api(`/spaces/${space.id}/members/${m.user_id}`, {
        method: "DELETE",
      });
      if (self) await reloadSpaces();
      else load();
    } catch (e) {
      toast.error(e);
    }
  };
  const rename = async () => {
    const name = window.prompt("Neuer Name", space.name)?.trim();
    if (!name) return;
    await api(`/spaces/${space.id}`, { method: "PUT", body: { name } }).catch(
      toast.error,
    );
    reloadSpaces();
  };
  const remove = async () => {
    const typed = window.prompt(
      `Bereich „${space.name}“ mit ALLEN ${space.documents} Dokumenten, Verträgen und Fristen endgültig löschen? Zum Bestätigen den Namen eintippen:`,
    );
    if (typed !== space.name) return;
    try {
      await api(`/spaces/${space.id}`, { method: "DELETE" });
      invalidateMeta(space.id);
      reloadSpaces();
    } catch (e) {
      toast.error(e);
    }
  };
  const candidates = directory.filter(
    (u) => !members.some((m) => m.user_id === u.id),
  );

  return (
    <div className="space-y-6">
      <Card>
        <CardHeader
          title={space.name}
          subtitle={`${space.documents} Dokumente · deine Rolle: ${ROLES[space.role]}`}
          actions={
            owner && (
              <>
                <Button variant="ghost" onClick={rename}>
                  Umbenennen
                </Button>
                <Button
                  variant="ghost"
                  onClick={() =>
                    api<typeof audit>(`/spaces/${space.id}/audit`)
                      .then(setAudit)
                      .catch(toast.error)
                  }
                >
                  Protokoll
                </Button>
                <Button
                  variant="danger"
                  icon={<Trash2 className="size-4" />}
                  onClick={remove}
                >
                  Löschen
                </Button>
              </>
            )
          }
        />
        <div className="divide-y divide-line">
          {members.map((m) => (
            <div
              key={m.user_id}
              className="flex flex-wrap items-center gap-3 px-5 py-3"
            >
              <div className="grid size-8 place-items-center rounded-full bg-surface-2 text-sm font-semibold">
                {(m.display_name || m.username).slice(0, 1).toUpperCase()}
              </div>
              <div className="min-w-0 flex-1">
                <div className="truncate text-sm font-medium">
                  {m.display_name || m.username}{" "}
                  {m.user_id === me.id && (
                    <span className="text-muted">(du)</span>
                  )}
                </div>
                <div className="text-xs text-muted">@{m.username}</div>
              </div>
              {owner ? (
                <Select
                  value={m.role}
                  onChange={(e) => setRole(m.user_id, e.target.value)}
                  className="w-auto!"
                >
                  {Object.entries(ROLES).map(([k, v]) => (
                    <option key={k} value={k}>
                      {v}
                    </option>
                  ))}
                </Select>
              ) : (
                <Badge>{ROLES[m.role]}</Badge>
              )}
              {(owner || m.user_id === me.id) && (
                <button
                  onClick={() => removeMember(m)}
                  className="p-1.5 text-muted hover:text-bad"
                  aria-label="Entfernen"
                >
                  <Trash2 className="size-4" />
                </button>
              )}
            </div>
          ))}
        </div>
        {owner && (
          <div className="border-t border-line px-5 py-4">
            <p className="mb-2 flex items-center gap-2 text-sm font-medium">
              <Share2 className="size-4 text-accent" /> Bereich freigeben
            </p>
            {candidates.length ? (
              <div className="flex flex-wrap gap-2">
                <Select value={addUser} onChange={(e) => setAddUser(e.target.value)} className="min-w-0 flex-1 sm:w-64! sm:flex-none">
                  <option value="">Person wählen …</option>
                  {candidates.map((u) => (
                    <option key={u.id} value={u.id}>
                      {u.display_name || u.username} (@{u.username})
                    </option>
                  ))}
                </Select>
                <Select value={addRole} onChange={(e) => setAddRole(e.target.value)} className="w-auto!">
                  <option value="viewer">darf ansehen</option>
                  <option value="editor">darf bearbeiten</option>
                  <option value="owner">Mitbesitzer</option>
                </Select>
                <Button
                  icon={<UserPlus className="size-4" />}
                  disabled={!addUser}
                  onClick={async () => {
                    await setRole(addUser, addRole);
                    setAddUser("");
                  }}
                >
                  Freigeben
                </Button>
              </div>
            ) : (
              <p className="text-sm text-muted">
                {me.is_admin
                  ? "Lege unter „Nutzer“ weitere Konten an, um diesen Bereich freizugeben."
                  : "Bitte den Administrator, Konten für weitere Personen anzulegen."}
              </p>
            )}
            <p className="mt-2 text-xs text-muted">
              Ansehen: nur lesen und herunterladen. Bearbeiten: auch hochladen, ändern, löschen. Mitbesitzer: zusätzlich freigeben, umbenennen, löschen. Andere Bereiche bleiben für diese Person unsichtbar.
            </p>
          </div>
        )}
      </Card>
      <Card>
        <CardHeader title="Mehr zu diesem Bereich" />
        <div className="flex flex-wrap gap-2 px-5 py-4">
          <Link to={`/manage?space=${space.id}`} className="inline-flex items-center gap-2 rounded-lg border border-line px-3 py-2 text-sm hover:bg-surface-2">
            <Tags className="size-4 text-muted" /> Tags, Absender & Dokumentarten
          </Link>
          <Link to={`/settings?tab=fields&space=${space.id}`} className="inline-flex items-center gap-2 rounded-lg border border-line px-3 py-2 text-sm hover:bg-surface-2">
            <FolderOpen className="size-4 text-muted" /> Eigene Felder & Ablage-Ordner
          </Link>
        </div>
      </Card>
      <Modal
        open={!!audit}
        onClose={() => setAudit(null)}
        title={`Protokoll: ${space.name}`}
        wide
      >
        <p className="mb-3 text-sm text-muted">
          Wer hat wann Dokumente angesehen, heruntergeladen, geändert oder
          gelöscht (letzte 500 Einträge, 2 Jahre aufbewahrt).
        </p>
        <table className="w-full text-sm">
          <tbody className="divide-y divide-line">
            {audit?.map((a, i) => (
              <tr key={i}>
                <td className="py-1.5 pr-3 text-muted tabular-nums">
                  {fmtDateTime(a.at)}
                </td>
                <td className="py-1.5 pr-3">{a.username ?? "–"}</td>
                <td className="py-1.5 pr-3">{ACTIONS[a.action] ?? a.action}</td>
                <td className="py-1.5 text-muted">{a.title ?? ""}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </Modal>
    </div>
  );
}

const ACTIONS: Record<string, string> = {
  "document.view": "angesehen",
  "document.download": "heruntergeladen",
  "document.upload": "hochgeladen",
  "document.update": "geändert",
  "document.delete": "gelöscht",
  "contract.create": "Vertrag angelegt",
  "contract.auto": "Vertrag automatisch angelegt",
  "contract.link": "Brief automatisch beim Vertrag abgelegt",
  "contract.price": "Vertragsbetrag aus Brief übernommen",
  "contract.update": "Vertrag geändert",
  "contract.delete": "Vertrag gelöscht",
  "sign.create": "Vertrag zum Unterschreiben angelegt",
  "sign.invite": "Einladung zum Unterschreiben verschickt",
  "sign.copy": "Unterschriebenes Dokument per E-Mail verschickt",
  "sign.signed": "unterschrieben",
  "sign.done": "Vertrag fertig unterschrieben",
  "sign.cancel": "Unterschrift zurückgezogen",
  "sign.delete": "Unterschriften-Vorgang gelöscht",
  "sign.template_create": "Vertragsvorlage angelegt",
  "sign.template_update": "Vertragsvorlage geändert",
  "sign.template_delete": "Vertragsvorlage gelöscht",
  "member.set": "Mitglied/Rolle gesetzt",
  "member.remove": "Mitglied entfernt",
  "share.download": "über Teilen-Link abgerufen",
  "share.guessing": "Teilen-Link: viele falsche Passwörter",
  "space.owner": "Besitzer übertragen",
  "import.paperless": "Paperless-Import gestartet",
  "document.title_auto": "Titel automatisch vergeben",
  "titles.preview": "Titelvorschläge vom Administrator angesehen",
  "import.cancel": "Paperless-Import abgebrochen",
  export: "Alle Dokumente exportiert",
  "export.tax": "Steuer-Export heruntergeladen",
};

const ALGOS: { id: MatchAlgo; label: string; hint: string }[] = [
  {
    id: "auto",
    label: "Automatisch (lernt)",
    hint: "Lernt aus deinen Dokumenten, die schon so zugeordnet sind. Ohne Suchtext.",
  },
  {
    id: "any",
    label: "Eines der Wörter",
    hint: "Mindestens eines der Wörter kommt vor. „Mehrere Wörter“ in Anführungszeichen bleiben zusammen.",
  },
  {
    id: "all",
    label: "Alle Wörter",
    hint: "Alle Wörter kommen vor, egal in welcher Reihenfolge.",
  },
  {
    id: "literal",
    label: "Exakt",
    hint: "Genau dieser Text kommt als ganze Wörter vor.",
  },
  {
    id: "regex",
    label: "Regulärer Ausdruck",
    hint: "Für Fortgeschrittene, z. B. Kundennr\\.?\\s*12345",
  },
  {
    id: "fuzzy",
    label: "Ungefähr",
    hint: "Wie „Exakt“, toleriert aber Tipp- und Texterkennungsfehler.",
  },
  {
    id: "none",
    label: "Nie automatisch",
    hint: "Wird nur von Hand zugeordnet.",
  },
];
const COLORS = [
  "#8b5cf6",
  "#3b82f6",
  "#06b6d4",
  "#10b981",
  "#84cc16",
  "#f59e0b",
  "#f97316",
  "#ef4444",
  "#ec4899",
  "#64748b",
];

function algoLabel(i: MetaItem) {
  if (i.path !== null && (i.match_algo === "none" || i.match_algo === "auto"))
    return `${i.path} · nur von Hand`;
  if (i.path !== null)
    return `${i.path} · ${ALGOS.find((a) => a.id === i.match_algo)?.label}: ${i.match_text || "–"}`;
  if (i.match_algo === "auto" || i.match_algo === "none")
    return ALGOS.find((a) => a.id === i.match_algo)!.label;
  return `${ALGOS.find((a) => a.id === i.match_algo)?.label}: ${i.match_text || "–"}`;
}

/** Bearbeiten eines Eintrags inkl. Zuordnungsregel (wie in Paperless). */
function MetaEditor({
  spaceId,
  kind,
  item,
  onClose,
  onSaved,
}: {
  spaceId: string;
  kind: string;
  item: MetaItem | "new";
  onClose: () => void;
  onSaved: () => void;
}) {
  const toast = useToast();
  const init = item === "new" ? null : item;
  const [name, setName] = useState(init?.name ?? "");
  const [color, setColor] = useState(
    init?.color ?? COLORS[Math.floor(Math.random() * COLORS.length)],
  );
  const isPath = kind === "paths";
  const [algo, setAlgo] = useState<MatchAlgo>(
    init?.match_algo ?? (isPath ? "none" : "auto"),
  );
  const [path, setPath] = useState(
    init?.path ?? "{correspondent}/{created_year}/{title}",
  );
  const [text, setText] = useState(init?.match_text ?? "");
  const [insensitive, setInsensitive] = useState(
    init?.match_insensitive ?? true,
  );
  const [inbox, setInbox] = useState(init?.is_inbox ?? false);
  const [sample, setSample] = useState("");
  const [result, setResult] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  const needsText = algo !== "auto" && algo !== "none";
  const rule = {
    match_algo: algo,
    match_text: needsText ? text : "",
    match_insensitive: insensitive,
    is_inbox: inbox,
  };

  const save = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    try {
      const body = {
        name: name.trim() || (isPath ? pathName(path) || "Speicherpfad" : ""),
        color: kind === "tags" ? color : null,
        ...(isPath ? { path: path.trim() } : {}),
        ...rule,
      };
      if (init)
        await api(`/spaces/${spaceId}/${kind}/${init.id}`, {
          method: "PUT",
          body,
        });
      else await api(`/spaces/${spaceId}/${kind}`, { body });
      onSaved();
      onClose();
    } catch (err) {
      toast.error(err);
    } finally {
      setBusy(false);
    }
  };
  const test = async () => {
    try {
      const r = await api<{ match: boolean }>(`/spaces/${spaceId}/match-test`, {
        body: { ...rule, text: sample },
      });
      setResult(r.match);
    } catch (err) {
      toast.error(err);
    }
  };

  return (
    <Modal
      open
      onClose={onClose}
      title={init ? `„${init.name}“ bearbeiten` : "Neuer Eintrag"}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Abbrechen
          </Button>
          <Button type="submit" form="meta-edit" loading={busy}>
            Speichern
          </Button>
        </>
      }
    >
      <form id="meta-edit" onSubmit={save} className="space-y-4">
        <Field label={isPath ? "Name (optional)" : "Name"}>
          <Input
            value={name}
            onChange={(e) => setName(e.target.value)}
            required={!isPath}
            maxLength={60}
            autoFocus={!isPath}
            placeholder={isPath ? pathName(path) || "Speicherpfad" : undefined}
          />
        </Field>
        {kind === "tags" && (
          <Field label="Farbe">
            <div className="flex flex-wrap gap-2">
              {COLORS.map((c) => (
                <button
                  key={c}
                  type="button"
                  onClick={() => setColor(c)}
                  aria-label={c}
                  className={cx(
                    "size-7 rounded-full ring-offset-2 ring-offset-surface",
                    color === c && "ring-2 ring-fg",
                  )}
                  style={{ background: c }}
                />
              ))}
            </div>
          </Field>
        )}
        {isPath && <PathTemplate value={path} onChange={setPath} />}
        <Field
          label={isPath ? "Wann wird dieser Speicherpfad verwendet?" : "Automatisch zuordnen"}
          hint={ALGOS.find((a) => a.id === algo)?.hint}
        >
          <Select
            value={algo}
            onChange={(e) => {
              setAlgo(e.target.value as MatchAlgo);
              setResult(null);
            }}
          >
            {ALGOS.filter((a) => !isPath || a.id !== "auto").map((a) => (
              <option key={a.id} value={a.id}>
                {a.label}
              </option>
            ))}
          </Select>
        </Field>
        {needsText && (
          <>
            <Field label="Suchtext">
              <Input
                value={text}
                onChange={(e) => {
                  setText(e.target.value);
                  setResult(null);
                }}
                required
                maxLength={1000}
                placeholder={
                  algo === "regex"
                    ? "z. B. Vertragsnr\\.?\\s*\\d+"
                    : "z. B. Stadtwerke München"
                }
              />
            </Field>
            <label className="flex items-center gap-2 text-sm">
              <input
                type="checkbox"
                checked={insensitive}
                onChange={(e) => setInsensitive(e.target.checked)}
              />
              Groß-/Kleinschreibung egal
            </label>
            <div className="rounded-lg border border-line p-3">
              <p className="mb-2 text-xs text-muted">
                Ausprobieren: Text aus einem Dokument einfügen
              </p>
              <Textarea
                rows={3}
                value={sample}
                onChange={(e) => {
                  setSample(e.target.value);
                  setResult(null);
                }}
              />
              <div className="mt-2 flex items-center gap-3">
                <Button
                  type="button"
                  variant="secondary"
                  onClick={test}
                  disabled={!sample.trim() || !text.trim()}
                >
                  Testen
                </Button>
                {result !== null && (
                  <Badge tone={result ? "ok" : "bad"}>
                    {result ? "Passt – würde zugeordnet" : "Passt nicht"}
                  </Badge>
                )}
              </div>
            </div>
          </>
        )}
        {kind === "tags" && (
          <label className="flex items-start gap-2 text-sm">
            <input
              type="checkbox"
              checked={inbox}
              onChange={(e) => setInbox(e.target.checked)}
              className="mt-1"
            />
            <span>
              Posteingang-Tag
              <span className="block text-xs text-muted">
                Jedes neue Dokument bekommt es, bis du es geprüft und das
                Tag entfernt hast.
              </span>
            </span>
          </label>
        )}
      </form>
    </Modal>
  );
}

export function MetaList({
  title,
  subtitle,
  spaceId,
  kind,
  items,
  onChange,
  canEdit,
  everywhere,
  tall,
}: {
  title: string;
  subtitle?: string;
  /** Ganze Seite (Verwalten): ohne feste Höhe, mit Suche */
  tall?: boolean;
  /** Tags in einem eigenen Bereich: Änderungen gelten in allen eigenen Bereichen */
  everywhere?: boolean;
  spaceId: string;
  kind: string;
  items: MetaItem[];
  onChange: () => void;
  canEdit: boolean;
}) {
  const toast = useToast();
  const [editing, setEditing] = useState<MetaItem | "new" | null>(null);
  const [q, setQ] = useState("");
  const shown = q.trim()
    ? items.filter((i) => i.name.toLowerCase().includes(q.trim().toLowerCase()))
    : items;
  const remove = async (i: MetaItem) => {
    if (
      !confirmAction(
        everywhere
          ? kind === "tags"
            ? `Tag „${i.name}“ in allen deinen Bereichen löschen? Die Dokumente bleiben erhalten, nur das Tag fällt weg.`
            : `Absender „${i.name}“ in allen deinen Bereichen löschen? Die Dokumente bleiben erhalten, nur der Absender fällt weg.`
          : `„${i.name}“ löschen? Die ${i.documents} Dokumente bleiben erhalten.`,
      )
    )
      return;
    await api(`/spaces/${spaceId}/${kind}/${i.id}`, { method: "DELETE" }).catch(
      toast.error,
    );
    onChange();
  };
  return (
    <Card>
      <CardHeader
        title={title}
        subtitle={subtitle}
        actions={
          canEdit &&
          (tall ? (
            <Button icon={<Plus className="size-4" />} onClick={() => setEditing("new")}>
              Neu
            </Button>
          ) : (
            <Button
              variant="ghost"
              icon={<Plus className="size-4" />}
              onClick={() => setEditing("new")}
              aria-label="Hinzufügen"
              title="Hinzufügen"
              className="px-2"
            />
          ))
        }
      />
      {tall && items.length > 8 && (
        <div className="border-b border-line px-5 py-3">
          <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Suchen …" />
        </div>
      )}
      <div className={cx("divide-y divide-line", !tall && "max-h-80 overflow-y-auto")}>
        {items.length === 0 && (
          <p className="px-5 py-4 text-sm text-muted">
            {tall && kind === "types"
              ? "Noch keine. NexoraVault legt Dokumentarten (Rechnung, Vertrag, Bescheid …) beim Einlesen neuer Dokumente selbst an – oder du legst sie hier an."
              : tall && kind === "paths"
                ? "Noch keine. Ein Speicherpfad legt fest, in welchem Ordner und unter welchem Namen ein Dokument im Ablage-Ordner liegt – z. B. Absender / Jahr / Titel."
                : "Noch keine"}
          </p>
        )}
        {shown.map((i) => (
          <div
            key={i.id}
            className="group flex items-center gap-2 px-5 py-2 text-sm"
          >
            <button
              onClick={() => canEdit && setEditing(i)}
              className="min-w-0 flex-1 text-left"
              title={canEdit ? "Bearbeiten" : undefined}
            >
              <span className="flex items-center gap-1.5">
                {kind === "tags" ? (
                  <TagChip name={i.name} color={i.color} />
                ) : (
                  <span className="truncate">{i.name}</span>
                )}
                {i.is_inbox && (
                  <Inbox
                    className="size-3.5 shrink-0 text-accent"
                    aria-label="Posteingang"
                  />
                )}
              </span>
              <span className="mt-0.5 flex items-center gap-1 truncate text-xs text-muted">
                <Wand2 className="size-3 shrink-0" />
                <span className="truncate">{algoLabel(i)}</span>
              </span>
            </button>
            <span className="text-xs text-muted tabular-nums">
              {i.documents}
            </span>
            {canEdit && (
              <button
                onClick={() => remove(i)}
                className="p-1 text-muted opacity-100 hover:text-bad sm:opacity-0 sm:group-hover:opacity-100"
                aria-label="Löschen"
              >
                <Trash2 className="size-3.5" />
              </button>
            )}
          </div>
        ))}
      </div>
      {editing && (
        <MetaEditor
          spaceId={spaceId}
          kind={kind}
          item={editing}
          onClose={() => setEditing(null)}
          onSaved={onChange}
        />
      )}
    </Card>
  );
}

interface Job {
  id: string;
  space_id: string;
  status: "running" | "done" | "failed";
  total: number;
  imported: number;
  summary: string;
  skipped: number;
  failed: number;
  message: string;
  source: string;
  created_at: string;
  /** läuft in einem fremden Bereich (sehen nur Administratoren) */
  foreign: boolean;
}

function Import() {
  const { spaces, bump } = useApp();
  const toast = useToast();
  const owned = spaces.filter((s) => s.role === "owner");
  const [form, setForm] = useState({ space_id: "", url: "", token: "" });
  // Bereiche kommen evtl. erst nach dem ersten Anzeigen – dann gilt der erste, den die Auswahl zeigt
  const spaceId = owned.some((s) => s.id === form.space_id)
    ? form.space_id
    : (owned.find((s) => !s.invited)?.id ?? "");
  const [jobs, setJobs] = useState<Job[]>([]);
  const [busy, setBusy] = useState(false);
  const load = () =>
    api<Job[]>("/import/jobs")
      .then(setJobs)
      .catch(() => {});
  const running = jobs.some((j) => j.status === "running" && !j.foreign);
  const cancel = (id: string) =>
    api(`/import/jobs/${id}`, { method: "DELETE" })
      .then(() => toast.ok("Import abgebrochen"))
      .catch((err) => toast.error(err))
      .finally(load);
  useEffect(() => {
    load();
  }, []);
  useEffect(() => {
    if (!running) return;
    const t = setInterval(() => {
      load();
      bump();
    }, 2000);
    return () => clearInterval(t);
  }, [running]); // eslint-disable-line react-hooks/exhaustive-deps
  const start = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    try {
      const r = await api<{ total: number }>("/import/paperless", {
        body: { ...form, space_id: spaceId },
      });
      toast.ok(`Verbunden – ${r.total} Dokumente werden übernommen`);
      setForm({ ...form, token: "" });
      invalidateMeta(spaceId);
      load();
    } catch (err) {
      toast.error(err);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="grid grid-cols-1 gap-6 lg:grid-cols-2">
      <Card>
        <CardHeader
          title="Umzug aus Paperless-ngx"
          subtitle="Übernimmt Dokumente, erkannten Text, Tags, Absender, Dokumentarten und Notizen."
        />
        <form onSubmit={start} className="space-y-4 px-5 py-4">
          <Field
            label="Adresse deines Paperless"
            hint="So, wie du Paperless im Browser öffnest"
          >
            <Input
              value={form.url}
              onChange={(e) => setForm({ ...form, url: e.target.value })}
              placeholder="https://paperless.example.com"
              required
            />
          </Field>
          <Field
            label="API-Token"
            hint="In Paperless: oben rechts auf deinen Namen → „Mein Profil“ → API-Token. Wird nicht gespeichert."
          >
            <Input
              type="password"
              value={form.token}
              onChange={(e) => setForm({ ...form, token: e.target.value })}
              autoComplete="off"
              required
            />
          </Field>
          <Field label="In Bereich">
            <Select
              value={spaceId}
              required
              onChange={(e) => setForm({ ...form, space_id: e.target.value })}
            >
              {!spaceId && (
                <option value="" disabled>
                  Bitte wählen
                </option>
              )}
              {owned.map((s) => (
                <option key={s.id} value={s.id}>
                  {spaceLabel(s)}
                </option>
              ))}
            </Select>
          </Field>
          <Button
            type="submit"
            loading={busy}
            icon={<Database className="size-4" />}
            disabled={running}
          >
            Import starten
          </Button>
          <p className="text-xs text-muted">
            Du kannst den Import jederzeit wiederholen – bereits übernommene
            Dokumente werden übersprungen. Paperless selbst wird dabei nicht
            verändert.
          </p>
        </form>
      </Card>
      <Card>
        <CardHeader title="Bisherige Importe" />
        <div className="divide-y divide-line">
          {jobs.length === 0 && (
            <p className="px-5 py-4 text-sm text-muted">Noch keine</p>
          )}
          {jobs.map((j) => {
            const done = j.imported + j.skipped + j.failed;
            return (
              <div key={j.id} className="space-y-2 px-5 py-3 text-sm">
                <div className="flex items-center justify-between gap-2">
                  <span className="truncate text-muted">
                    {j.foreign ? "Import eines anderen Benutzers" : j.source}
                  </span>
                  <Badge
                    tone={
                      j.status === "done"
                        ? "ok"
                        : j.status === "failed"
                          ? "bad"
                          : "accent"
                    }
                  >
                    {j.status === "done"
                      ? "fertig"
                      : j.status === "failed"
                        ? "abgebrochen"
                        : "läuft"}
                  </Badge>
                </div>
                <div className="h-1.5 overflow-hidden rounded-full bg-surface-2">
                  <div
                    className="h-full bg-accent transition-all"
                    style={{
                      width: `${j.total ? (done / j.total) * 100 : 100}%`,
                    }}
                  />
                </div>
                <div className="text-xs text-muted">
                  {j.imported} übernommen · {j.skipped} übersprungen ·{" "}
                  {j.failed} Fehler · von {j.total} · {fmtDate(j.created_at)}
                </div>
                {j.status === "running" && (
                  <Button
                    type="button"
                    variant="ghost"
                    onClick={() => cancel(j.id)}
                  >
                    Import abbrechen
                  </Button>
                )}
                {j.summary && (
                  <div className="text-xs text-muted">{j.summary}</div>
                )}
                {j.message && (
                  <pre className="whitespace-pre-wrap text-xs text-bad">
                    {j.message}
                  </pre>
                )}
              </div>
            );
          })}
        </div>
      </Card>
    </div>
  );
}

interface UserRow {
  id: string;
  username: string;
  email: string;
  display_name: string;
  is_admin: boolean;
  disabled: boolean;
  created_at: string;
  two_factor: boolean;
}

function UsersTab() {
  const { me } = useApp();
  const toast = useToast();
  const [users, setUsers] = useState<UserRow[]>([]);
  const [create, setCreate] = useState(false);
  const [form, setForm] = useState({
    username: "",
    email: "",
    password: "",
    is_admin: false,
  });
  // Bei fremden Zugängen und Adminrechten fragt der Server nach dem eigenen Passwort (und Code)
  const [ask, setAsk] = useState<{ text: string; run: (own: { current_password: string; code: string }) => Promise<void> } | null>(null);
  const [own, setOwn] = useState({ current_password: "", code: "" });
  const [busy, setBusy] = useState(false);
  const load = () => api<UserRow[]>("/users").then(setUsers).catch(toast.error);
  useEffect(() => {
    load();
  }, []); // eslint-disable-line react-hooks/exhaustive-deps
  const update = async (
    u: UserRow,
    patch: Partial<UserRow> & { password?: string; reset_two_factor?: boolean },
  ) => {
    const send = async (extra: object) => {
      await api(`/users/${u.id}`, {
        method: "PUT",
        body: { is_admin: u.is_admin, disabled: u.disabled, ...patch, ...extra },
      });
      load();
      if (patch.password) toast.ok("Passwort gesetzt");
    };
    if (patch.password || patch.reset_two_factor || patch.is_admin || (u.is_admin && patch.disabled === false))
      return setAsk({ text: patch.password ? `Neues Passwort für ${u.username} setzen` : patch.reset_two_factor ? `Zwei-Faktor-Anmeldung von ${u.username} zurücksetzen` : `${u.username} zum Administrator machen`, run: send });
    try {
      await send({});
    } catch (e) {
      toast.error(e);
    }
  };
  const confirmOwn = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!ask) return;
    setBusy(true);
    try {
      await ask.run(own);
      setAsk(null);
      setOwn({ current_password: "", code: "" });
    } catch (err) {
      toast.error(err);
    } finally {
      setBusy(false);
    }
  };
  const remove = async (u: UserRow) => {
    if (
      !confirmAction(
        `${u.username} löschen? Bereiche, die nur ihm gehören und mit niemandem geteilt sind, werden mit allen Dokumenten gelöscht.`,
      )
    )
      return;
    const send = async (query = "") => {
      await api(`/users/${u.id}${query}`, { method: "DELETE" });
      load();
    };
    try {
      try {
        await send();
      } catch (e) {
        // Geteilte Bereiche, in denen sonst nur Leser sind
        if (!(e instanceof ApiError) || e.status !== 409) throw e;
        if (confirmAction(`${e.message}\n\nOK: Die Person wird Besitzer.`)) await send("?readonly_spaces=handover");
        else if (confirmAction("Stattdessen diese Bereiche mit allen Dokumenten endgültig löschen?")) await send("?readonly_spaces=delete");
      }
    } catch (e) {
      toast.error(e);
    }
  };
  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    const send = async (extra: object) => {
      await api("/users", { body: { ...form, ...extra } });
      setCreate(false);
      setForm({ username: "", email: "", password: "", is_admin: false });
      toast.ok("Konto angelegt – jetzt unter „Bereiche & Teilen“ einladen");
      load();
    };
    if (form.is_admin) {
      setCreate(false);
      return setAsk({ text: `${form.username} als Administrator anlegen`, run: send });
    }
    try {
      await send({});
    } catch (err) {
      toast.error(err);
    }
  };
  return (
    <Card>
      <CardHeader
        title="Nutzer"
        subtitle="Jede Person hat ihren eigenen privaten Bereich. Gemeinsame Bereiche teilst du unter „Bereiche & Teilen“."
        actions={
          <Button
            icon={<UserPlus className="size-4" />}
            onClick={() => setCreate(true)}
          >
            Konto anlegen
          </Button>
        }
      />
      <div className="divide-y divide-line">
        {users.map((u) => (
          <div
            key={u.id}
            className="flex flex-wrap items-center gap-3 px-5 py-3"
          >
            <Users className="size-4 text-muted" />
            <div className="min-w-0 flex-1">
              <div className="text-sm font-medium">
                {u.display_name || u.username}{" "}
                <span className="text-muted">@{u.username}</span>
              </div>
              <div className="text-xs text-muted">
                {u.email || "keine E-Mail"}
              </div>
            </div>
            {u.is_admin && <Badge tone="accent">Admin</Badge>}
            {u.disabled && <Badge tone="bad">gesperrt</Badge>}
            <Badge tone={u.two_factor ? "ok" : "neutral"}>{u.two_factor ? "2FA an" : "ohne 2FA"}</Badge>
            {u.id !== me.id && (
              <div className="flex flex-wrap gap-1">
                <Button
                  variant="ghost"
                  onClick={() => update(u, { is_admin: !u.is_admin })}
                >
                  {u.is_admin ? "Admin entziehen" : "Zum Admin"}
                </Button>
                <Button
                  variant="ghost"
                  onClick={() => update(u, { disabled: !u.disabled })}
                >
                  {u.disabled ? "Entsperren" : "Sperren"}
                </Button>
                <Button
                  variant="ghost"
                  onClick={() => {
                    const p = window.prompt(
                      `Neues Passwort für ${u.username} (mind. 10 Zeichen)`,
                    );
                    if (p) update(u, { password: p });
                  }}
                >
                  Passwort
                </Button>
                {u.two_factor && (
                  <Button
                    variant="ghost"
                    onClick={() =>
                      confirmAction(`Zwei-Faktor-Anmeldung von ${u.username} zurücksetzen? Nur, wenn du sicher bist, dass die Anfrage wirklich von dieser Person kommt.`) &&
                      update(u, { reset_two_factor: true })
                    }
                  >
                    2FA zurücksetzen
                  </Button>
                )}
                <button
                  onClick={() => remove(u)}
                  className="p-2 text-muted hover:text-bad"
                  aria-label="Löschen"
                >
                  <Trash2 className="size-4" />
                </button>
              </div>
            )}
          </div>
        ))}
      </div>
      <Modal
        open={!!ask}
        onClose={() => (setAsk(null), setOwn({ current_password: "", code: "" }))}
        title="Mit deinem Passwort bestätigen"
        footer={
          <Button type="submit" form="own-form" loading={busy}>
            Bestätigen
          </Button>
        }
      >
        <form id="own-form" onSubmit={confirmOwn} className="space-y-4">
          <p className="text-sm">{ask?.text}</p>
          <Field label="Dein eigenes Passwort">
            <Input type="password" value={own.current_password} onChange={(e) => setOwn({ ...own, current_password: e.target.value })} autoComplete="current-password" required autoFocus />
          </Field>
          {me.two_factor && (
            <Field label="Code aus deiner Authenticator-App" hint="Jeder Code gilt nur einmal.">
              <Input value={own.code} onChange={(e) => setOwn({ ...own, code: e.target.value })} autoComplete="one-time-code" required className="font-mono tracking-wider" />
            </Field>
          )}
        </form>
      </Modal>
      <Modal
        open={create}
        onClose={() => setCreate(false)}
        title="Konto anlegen"
        footer={
          <Button type="submit" form="user-form">
            Anlegen
          </Button>
        }
      >
        <form id="user-form" onSubmit={submit} className="space-y-4">
          <Field label="Benutzername">
            <Input
              value={form.username}
              onChange={(e) => setForm({ ...form, username: e.target.value })}
              required
              autoFocus
            />
          </Field>
          <Field label="E-Mail (optional)">
            <Input
              type="email"
              value={form.email}
              onChange={(e) => setForm({ ...form, email: e.target.value })}
            />
          </Field>
          <Field
            label="Start-Passwort"
            hint="Mindestens 10 Zeichen. Die Person kann es danach selbst ändern."
          >
            <Input
              value={form.password}
              onChange={(e) => setForm({ ...form, password: e.target.value })}
              required
              minLength={10}
            />
          </Field>
          <label className="flex items-center gap-2 text-sm">
            <input
              type="checkbox"
              checked={form.is_admin}
              onChange={(e) => setForm({ ...form, is_admin: e.target.checked })}
              className="size-4 accent-[var(--color-accent)]"
            />{" "}
            Administrator (darf Konten und E-Mail-Versand verwalten)
          </label>
        </form>
      </Modal>
    </Card>
  );
}

function MailTab() {
  const toast = useToast();
  const { reloadStatus } = useApp();
  const [form, setForm] = useState<{
    host: string;
    port: number;
    security: string;
    username: string;
    password: string;
    from: string;
    has_password?: boolean;
  } | null>(null);
  useEffect(() => {
    api<typeof form>("/settings/mail")
      .then((s) => setForm(s && { ...s, password: "" }))
      .catch(toast.error);
  }, []); // eslint-disable-line react-hooks/exhaustive-deps
  if (!form) return null;
  const save = async (e: React.FormEvent) => {
    e.preventDefault();
    try {
      await api("/settings/mail", {
        method: "PUT",
        body: { ...form, password: form.password || null },
      });
      await reloadStatus();
      toast.ok("Gespeichert");
    } catch (err) {
      toast.error(err);
    }
  };
  return (
    <Card className="max-w-2xl">
      <CardHeader
        title="E-Mail-Versand"
        subtitle="Für Erinnerungen an Fristen und für Verträge: Einladung, Code und fertiges PDF gehen dann von allein raus. Funktioniert mit jedem Postfach, das SMTP anbietet."
      />
      <form onSubmit={save} className="space-y-4 px-5 py-4">
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-[1fr_110px_150px]">
          <Field label="SMTP-Server">
            <Input
              value={form.host}
              onChange={(e) => setForm({ ...form, host: e.target.value })}
              placeholder="smtp.example.com"
            />
          </Field>
          <Field label="Port">
            <Input
              type="number"
              value={form.port}
              onChange={(e) =>
                setForm({ ...form, port: Number(e.target.value) })
              }
            />
          </Field>
          <Field label="Verschlüsselung">
            <Select
              value={form.security}
              onChange={(e) =>
                setForm({
                  ...form,
                  security: e.target.value,
                  port:
                    e.target.value === "tls"
                      ? 465
                      : e.target.value === "starttls"
                        ? 587
                        : 25,
                })
              }
            >
              <option value="starttls">STARTTLS (587)</option>
              <option value="tls">TLS (465)</option>
              <option value="none">keine</option>
            </Select>
          </Field>
        </div>
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <Field label="Benutzername">
            <Input
              value={form.username}
              onChange={(e) => setForm({ ...form, username: e.target.value })}
              autoComplete="off"
            />
          </Field>
          <Field
            label="Passwort"
            hint={
              form.has_password
                ? "Gespeichert – leer lassen, um es zu behalten"
                : undefined
            }
          >
            <Input
              type="password"
              value={form.password}
              onChange={(e) => setForm({ ...form, password: e.target.value })}
              autoComplete="new-password"
            />
          </Field>
        </div>
        <Field label="Absender" hint="z. B. NexoraVault <fristen@example.com>">
          <Input
            value={form.from}
            onChange={(e) => setForm({ ...form, from: e.target.value })}
          />
        </Field>
        <div className="flex flex-wrap gap-2">
          <Button type="submit">Speichern</Button>
          <Button
            variant="secondary"
            icon={<Mail className="size-4" />}
            onClick={async () => {
              try {
                const r = await api<{ to: string }>("/settings/mail/test", {
                  method: "POST",
                });
                toast.ok(`Test-Mail an ${r.to} verschickt`);
              } catch (e) {
                toast.error(e);
              }
            }}
          >
            Test-Mail an mich
          </Button>
        </div>
      </form>
    </Card>
  );
}

/** QR-Code zum Verbinden: mit der Handy-Kamera scannen, die App übernimmt die Adresse. */
function AppQr() {
  const [svg, setSvg] = useState("");
  useEffect(() => {
    api<{ svg: string }>(`/app/qr?url=${encodeURIComponent(location.origin)}`)
      .then((r) => setSvg(r.svg))
      .catch(() => {});
  }, []);
  if (!svg) return null;
  return (
    <div className="flex items-center gap-4 rounded-lg border border-line p-3">
      <img
        src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`}
        alt="QR-Code zum Verbinden der App"
        className="size-28 shrink-0 rounded bg-white p-1"
      />
      <p className="text-xs">
        <strong className="text-fg">App schon installiert?</strong> Diesen Code mit der Handy-Kamera scannen – die App
        verbindet sich dann mit <code className="break-all">{location.origin}</code>. Im selben WLAN findet sie den Server
        meist auch von selbst.
      </p>
    </div>
  );
}

/** Android-App: Download (im Browser) bzw. Server wechseln (in der App). */
function AppCard() {
  return (
    <Card>
      <CardHeader title="Handy-App (Android)" />
      <div className="space-y-3 px-5 py-4 text-sm text-muted">
        {nativeApp ? (
          <>
            <p>
              Du nutzt die App (Version {nativeApp.version()}), verbunden mit{" "}
              <code className="break-all">{nativeApp.server()}</code>.
            </p>
            {location.protocol === "http:" ? (
              <p className="rounded-lg bg-warn/10 px-3 py-2 text-warn">
                Verbindung <b>unverschlüsselt</b> (http). Die App erlaubt das nur im Heimnetz. Für unterwegs eine https://-Adresse
                einrichten, z. B. per Reverse-Proxy oder Cloudflare-Tunnel – oder per VPN ins Heimnetz.
              </p>
            ) : (
              <p className="text-ok">Verbindung verschlüsselt (https).</p>
            )}
            <Button variant="secondary" icon={<Smartphone className="size-4" />} onClick={() => nativeApp?.changeServer()}>
              Server-Adresse ändern
            </Button>
          </>
        ) : (
          <>
            <p>
              Eigener Dokumenten-Scanner mit automatischer Aufnahme, „Teilen → NexoraVault“ aus anderen Apps und Downloads direkt
              aufs Handy. Im WLAN findet die App diesen Server von selbst.
            </p>
            <a
              href={PLAY_URL}
              target="_blank"
              rel="noopener"
              className="inline-flex items-center gap-2 rounded-lg bg-accent px-3.5 py-2 text-sm font-medium text-on-accent shadow-sm hover:bg-accent-strong"
            >
              <Download className="size-4" /> Bei Google Play
            </a>
            <p className="text-xs">Updates kommen automatisch über den Play Store.</p>
            <AppQr />
          </>
        )}
      </div>
    </Card>
  );
}

function About() {
  const { status, me } = useApp();
  const t = status.tools ?? {
    ocrmypdf: false,
    tesseract: false,
    pdftoppm: false,
  };
  return (
    <div className="grid max-w-4xl gap-6 md:grid-cols-2">
      {me.is_admin && <UpdateCard />}
      <Card>
        <CardHeader
          title="NexoraVault"
          subtitle={`Version ${status.version ?? "–"}`}
        />
        <div className="space-y-3 px-5 py-4 text-sm text-muted">
          <p>
            Dokumente, Verträge und Fristen an einem Ort – selbst gehostet,
            verschlüsselt gespeichert, kostenlos und quelloffen (AGPL-3.0).
          </p>
          <p>
            Ein Projekt von{" "}
            <a
              href="https://nexorahost.com"
              target="_blank"
              rel="noopener"
              className="text-fg hover:underline"
            >
              NexoraHost
            </a>{" "}
            ·{" "}
            <a
              href="https://github.com/nexorahost/nexoravault"
              target="_blank"
              rel="noopener"
              className="text-fg hover:underline"
            >
              GitHub
            </a>
          </p>
          <p>
            Uhrzeiten: <span className="text-fg">{currentTimeZone()}</span>
            {status.timezone_set === false
              ? " (Zeit dieses Browsers – der Server hat keine Zeitzone gesetzt; bei Docker TZ=Europe/Berlin eintragen)"
              : " (Zeitzone des Servers)"}
          </p>
        </div>
      </Card>
      <Card>
        <CardHeader title="Texterkennung & Vorschau" />
        <ul className="space-y-2 px-5 py-4 text-sm">
          <Tool ok={t.ocrmypdf} name="Texterkennung für Scans (OCRmyPDF)" />
          <Tool ok={t.pdftoppm} name="Vorschaubilder (Poppler)" />
          <Tool ok={t.tesseract} name="Tesseract" />
          {!(t.ocrmypdf && t.pdftoppm) && (
            <li className="pt-2 text-xs text-muted">
              Der Installer bringt beides mit. Manuell:{" "}
              <code>apt install ocrmypdf tesseract-ocr-deu poppler-utils</code>
            </li>
          )}
        </ul>
      </Card>
      <AppCard />
      {hasCalendar && <CalendarCard />}
      <Card className="md:col-span-2">
        <CardHeader title="Sicherheit" />
        <div className="flex gap-3 px-5 py-4 text-sm text-muted">
          <ShieldCheck
            className={cx(
              "size-5 shrink-0",
              status.encrypted === false ? "text-warn" : "text-ok",
            )}
          />
          {status.encrypted === false ? (
            <p>
              <strong className="text-fg">Verschlüsselung ist aus.</strong>{" "}
              Dokumente und Datenbank liegen unverschlüsselt auf dem Server (wie
              bei Paperless). Einschalten kann der Administrator auf dem Server
              mit <code>nexoravault encryption on</code>.
            </p>
          ) : (
            <p>
              <strong className="text-fg">Verschlüsselung ist an.</strong>{" "}
              Dateien und Datenbank (inkl. erkanntem Text) liegen verschlüsselt
              auf dem Server, der Schlüssel getrennt davon. Wer nur eine
              Sicherung erbeutet, kann nichts lesen.
            </p>
          )}
        </div>
      </Card>
    </div>
  );
}

function Tool({ ok, name }: { ok: boolean; name: string }) {
  return (
    <li className="flex items-center justify-between gap-2">
      {name}
      <Badge tone={ok ? "ok" : "warn"}>{ok ? "aktiv" : "fehlt"}</Badge>
    </li>
  );
}

/** Export als normaler Ordner (ZIP). */
function Export() {
  const { spaces } = useApp();
  const [space, setSpace] = useState("");
  const href = `/api/export${space ? `?space_id=${encodeURIComponent(space)}` : ""}`;
  return (
    <Card className="max-w-3xl">
      <CardHeader
        title="Export als normaler Ordner"
        subtitle="Alle Dokumente als ganz normale Dateien – jederzeit nutzbar, auch ohne NexoraVault"
      />
      <div className="space-y-4 px-5 py-4 text-sm">
        <ul className="space-y-1.5 text-muted">
          <li className="flex gap-2">
            <FolderOpen className="mt-0.5 size-4 shrink-0 text-accent" />
            Ordner je Bereich und Absender, Dateien mit Datum und Titel benannt
            (Scans als durchsuchbare PDF, Original dabei)
          </li>
          <li className="flex gap-2">
            <Sheet className="mt-0.5 size-4 shrink-0 text-accent" />
            Tabellen für Excel: Dokumente mit Tags, Verträge, Fristen –
            dazu eine JSON-Datei mit allen Angaben und dem erkannten Text
          </li>
        </ul>
        <div className="flex flex-col gap-3 sm:flex-row sm:items-center">
          <Select
            value={space}
            onChange={(e) => setSpace(e.target.value)}
            className="sm:w-auto!"
          >
            <option value="">Alle meine Bereiche</option>
            {spaces.map((s) => (
              <option key={s.id} value={s.id}>
                {s.name}
              </option>
            ))}
          </Select>
          <a
            href={href}
            download
            className="inline-flex h-10 items-center justify-center gap-2 rounded-lg bg-accent px-4 text-sm font-medium text-white hover:bg-accent/90"
          >
            <Download className="size-4" /> ZIP herunterladen
          </a>
        </div>
        <p className="text-xs text-muted">
          Der Download startet sofort und wird beim Herunterladen
          zusammengestellt – auch bei vielen Gigabyte. Achtung: Der Export ist
          unverschlüsselt, also sicher aufbewahren.
        </p>
      </div>
    </Card>
  );
}

interface KeyInfo {
  key: string;
  grouped: string;
  qr_svg: string;
  server: string;
  key_file: string;
  created: string;
}

/** Notfall-Schlüssel und Verschlüsselungsstatus (nur Admins). */
function Security() {
  const { me, status, keyBackedUp } = useApp();
  const toast = useToast();
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  const [info, setInfo] = useState<KeyInfo | null>(null);
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState(!status.key_backup_needed);

  const reveal = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    try {
      setInfo(await api<KeyInfo>("/admin/key", { body: { password, code } }));
      setPassword("");
      setCode("");
    } catch (err) {
      toast.error(err);
    } finally {
      setBusy(false);
    }
  };
  const text = (i: KeyInfo) =>
    [
      "NexoraVault – Notfall-Schlüssel",
      "",
      `Server:   ${i.server}`,
      `Erstellt: ${fmtDate(i.created)}`,
      "",
      "Schlüssel (64 Zeichen):",
      i.grouped,
      "",
      "Wiederherstellen: Die 64 Zeichen ohne Leerzeichen in die Datei",
      `${i.key_file} schreiben (nur für den Dienst lesbar) und NexoraVault starten.`,
      "",
      "Diesen Schlüssel getrennt von den Sicherungen aufbewahren",
      "(z. B. im Passwortmanager oder ausgedruckt an einem sicheren Ort).",
    ].join("\r\n");
  const download = (i: KeyInfo) => {
    const url = URL.createObjectURL(
      new Blob([text(i)], { type: "text/plain;charset=utf-8" }),
    );
    const a = document.createElement("a");
    a.href = url;
    a.download = "nexoravault-notfall-schluessel.txt";
    a.click();
    URL.revokeObjectURL(url);
  };
  const print = (i: KeyInfo) => {
    const w = window.open("", "_blank", "noopener=no,width=700,height=800");
    if (!w) return toast.error("Dein Browser hat das neue Fenster blockiert. Erlaube Pop-ups für diese Seite und versuche es noch einmal.");
    const doc = w.document;
    doc.title = "NexoraVault – Notfall-Schlüssel";
    const body = doc.body;
    body.style.fontFamily = "system-ui, sans-serif";
    body.style.padding = "32px";
    const h = doc.createElement("h1");
    h.textContent = "NexoraVault – Notfall-Schlüssel";
    const pre = doc.createElement("pre");
    pre.style.fontSize = "15px";
    pre.style.whiteSpace = "pre-wrap";
    pre.textContent = text(i);
    const img = doc.createElement("img");
    img.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(i.qr_svg)}`;
    img.style.width = "220px";
    body.append(h, img, pre);
    setTimeout(() => w.print(), 300);
  };
  const confirm = async () => {
    try {
      await api("/admin/key/confirm", { method: "POST" });
      setDone(true);
      keyBackedUp();
      toast.ok("Danke! Erinnerung ausgeblendet.");
    } catch (err) {
      toast.error(err);
    }
  };

  return (
    <div className="grid max-w-4xl grid-cols-1 gap-6">
      <Card>
        <CardHeader title="Speicherung" />
        <div className="flex gap-3 px-5 py-4 text-sm text-muted">
          <ShieldCheck
            className={cx(
              "size-5 shrink-0",
              status.encrypted === false ? "text-warn" : "text-ok",
            )}
          />
          <div className="space-y-2">
            {status.encrypted === false ? (
              <p>
                <strong className="text-fg">Verschlüsselung: aus.</strong>{" "}
                Dokumente und Datenbank liegen unverschlüsselt auf dem Server.
              </p>
            ) : (
              <p>
                <strong className="text-fg">Verschlüsselung: an.</strong>{" "}
                Dateien und Datenbank (inkl. erkanntem Text, Notizen, Verträgen)
                sind ohne Schlüssel unlesbar – auch für den Hoster oder wer eine
                Sicherung erbeutet.
              </p>
            )}
            <p>
              Umstellen auf dem Server (Dienst vorher stoppen):{" "}
              <code className="rounded bg-surface-2 px-1.5 py-0.5 text-xs">
                sudo -u nexoravault nexoravault encryption{" "}
                {status.encrypted === false ? "on" : "off"}
              </code>
            </p>
          </div>
        </div>
      </Card>

      {status.encrypted !== false && (
        <Card>
          <CardHeader
            title="Notfall-Schlüssel"
            subtitle={
              done
                ? "Gesichert – du kannst ihn jederzeit erneut anzeigen"
                : "Noch nicht gesichert"
            }
          />
          <div className="space-y-4 px-5 py-4 text-sm">
            <p className="text-muted">
              Ohne diesen Schlüssel lassen sich deine Dokumente aus einer
              Sicherung <strong className="text-fg">nicht</strong>{" "}
              wiederherstellen – auch nicht von uns. Bewahre ihn getrennt von
              den Sicherungen auf, z. B. im Passwortmanager oder ausgedruckt.
            </p>
            {!info ? (
              <form
                onSubmit={reveal}
                className="flex flex-col gap-3 sm:flex-row sm:items-end"
              >
                <Field label="Dein Passwort zur Bestätigung" className="flex-1">
                  <Input
                    type="password"
                    value={password}
                    onChange={(e) => setPassword(e.target.value)}
                    autoComplete="current-password"
                    required
                  />
                </Field>
                {me.two_factor && (
                  <Field label="Code aus der App">
                    <Input value={code} onChange={(e) => setCode(e.target.value)} autoComplete="one-time-code" required className="font-mono tracking-wider" />
                  </Field>
                )}
                <Button
                  type="submit"
                  loading={busy}
                  icon={<KeyRound className="size-4" />}
                >
                  Schlüssel anzeigen
                </Button>
              </form>
            ) : (
              <div className="space-y-4">
                <div className="flex flex-col items-start gap-4 sm:flex-row">
                  <img
                    src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(info.qr_svg)}`}
                    alt="QR-Code des Schlüssels"
                    className="size-44 shrink-0 rounded-lg border border-line bg-white p-1"
                  />
                  <div className="min-w-0 space-y-2">
                    <p className="text-xs text-muted">Schlüssel (64 Zeichen)</p>
                    <code className="block break-all rounded-lg bg-surface-2 px-3 py-2 font-mono text-sm leading-relaxed text-fg">
                      {info.grouped}
                    </code>
                    <p className="text-xs text-muted">
                      Wiederherstellen: die Zeichen ohne Leerzeichen in{" "}
                      <code>{info.key_file}</code> speichern.
                    </p>
                  </div>
                </div>
                <div className="flex flex-wrap gap-2">
                  <Button
                    variant="secondary"
                    icon={<Download className="size-4" />}
                    onClick={() => download(info)}
                  >
                    Als Datei speichern
                  </Button>
                  <Button
                    variant="secondary"
                    icon={<Printer className="size-4" />}
                    onClick={() => print(info)}
                  >
                    Drucken
                  </Button>
                  <Button variant="ghost" onClick={() => setInfo(null)}>
                    Ausblenden
                  </Button>
                </div>
              </div>
            )}
            {!done && (
              <div className="border-t border-line pt-4">
                <Button
                  onClick={confirm}
                  disabled={!info}
                  className="whitespace-normal!"
                  icon={<Check className="size-4" />}
                >
                  Ich habe den Schlüssel sicher aufbewahrt
                </Button>
                {!info && (
                  <p className="mt-2 text-xs text-muted">
                    Erst anzeigen und speichern, dann bestätigen.
                  </p>
                )}
              </div>
            )}
          </div>
        </Card>
      )}
    </div>
  );
}

/** Schalter: an/aus */
function Switch({
  on,
  onChange,
  disabled,
}: {
  on: boolean;
  onChange: (v: boolean) => void;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={on}
      disabled={disabled}
      onClick={() => onChange(!on)}
      className={cx(
        "relative inline-flex h-6 w-11 shrink-0 items-center rounded-full transition-colors disabled:opacity-50",
        on ? "bg-accent" : "bg-line",
      )}
    >
      <span
        className={cx(
          "inline-block size-5 rounded-full bg-white shadow transition-transform",
          on ? "translate-x-5.5" : "translate-x-0.5",
        )}
      />
    </button>
  );
}

const SMART: { key: keyof Features; title: string; text: string }[] = [
  {
    key: "paper",
    title: "Papier sparen",
    text: "Zeigt auf der Übersicht, was per Post kam und was digital, schlägt Absender zum Umstellen auf Online-Post vor, sagt je gescanntem Dokument, ob das Papier weg kann, und erwähnt es im Wochenüberblick.",
  },
  {
    key: "doc_types",
    title: "Dokumentarten",
    text: "Dokumente zusätzlich nach Art einteilen (Rechnung, Vertrag, Bescheid …). Aus: Die Art verschwindet überall – Liste, Filter, Dokument, Verwalten – und wird nicht mehr vergeben. Tags reichen dann meist völlig.",
  },
  {
    key: "auto_detect",
    title: "Absender und Art selbst erkennen",
    text: "Liest Absender (Briefkopf, Firmenname, Internetadresse) und Dokumentart (Rechnung, Mahnung, Vertrag, Bescheid …) aus dem Text und legt sie bei Bedarf neu an. Eigene Regeln haben immer Vorrang.",
  },
  {
    key: "auto_title",
    title: "Passende Titel vergeben",
    text: "Ersetzt nichtssagende Titel wie „Scan 2026-12-01“, „IMG_4711“, „Angebot 2026903854“ oder nur den Absendernamen durch einen, der zum Inhalt passt – z. B. „Vodafone – Rechnung Dezember 2026“. Lernt dabei von dir: Benennst du z. B. deine Vodafone-Rechnungen „Handy Rechnung 11/2026“, heißt die nächste „Handy Rechnung 12/2026“ – und jede Änderung von Hand wird zum neuen Vorbild. Selbst vergebene und sprechende Dateinamen bleiben immer. Der alte Titel lässt sich am Dokument zurückholen.",
  },
  {
    key: "extract",
    title: "Angaben automatisch erkennen",
    text: "Betrag, Fälligkeit, IBAN, Rechnungs-, Kunden- und Vertragsnummer, Laufzeit und Kündigungsfrist – mit Vorschlag per Klick (Frist eintragen, Vertrag anlegen).",
  },
  {
    key: "suggest",
    title: "Zu erledigen: Verträge und Aufgaben vorschlagen",
    text: "Findet in Briefen, was zu tun ist (bezahlen, unterschreiben, Unterlagen einreichen, antworten, Termine), erkennt Verträge und Kündigungsbestätigungen und schlägt sie auf der Übersicht vor – ein Klick trägt sie ein. Braucht „Angaben automatisch erkennen“.",
  },
  {
    key: "auto_contract",
    title: "Eindeutige Verträge gleich anlegen",
    text: "Ist ein Dokument ganz sicher ein Vertrag (Vertrag, Versicherungsschein, Vertragsbestätigung mit Nummer, Beginn, Laufzeit oder Frist), wird der Vertrag mit allen Angaben aus dem Brief sofort angelegt – samt Kündigungsfrist und Erinnerung. Gibt es beim Anbieter schon einen Vertrag mit derselben Nummer, wird das Dokument nur dort abgelegt. Braucht „Zu erledigen“.",
  },
  {
    key: "missing",
    title: "Fehlende Dokumente melden",
    text: "Kommt von einem Absender sonst regelmäßig etwas (monatlich, vierteljährlich, jährlich), meldet NexoraVault, wenn es ausbleibt.",
  },
  {
    key: "price",
    title: "Preiserhöhungen melden",
    text: "Wenn ein Betrag gegenüber den letzten Malen um mehr als 5 % steigt – z. B. Abschlag, Beitrag, Miete.",
  },
  {
    key: "similar",
    title: "Doppelte Scans erkennen",
    text: "Derselbe Brief zweimal eingescannt (gleiches Datum, gleicher Betrag, fast gleicher Text).",
  },
  {
    key: "tax",
    title: "Steuer-Export",
    text: "Alle Dokumente eines Jahres mit einem Tag als ZIP – mit Summen je Absender.",
  },
  {
    key: "digest",
    title: "Wochenüberblick per E-Mail",
    text: "Montags: was diese Woche fällig wird, was fehlt, was neu ist. Braucht den E-Mail-Versand.",
  },
  {
    key: "letter_pdf",
    title: "Kündigungsschreiben als PDF",
    text: "Fertiges PDF zum Ausdrucken oder Versenden, direkt aus dem Vertrag.",
  },
  {
    key: "update_check",
    title: "Nach Updates suchen",
    text: "Zweimal am Tag bei GitHub nachsehen, ob es eine neue Version gibt (nur Administratoren sehen den Hinweis). Es werden keine Daten übertragen.",
  },
  {
    key: "mail_import",
    title: "E-Mail-Import",
    text: "Nutzer können Postfächer verbinden; Rechnungen und Anhänge landen nach Regeln automatisch im richtigen Bereich. Abruf alle paar Minuten, ohne Dauerverbindung.",
  },
];

const MODULES: typeof SMART = [
  {
    key: "sign",
    title: "Verträge unterschreiben",
    text: "Eigener Bereich „Unterschriften“: PDFs an Kunden schicken, die sie direkt am Handy unterschreiben – mit Bestätigungscode, Ablaufprotokoll und versiegeltem PDF. Dafür muss NexoraVault per https aus dem Internet erreichbar sein.",
  },
];

function FeaturesTab({ part }: { part: "smart" | "power" }) {
  const toast = useToast();
  const [info, setInfo] = useState<FeatureInfo | null>(null);
  useEffect(() => {
    loadFeatures(true).then(setInfo).catch(toast.error);
  }, []); // eslint-disable-line react-hooks/exhaustive-deps
  if (!info) return null;
  const f = info.features;
  const save = async (next: Features) => {
    setInfo({ ...info, features: next });
    try {
      await api("/settings/features", { method: "PUT", body: next });
      setInfo(await loadFeatures(true));
    } catch (e) {
      toast.error(e);
      setInfo(await loadFeatures(true));
    }
  };
  const m = info.machine;
  return (
    <div className="max-w-3xl space-y-6">
      {part === "smart" && (
      <Card>
        <CardHeader title="Zusatzmodule" subtitle="Größere Extras, anfangs ausgeschaltet." />
        <ul className="divide-y divide-line">
          {MODULES.map((x) => (
            <li key={x.key} className="flex items-start justify-between gap-4 px-5 py-3.5">
              <div className="min-w-0">
                <p className="text-sm font-medium">{x.title}</p>
                <p className="mt-0.5 text-xs text-muted">{x.text}</p>
                {f[x.key] && (
                  <Link to="/contracts/signatures" className="mt-1.5 inline-block text-xs text-accent hover:underline">
                    Zu den Unterschriften
                  </Link>
                )}
              </div>
              <Switch on={f[x.key] as boolean} onChange={(v) => save({ ...f, [x.key]: v }).then(() => location.reload())} />
            </li>
          ))}
        </ul>
      </Card>
      )}
      {part === "smart" && (
      <Card>
        <CardHeader
          title={
            <span className="flex items-center gap-2">
              <Lightbulb className="size-4 text-accent" /> Mitdenken
            </span>
          }
          subtitle="Alles läuft auf deinem Server, ohne KI und ohne Cloud – jede Funktion einzeln abschaltbar."
        />
        <ul className="divide-y divide-line">
          {SMART.map((x) => (
            <li
              key={x.key}
              className="flex items-start justify-between gap-4 px-5 py-3.5"
            >
              <div className="min-w-0">
                <p className="text-sm font-medium">{x.title}</p>
                <p className="mt-0.5 text-xs text-muted">{x.text}</p>
              </div>
              <Switch
                on={f[x.key] as boolean}
                onChange={(v) => save({ ...f, [x.key]: v })}
              />
            </li>
          ))}
        </ul>
        {f.auto_title && <AutoTitleExisting />}
      </Card>
      )}
      {part === "power" && (
      <Card>
        <CardHeader
          title={
            <span className="flex items-center gap-2">
              <Cpu className="size-4 text-accent" /> Leistung
            </span>
          }
          subtitle="Neue Dokumente werden im Hintergrund gelesen – Hochladen ist sofort fertig."
        />
        <div className="space-y-4 px-5 py-4">
          <Field
            label="Modus"
            hint={`Erkannt: ${m.memory_mb >= 1024 ? `${(m.memory_mb / 1024).toFixed(1).replace(".", ",")} GB` : `${m.memory_mb} MB`} Arbeitsspeicher, ${m.cpus} ${m.cpus === 1 ? "Kern" : "Kerne"} → ${m.power === "eco" ? "Sparsam" : "Normal"}, ${m.workers} ${m.workers === 1 ? "Dokument" : "Dokumente"} gleichzeitig`}
          >
            <Select
              value={f.power}
              onChange={(e) =>
                save({ ...f, power: e.target.value as Features["power"] })
              }
            >
              <option value="auto">Automatisch (empfohlen)</option>
              <option value="eco">
                Sparsam – für NAS, Raspberry Pi, kleine Server
              </option>
              <option value="normal">
                Normal – mehrere Dokumente gleichzeitig
              </option>
            </Select>
          </Field>
          <Field
            label={
              <span className="flex items-center gap-1.5">
                <Moon className="size-4 text-muted" /> Wann gescannte Dokumente
                gelesen werden
              </span>
            }
            hint="Neue Scans sind sofort da und über Titel und Dateiname auffindbar – den Text liest NexoraVault dann, wenn es laut Einstellung darf."
          >
            <Select
              value={f.ocr_schedule}
              onChange={(e) =>
                save({
                  ...f,
                  ocr_schedule: e.target.value as Features["ocr_schedule"],
                })
              }
            >
              <option value="always">Sofort (empfohlen)</option>
              <option value="idle">Wenn der Server wenig zu tun hat</option>
              <option value="window">Nur in einem Zeitraum</option>
              <option value="window_or_idle">
                Im Zeitraum oder wenn der Server wenig zu tun hat
              </option>
            </Select>
          </Field>
          {(f.ocr_schedule === "window" ||
            f.ocr_schedule === "window_or_idle") && (
            <div className="grid grid-cols-2 gap-3">
              <Field label="Von">
                <Select
                  value={f.ocr_from}
                  onChange={(e) =>
                    save({ ...f, ocr_from: Number(e.target.value) })
                  }
                >
                  {Array.from({ length: 24 }, (_, h) => (
                    <option key={h} value={h}>
                      {String(h).padStart(2, "0")}:00 Uhr
                    </option>
                  ))}
                </Select>
              </Field>
              <Field label="Bis">
                <Select
                  value={f.ocr_to}
                  onChange={(e) =>
                    save({ ...f, ocr_to: Number(e.target.value) })
                  }
                >
                  {Array.from({ length: 24 }, (_, h) => (
                    <option key={h} value={h}>
                      {String(h).padStart(2, "0")}:00 Uhr
                    </option>
                  ))}
                </Select>
              </Field>
            </div>
          )}
          {(f.ocr_schedule === "idle" ||
            f.ocr_schedule === "window_or_idle") && (
            <Field
              label="Wenig zu tun heißt"
              hint="Gemessen wird, wie stark andere Programme den Prozessor gerade brauchen – die eigene Texterkennung zählt nicht mit."
            >
              <Select
                value={f.ocr_idle_percent}
                onChange={(e) =>
                  save({ ...f, ocr_idle_percent: Number(e.target.value) })
                }
              >
                {[10, 20, 30, 50, 70].map((p) => (
                  <option key={p} value={p}>
                    Auslastung unter {p} %{p === 30 ? " (empfohlen)" : ""}
                  </option>
                ))}
              </Select>
            </Field>
          )}
          {f.ocr_schedule !== "always" && (
            <Field
              label="Spätestens lesen nach"
              hint="Damit kein Dokument ewig ohne Text bleibt, falls der Server nie zur Ruhe kommt. Einzelne Dokumente lassen sich jederzeit mit „Jetzt lesen“ sofort erkennen."
            >
              <Select
                value={f.ocr_max_wait_hours}
                onChange={(e) =>
                  save({ ...f, ocr_max_wait_hours: Number(e.target.value) })
                }
              >
                {[
                  [6, "6 Stunden"],
                  [12, "12 Stunden"],
                  [24, "1 Tag"],
                  [48, "2 Tagen"],
                  [168, "1 Woche"],
                  [0, "nie erzwingen"],
                ].map(([v, l]) => (
                  <option key={v} value={v}>
                    {l}
                  </option>
                ))}
              </Select>
            </Field>
          )}
          <div className="flex flex-wrap items-center gap-x-4 gap-y-1 rounded-lg bg-surface-2 px-3 py-2 text-xs text-muted">
            <span className="flex items-center gap-1.5">
              <span
                className={cx(
                  "size-2 rounded-full",
                  info.ocr.allowed_now ? "bg-ok" : "bg-warn",
                )}
              />
              {info.ocr.allowed_now
                ? "Texterkennung läuft gerade"
                : "Texterkennung wartet gerade"}
            </span>
            <span>
              Auslastung durch andere Programme: {info.ocr.busy_percent} %
            </span>
            {info.ocr.waiting > 0 && (
              <span>
                {info.ocr.waiting}{" "}
                {info.ocr.waiting === 1
                  ? "Dokument wartet"
                  : "Dokumente warten"}{" "}
                auf Texterkennung oder PDF/A
              </span>
            )}
          </div>
          <RereadSetting info={info} onToggle={(v) => save({ ...f, ocr_redo: v })} onQueued={async () => setInfo(await loadFeatures(true))} />
          <PdfaSetting info={info} onToggle={(v) => save({ ...f, pdfa: v })} onQueued={async () => setInfo(await loadFeatures(true))} />
          <p className="text-xs text-muted">
            Die Texterkennung läuft immer mit niedriger Priorität und nimmt sich
            nur die Prozessorkerne, die andere Programme gerade nicht brauchen –
            Oberfläche und andere Dienste bleiben flüssig. Schlecht lesbare
            Scans (schief, unscharf) werden automatisch ein zweites Mal
            gründlicher gelesen.
          </p>
        </div>
      </Card>
      )}
    </div>
  );
}

/** Passende Titel für vorhandene Dokumente: Vorschau, dann alle oder einzelne übernehmen */
function AutoTitleExisting() {
  const toast = useToast();
  const [busy, setBusy] = useState(false);
  const [list, setList] = useState<{ total: number; others: number; items: { id: string; old: string; new: string }[] } | null>(null);
  const [skip, setSkip] = useState<Set<string>>(new Set());
  const [others, setOthers] = useState(false);
  const check = async () => {
    setBusy(true);
    try {
      const r = await api<{ total: number; others: number; items: { id: string; old: string; new: string }[] }>("/settings/titles/preview");
      if (r.total === 0) toast.ok("Alle vorhandenen Dokumente haben schon sprechende Titel");
      else {
        setSkip(new Set());
        setOthers(false);
        setList(r);
      }
    } catch (e) {
      toast.error(e);
    } finally {
      setBusy(false);
    }
  };
  const apply = async () => {
    if (!list) return;
    setBusy(true);
    try {
      const ids = list.items.filter((x) => !skip.has(x.id)).map((x) => x.id);
      const r = await api<{ changed: number }>("/settings/titles/apply", { method: "POST", body: { ids, others } });
      toast.ok(`${r.changed} Titel geändert – zurückholen geht am Dokument`);
      setList(null);
    } catch (e) {
      toast.error(e);
    } finally {
      setBusy(false);
    }
  };
  const chosen = list ? list.items.filter((x) => !skip.has(x.id)).length + (others ? list.others : 0) : 0;
  const own = list ? list.total - list.others : 0;
  return (
    <div className="flex flex-wrap items-center justify-between gap-2 border-t border-line px-5 py-3 text-xs">
      <span className="text-muted">Vorhandene Dokumente mit nichtssagendem Titel nachträglich umbenennen – vorher siehst du jeden Vorschlag.</span>
      <Button variant="secondary" loading={busy && !list} onClick={check}>
        Vorschläge ansehen
      </Button>
      <Modal
        open={!!list}
        onClose={() => setList(null)}
        wide
        title="Passende Titel für vorhandene Dokumente"
        footer={
          <>
            <Button variant="ghost" onClick={() => setList(null)}>
              Abbrechen
            </Button>
            <Button loading={busy} disabled={chosen === 0} onClick={apply}>
              {chosen} Titel übernehmen
            </Button>
          </>
        }
      >
        {list && (
          <div className="space-y-2">
            {own > 0 && (
              <p className="text-xs text-muted">
                {own} {own === 1 ? "Dokument hat" : "Dokumente haben"} einen nichtssagenden Titel
                {own > list.items.length ? ` – die neuesten ${list.items.length} stehen hier, der Rest geht in einem weiteren Durchgang` : ""}. Haken weg, wo du den alten Titel behalten willst.
              </p>
            )}
            {list.others > 0 && (
              <label className="flex cursor-pointer items-start gap-3 rounded-lg border border-line px-3 py-2 text-xs">
                <input type="checkbox" className="mt-0.5" checked={others} onChange={(e) => setOthers(e.target.checked)} />
                <span>
                  {own > 0 ? "Dazu " : ""}
                  {list.others} {list.others === 1 ? "Dokument" : "Dokumente"} in Bereichen, in denen du nicht Mitglied bist. Deren Titel siehst du hier nicht – mit Haken werden sie trotzdem umbenannt.
                </span>
              </label>
            )}
            {own > 0 && (
              <ul className="max-h-[55vh] divide-y divide-line overflow-y-auto rounded-lg border border-line">
                {list.items.map((x) => (
                  <li key={x.id}>
                    <label className="flex cursor-pointer items-start gap-3 px-3 py-2">
                      <input
                        type="checkbox"
                        className="mt-1"
                        checked={!skip.has(x.id)}
                        onChange={(e) => {
                          const n = new Set(skip);
                          if (e.target.checked) n.delete(x.id);
                          else n.add(x.id);
                          setSkip(n);
                        }}
                      />
                      <span className="min-w-0">
                        <span className="block truncate text-xs text-muted line-through">{x.old}</span>
                        <span className="block text-sm font-medium">{x.new}</span>
                      </span>
                    </label>
                  </li>
                ))}
              </ul>
            )}
          </div>
        )}
      </Modal>
    </div>
  );
}

/** Text immer selbst neu lesen: der Textschicht hochgeladener PDFs nicht blind vertrauen */
function RereadSetting({ info, onToggle, onQueued }: { info: FeatureInfo; onToggle: (v: boolean) => void; onQueued: () => void }) {
  const toast = useToast();
  const [busy, setBusy] = useState(false);
  const r = info.reread;
  const start = async () => {
    setBusy(true);
    try {
      const res = await api<{ queued: number }>("/settings/ocr/reread", { method: "POST" });
      toast.ok(`${res.queued} ${res.queued === 1 ? "Dokument wird" : "Dokumente werden"} im Hintergrund neu gelesen`);
      onQueued();
    } catch (e) {
      toast.error(e);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="rounded-lg border border-line px-4 py-3">
      <div className="flex items-start justify-between gap-4">
        <div className="min-w-0">
          <p className="flex items-center gap-1.5 text-sm font-medium">
            <ScanText className="size-4 text-muted" /> Text beim Hochladen immer selbst neu lesen
          </p>
          <p className="mt-0.5 text-xs text-muted">
            Viele PDFs bringen schon Text mit – oft von der Texterkennung des Scanners oder Kopierers, und die ist häufig schlecht. NexoraVault vertraut dem nicht blind, sondern liest jedes hochgeladene PDF selbst noch einmal. Echter Text (z. B. Rechnungen per E-Mail) bleibt dabei unverändert, und übernommen wird das Ergebnis nur, wenn es nicht schlechter ist. Kostet pro Dokument etwas Rechenzeit. Ausgeschaltet wird mitgelieferter Text einfach übernommen. „Neu verarbeiten“ bei einem Dokument liest es ebenfalls neu.
          </p>
        </div>
        <Switch on={info.features.ocr_redo} onChange={onToggle} />
      </div>
      {!info.pdfa.available ? (
        <p className="mt-2 text-xs text-warn">
          Auf diesem Server fehlt ocrmypdf (schlanke Installation für kleine Geräte) – mitgelieferter Text wird deshalb immer übernommen.
        </p>
      ) : (
        info.features.ocr_redo &&
        r.total > 0 && (
          <div className="mt-3 flex flex-wrap items-center justify-between gap-2 rounded-lg bg-surface-2 px-3 py-2 text-xs">
            <span className="text-muted">
              {r.queued > 0
                ? `${r.queued} von ${r.total} vorhandenen Dokumenten werden gerade neu gelesen …`
                : `Auch die ${r.total} vorhandenen PDFs und Bilder neu lesen? Läuft im Hintergrund, so wie bei „Wann gescannte Dokumente gelesen werden“ eingestellt – neue Uploads gehen vor.`}
            </span>
            {r.queued === 0 && (
              <Button variant="secondary" loading={busy} onClick={start}>
                Vorhandene neu lesen
              </Button>
            )}
          </div>
        )
      )}
    </div>
  );
}

/** PDF/A wie bei Paperless: Schalter und vorhandene Dokumente nachträglich umwandeln */
function PdfaSetting({ info, onToggle, onQueued }: { info: FeatureInfo; onToggle: (v: boolean) => void; onQueued: () => void }) {
  const toast = useToast();
  const [busy, setBusy] = useState(false);
  const p = info.pdfa;
  const convert = async () => {
    setBusy(true);
    try {
      const r = await api<{ queued: number }>("/settings/pdfa/convert", { method: "POST" });
      toast.ok(`${r.queued} ${r.queued === 1 ? "Dokument wird" : "Dokumente werden"} im Hintergrund umgewandelt`);
      onQueued();
    } catch (e) {
      toast.error(e);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="rounded-lg border border-line px-4 py-3">
      <div className="flex items-start justify-between gap-4">
        <div className="min-w-0">
          <p className="flex items-center gap-1.5 text-sm font-medium">
            <FileCheck className="size-4 text-muted" /> Archivfassung als PDF/A
          </p>
          <p className="mt-0.5 text-xs text-muted">
            Wie bei Paperless: Jedes PDF und jedes Bild bekommt zusätzlich eine durchsuchbare Fassung im Langzeitformat PDF/A – lesbar auch in Jahrzehnten noch genau gleich. Das Original bleibt immer erhalten. Kostet pro Seite etwas mehr Zeit und Speicherplatz.
          </p>
        </div>
        <Switch on={info.features.pdfa} onChange={onToggle} />
      </div>
      {!p.available ? (
        <p className="mt-2 text-xs text-warn">
          Auf diesem Server fehlt ocrmypdf (schlanke Installation für kleine Geräte) – PDF/A ist deshalb nicht möglich. Der Text wird trotzdem erkannt.
        </p>
      ) : (
        info.features.pdfa &&
        p.open > 0 && (
          <div className="mt-3 flex flex-wrap items-center justify-between gap-2 rounded-lg bg-surface-2 px-3 py-2 text-xs">
            <span className="text-muted">
              {p.queued > 0
                ? `${p.queued} von ${p.open} vorhandenen Dokumenten werden gerade umgewandelt …`
                : `${p.open} vorhandene ${p.open === 1 ? "Dokument ist" : "Dokumente sind"} noch nicht als PDF/A gespeichert.`}
            </span>
            {p.queued < p.open && (
              <Button variant="secondary" loading={busy} onClick={convert}>
                Jetzt umwandeln
              </Button>
            )}
          </div>
        )
      )}
    </div>
  );
}

function TaxExport() {
  const { spaces } = useApp();
  const feats = useFeatures();
  const [picked, setSpace] = useState("");
  const space = spaces.some((s) => s.id === picked) ? picked : (spaces[0]?.id ?? "");
  const year0 = new Date().getFullYear() - 1;
  const [year, setYear] = useState(year0);
  const [tag, setTag] = useState("");
  const { meta } = useMeta(space || null);
  useEffect(() => {
    // Tag „Steuer“ vorschlagen, falls vorhanden
    setTag(
      meta?.tags.find((t) => t.name.toLowerCase().includes("steuer"))?.id ?? "",
    );
  }, [meta]);
  if (!feats?.features.tax || spaces.length === 0) return null;
  const href = `/api/export?space_id=${encodeURIComponent(space)}&year=${year}${tag ? `&tag_id=${encodeURIComponent(tag)}` : ""}`;
  return (
    <Card className="max-w-3xl">
      <CardHeader
        title={
          <span className="flex items-center gap-2">
            <Calculator className="size-4 text-accent" /> Steuer-Export
          </span>
        }
        subtitle="Alle Belege eines Jahres auf einen Schlag – für die Steuererklärung oder den Steuerberater"
      />
      <div className="space-y-4 px-5 py-4 text-sm">
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
          <Field label="Bereich">
            <Select value={space} onChange={(e) => setSpace(e.target.value)}>
              {spaces.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.name}
                </option>
              ))}
            </Select>
          </Field>
          <Field label="Jahr">
            <Select
              value={year}
              onChange={(e) => setYear(Number(e.target.value))}
            >
              {Array.from({ length: 8 }, (_, i) => year0 + 1 - i).map((y) => (
                <option key={y} value={y}>
                  {y}
                </option>
              ))}
            </Select>
          </Field>
          <Field label="Tag">
            <Select value={tag} onChange={(e) => setTag(e.target.value)}>
              <option value="">Alle Dokumente des Jahres</option>
              {meta?.tags.map((t) => (
                <option key={t.id} value={t.id}>
                  {t.name}
                </option>
              ))}
            </Select>
          </Field>
        </div>
        <a
          href={href}
          download
          className="inline-flex h-10 items-center justify-center gap-2 rounded-lg bg-accent px-4 text-sm font-medium text-white hover:bg-accent/90"
        >
          <Download className="size-4" /> Steuer-ZIP {year} herunterladen
        </a>
        <p className="text-xs text-muted">
          Enthält die Dokumente, eine Übersicht mit den erkannten Beträgen und
          Summen je Absender. Tipp: Gib steuerrelevanten Belegen das Tag
          „Steuer“ – oder lege eine Regel an, die das automatisch tut.
        </p>
      </div>
    </Card>
  );
}

const PLACEHOLDERS: [string, string][] = [
  ["{title}", "Titel"],
  ["{correspondent}", "Absender"],
  ["{document_type}", "Art"],
  ["{created_year}", "Jahr"],
  ["{created_month}", "Monat"],
  ["{created}", "Datum"],
  ["{tag_list}", "Tags"],
  ["{original_name}", "Dateiname"],
];

/** Ordner-Ebenen zum Auswählen (Baukasten) */
const FOLDERS: [string, string][] = [
  ["{correspondent}", "Absender"],
  ["{created_year}", "Jahr"],
  ["{created_month}", "Monat"],
  ["{document_type}", "Dokumentart"],
  ["{tag_list}", "Tags"],
];
const FILES: [string, string][] = [
  ["{title}", "Titel"],
  ["{created} {title}", "Datum + Titel"],
  ["{correspondent} {created} {title}", "Absender + Datum + Titel"],
  ["{original_name}", "Ursprünglicher Dateiname"],
];
type Level = { kind: "token"; value: string } | { kind: "text"; value: string };

/** Vorlage in Ordner + Dateiname zerlegen – oder null, wenn sie nicht in den Baukasten passt */
function parseTemplate(t: string): { folders: Level[]; file: string } | null {
  const parts = t.split("/").map((p) => p.trim());
  const file = parts.pop() ?? "";
  if (!FILES.some(([v]) => v === file) || parts.length > 5) return null;
  const folders: Level[] = [];
  for (const p of parts) {
    if (FOLDERS.some(([v]) => v === p)) folders.push({ kind: "token", value: p });
    // Leerer fester Name ist erlaubt, solange er noch eingetippt wird
    else if (!/[{}]/.test(p)) folders.push({ kind: "text", value: p });
    else return null;
  }
  return { folders, file };
}

const buildTemplate = (folders: Level[], file: string) =>
  [...folders.map((f) => f.value.trim()), file].join("/");

/** Name aus dem Aufbau: „Absender / Jahr“ */
export function pathName(t: string): string {
  const p = parseTemplate(t);
  if (!p) return "";
  const names = p.folders.map((f) => (f.kind === "text" ? f.value : (FOLDERS.find(([v]) => v === f.value)?.[1] ?? "")));
  return names.length ? names.join(" / ") : "Ohne Unterordner";
}

/** Speicherpfad zusammenklicken: Ordner-Ebenen + Dateiname, mit Vorschau. Profis können die Vorlage direkt schreiben. */
export function PathTemplate({
  value,
  onChange,
  noFile,
}: {
  value: string;
  onChange: (v: string) => void;
  /** Nur Ordner wählen (Ordner-Ansicht) – der Dateiname zählt nur im Ablage-Ordner */
  noFile?: boolean;
}) {
  const parsed = parseTemplate(value);
  const [expert, setExpert] = useState(parsed === null);
  const [preview, setPreview] = useState<{
    ok: boolean;
    example?: string;
    error?: string;
  } | null>(null);
  useEffect(() => {
    const t = setTimeout(() => {
      api<{ ok: boolean; example?: string; error?: string }>("/path-preview", {
        body: { template: value },
      })
        .then(setPreview)
        .catch(() => {});
    }, 250);
    return () => clearTimeout(t);
  }, [value]);
  const folders = parsed?.folders ?? [];
  const file = parsed?.file ?? "{title}";
  const set = (f: Level[], name = file) => onChange(buildTemplate(f, name));
  const used = new Set(folders.filter((f) => f.kind === "token").map((f) => f.value));

  const example = preview?.ok && preview.example ? preview.example.split("/") : null;
  const previewBox = preview && (
    <div className={cx("rounded-lg px-3 py-2.5 text-xs", preview.ok ? "bg-surface-2" : "bg-bad/10 text-bad")}>
      {preview.ok && example ? (
        <>
          <p className="mb-1.5 text-muted">So sieht das zum Beispiel aus:</p>
          <div className="space-y-0.5 font-mono">
            {example.map((part, i) => (
              <div key={i} className="flex items-center gap-1.5 text-fg" style={{ paddingLeft: i * 14 }}>
                {i < example.length - 1 ? <FolderOpen className="size-3.5 shrink-0 text-accent" /> : <FileText className="size-3.5 shrink-0 text-muted" />}
                <span className="truncate">{part}</span>
              </div>
            ))}
          </div>
        </>
      ) : (
        preview.error
      )}
    </div>
  );

  if (expert || !parsed)
    return (
      <Field label="Vorlage" hint="Ordner mit / trennen. Die Dateiendung (.pdf) kommt automatisch dazu.">
        <Input value={value} onChange={(e) => onChange(e.target.value)} required maxLength={300} className="font-mono text-sm" />
        <div className="mt-2 flex flex-wrap gap-1">
          {PLACEHOLDERS.map(([p, l]) => (
            <button
              key={p}
              type="button"
              onClick={() => onChange(value + p)}
              className="rounded-md border border-line px-1.5 py-0.5 text-xs text-muted hover:border-accent hover:text-fg"
              title={p}
            >
              + {l}
            </button>
          ))}
        </div>
        <div className="mt-2">{previewBox}</div>
        <button
          type="button"
          onClick={() => {
            if (!parseTemplate(value)) onChange("{correspondent}/{created_year}/{title}");
            setExpert(false);
          }}
          className="mt-2 text-xs text-muted underline-offset-2 hover:text-fg hover:underline"
        >
          Zurück zum einfachen Aufbau
        </button>
      </Field>
    );

  return (
    <div className="space-y-4">
      <Field label="Ordner">
        <div className="space-y-2">
          {folders.length === 0 && <p className="text-sm text-muted">Keine Unterordner – alle Dateien liegen direkt im Bereich.</p>}
          {folders.map((f, i) => (
            <div key={i} className="flex items-center gap-2">
              <FolderOpen className="size-4 shrink-0 text-accent" style={{ marginLeft: i * 12 }} />
              <Select
                value={f.kind === "text" ? "text" : f.value}
                onChange={(e) => {
                  const n = [...folders];
                  n[i] = e.target.value === "text" ? { kind: "text", value: "" } : { kind: "token", value: e.target.value };
                  set(n);
                }}
                className="min-w-0 flex-1"
              >
                {FOLDERS.filter(([v]) => v === f.value || !used.has(v)).map(([v, l]) => (
                  <option key={v} value={v}>
                    {l}
                  </option>
                ))}
                <option value="text">Fester Name …</option>
              </Select>
              {f.kind === "text" && (
                <Input
                  value={f.value}
                  onChange={(e) => {
                    const n = [...folders];
                    n[i] = { kind: "text", value: e.target.value.replace(/[/{}]/g, "") };
                    set(n);
                  }}
                  placeholder="z. B. Steuer"
                  className="min-w-0 flex-1"
                  autoFocus
                  required
                />
              )}
              <button
                type="button"
                onClick={() => set(folders.filter((_, j) => j !== i))}
                className="rounded p-1.5 text-muted hover:bg-surface-2 hover:text-bad"
                aria-label="Ordner entfernen"
              >
                <X className="size-4" />
              </button>
            </div>
          ))}
          {folders.length < 5 && (
            <button
              type="button"
              onClick={() => {
                const next = FOLDERS.find(([v]) => !used.has(v));
                set([...folders, next ? { kind: "token", value: next[0] } : { kind: "text", value: "" }]);
              }}
              className="inline-flex items-center gap-1.5 rounded-lg border border-dashed border-line px-3 py-1.5 text-sm text-muted hover:border-accent hover:text-fg"
            >
              <Plus className="size-4" /> Ordner-Ebene
            </button>
          )}
        </div>
      </Field>
      {!noFile && (<Field label="Dateiname">
        <Select value={file} onChange={(e) => set(folders, e.target.value)}>
          {FILES.map(([v, l]) => (
            <option key={v} value={v}>
              {l}
            </option>
          ))}
        </Select>
      </Field>)}
      {previewBox}
      <button type="button" onClick={() => setExpert(true)} className="text-xs text-muted underline-offset-2 hover:text-fg hover:underline">
        Eigene Vorlage schreiben (für Profis)
      </button>
    </div>
  );
}

/** Ablage-Ordner: lesbare Kopie mit sprechenden Namen (nur ohne Verschlüsselung) */
function MirrorCard({ space }: { space: Space }) {
  const { status, reloadSpaces } = useApp();
  const toast = useToast();
  const [template, setTemplate] = useState(space.mirror_template);
  const [busy, setBusy] = useState(false);
  const available = !!status.ablage?.available;
  const owner = space.role === "owner";
  const save = async (enabled: boolean) => {
    setBusy(true);
    try {
      await api(`/spaces/${space.id}/mirror`, {
        method: "PUT",
        body: { enabled, template },
      });
      await reloadSpaces();
      toast.ok(
        enabled
          ? "Ablage-Ordner wird gefüllt"
          : "Ablage-Ordner für diesen Bereich aus",
      );
    } catch (e) {
      toast.error(e);
    } finally {
      setBusy(false);
    }
  };
  return (
    <Card>
      <CardHeader
        title={
          <span className="flex items-center gap-2">
            <FolderOpen className="size-4 text-accent" /> Ablage-Ordner
          </span>
        }
        subtitle="Alle Dokumente zusätzlich mit sprechenden Namen in Ordnern – zum Durchklicken am PC oder als Netzlaufwerk. Braucht keinen zusätzlichen Speicherplatz."
        actions={
          owner &&
          available && (
            <Switch on={space.mirror} onChange={save} disabled={busy} />
          )
        }
      />
      <div className="space-y-4 px-5 py-4 text-sm">
        {!available ? (
          <p className="text-muted">
            Nicht verfügbar, weil die Dokumente <strong>verschlüsselt</strong>{" "}
            gespeichert werden – im Ablage-Ordner lägen sie sonst doch lesbar
            auf der Festplatte. Wer den Ablage-Ordner braucht, kann die
            Verschlüsselung ausschalten (Einstellungen → Sicherheit) und z. B.
            die Festplatte selbst verschlüsseln.
          </p>
        ) : !owner ? (
          <p className="text-muted">
            {space.mirror ? "Eingeschaltet. " : ""}Nur der Besitzer des Bereichs
            kann den Ablage-Ordner ein- oder ausschalten.
          </p>
        ) : (
          <>
            <PathTemplate value={template} onChange={setTemplate} />
            <div className="flex flex-wrap items-center gap-3">
              <Button
                variant="secondary"
                onClick={() => save(space.mirror)}
                loading={busy}
                disabled={template === space.mirror_template}
              >
                Vorlage speichern
              </Button>
              <p className="text-xs text-muted">
                So sind die Ordner aufgebaut. Sollen einzelne Absender oder
                Arten woanders liegen, geht das unter „Verwalten“ →
                Speicherpfade.
              </p>
            </div>
            {status.ablage?.dir && (
              <p className="rounded-lg bg-surface-2 px-3 py-2 text-xs text-muted">
                Ort auf dem Server:{" "}
                <span className="font-mono text-fg">
                  {status.ablage.dir}/{space.name}
                </span>{" "}
                – nur zum Lesen gedacht; Änderungen dort nimmt NexoraVault nicht
                zurück. Freigabe im Netzwerk z. B. per Samba oder als
                Docker-Volume.
              </p>
            )}
          </>
        )}
      </div>
    </Card>
  );
}

// ---------------------------------------------------------------- Benutzerdefinierte Felder

function FieldsCard({ space }: { space: Space }) {
  const toast = useToast();
  const { fields, reload } = useFields(space.id);
  const [adding, setAdding] = useState(false);
  const [editing, setEditing] = useState<CustomField | null>(null);
  const canEdit = space.role !== "viewer";
  const remove = async (f: CustomField) => {
    if (
      !confirmAction(
        `Feld „${f.name}“ löschen? Die Werte bei allen Dokumenten gehen verloren.`,
      )
    )
      return;
    try {
      await api(`/spaces/${space.id}/fields/${f.id}`, { method: "DELETE" });
      reload();
    } catch (e) {
      toast.error(e);
    }
  };
  return (
    <Card>
      <CardHeader
        title="Benutzerdefinierte Felder"
        subtitle="Eigene Angaben für Dokumente – z. B. Betrag, Garantie bis, Ordner-Nr., Status"
        actions={
          canEdit && (
            <Button
              variant="secondary"
              icon={<Plus className="size-4" />}
              onClick={() => setAdding(true)}
            >
              Feld
            </Button>
          )
        }
      />
      {fields.length === 0 ? (
        <p className="px-5 py-4 text-sm text-muted">
          Noch keine Felder. Im Dokument über „Benutzerdefinierte Felder“
          hinzufügen.
        </p>
      ) : (
        <ul className="divide-y divide-line">
          {fields.map((f) => (
            <li
              key={f.id}
              className="flex items-center justify-between gap-3 px-5 py-2.5 text-sm"
            >
              <span className="min-w-0 truncate">
                {f.name}{" "}
                <span className="text-xs text-muted">
                  · {FIELD_TYPES[f.data_type]}
                  {f.data_type === "select" ? ` (${f.options.length})` : ""}
                </span>
              </span>
              {canEdit && (
                <span className="flex gap-1">
                  <Button
                    variant="ghost"
                    onClick={() => setEditing(f)}
                    className="px-2 py-1"
                  >
                    Bearbeiten
                  </Button>
                  <button
                    onClick={() => remove(f)}
                    className="rounded p-1.5 text-muted hover:text-bad"
                    aria-label={`${f.name} löschen`}
                  >
                    <Trash2 className="size-4" />
                  </button>
                </span>
              )}
            </li>
          ))}
        </ul>
      )}
      <NewFieldModal
        open={adding}
        onClose={() => setAdding(false)}
        spaceId={space.id}
        onCreated={() => reload()}
      />
      <EditFieldModal
        field={editing}
        spaceId={space.id}
        onClose={() => setEditing(null)}
        onSaved={() => reload()}
      />
    </Card>
  );
}

function EditFieldModal({
  field,
  spaceId,
  onClose,
  onSaved,
}: {
  field: CustomField | null;
  spaceId: string;
  onClose: () => void;
  onSaved: () => void;
}) {
  const toast = useToast();
  const [name, setName] = useState("");
  const [options, setOptions] = useState("");
  useEffect(() => {
    if (field) {
      setName(field.name);
      setOptions(field.options.join("\n"));
    }
  }, [field]);
  const save = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!field) return;
    try {
      await api(`/spaces/${spaceId}/fields/${field.id}`, {
        method: "PUT",
        body: {
          name,
          options: options
            .split("\n")
            .map((o) => o.trim())
            .filter(Boolean),
        },
      });
      onSaved();
      onClose();
    } catch (err) {
      toast.error(err);
    }
  };
  return (
    <Modal
      open={!!field}
      onClose={onClose}
      title="Feld bearbeiten"
      footer={
        <>
          <Button variant="secondary" onClick={onClose}>
            Abbrechen
          </Button>
          <Button type="submit" form="edit-field">
            Speichern
          </Button>
        </>
      }
    >
      <form id="edit-field" onSubmit={save} className="space-y-4">
        <Field label="Name">
          <Input
            value={name}
            onChange={(e) => setName(e.target.value)}
            required
          />
        </Field>
        {field?.data_type === "select" && (
          <Field label="Auswahlmöglichkeiten" hint="Eine pro Zeile">
            <Textarea
              rows={5}
              value={options}
              onChange={(e) => setOptions(e.target.value)}
            />
          </Field>
        )}
        <p className="text-xs text-muted">
          Typ: {field ? FIELD_TYPES[field.data_type] : ""} (lässt sich nicht
          ändern)
        </p>
      </form>
    </Modal>
  );
}

const CAL_KINDS: [string, string][] = [["contract", "Kündigungsfristen (Verträge)"], ...Object.entries(DEADLINE_KINDS)];

/** Fristen in den Kalender des Handys (nur in der Android-App). */
function CalendarCard() {
  const { spaces } = useApp();
  const toast = useToast();
  const [st, setSt] = useState<CalStatus | null>(() => calendarStatus());
  const [busy, setBusy] = useState(false);
  const s: CalSettings = st?.settings ?? { kinds: CAL_KINDS.map((k) => k[0]), spaces: [], remind: -1 };

  useEffect(() => {
    const on = (e: Event) => {
      const d = (e as CustomEvent<CalStatus>).detail;
      setSt(d);
      setBusy(false);
      if (d.denied) toast.error(new Error("Ohne Kalender-Berechtigung geht es nicht. Du kannst sie in den Android-Einstellungen der App erlauben."));
      else if (d.removed) toast.ok("Kalender „NexoraVault“ vom Handy entfernt");
      else if (d.count === -2) toast.error(new Error("Abgleich mit dem Kalender fehlgeschlagen"));
      else if (d.enabled && d.permission && d.count === undefined) sync();
    };
    window.addEventListener("nv-app-calendar", on);
    return () => window.removeEventListener("nv-app-calendar", on);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  async function sync() {
    setBusy(true);
    try {
      nativeApp?.calendarSync?.(JSON.stringify(await calendarItems()));
    } catch (e) {
      setBusy(false);
      toast.error(e);
    }
  }

  function save(next: CalSettings) {
    setBusy(true);
    setSt((o) => (o ? { ...o, settings: next } : o));
    nativeApp?.calendarSetup?.(JSON.stringify(next));
  }

  const toggle = (list: string[], v: string) => (list.includes(v) ? list.filter((x) => x !== v) : [...list, v]);
  const on = !!st?.enabled && !!st?.permission;

  return (
    <Card>
      <CardHeader title="Fristen im Handy-Kalender" />
      <div className="space-y-4 px-5 py-4 text-sm">
        <label className="flex items-start gap-3">
          <input
            type="checkbox"
            className="mt-0.5 size-5 shrink-0 accent-accent"
            checked={on}
            disabled={busy}
            onChange={(e) => {
              if (e.target.checked) save(s);
              else {
                setBusy(true);
                nativeApp?.calendarDisable?.();
              }
            }}
          />
          <span>
            <span className="font-medium text-fg">Fristen in den Kalender eintragen</span>
            <span className="block text-muted">
              Legt auf diesem Handy einen eigenen Kalender „NexoraVault – Fristen“ an (nur lokal, kein Konto). Ausschalten entfernt ihn
              samt aller Termine wieder.
            </span>
          </span>
        </label>

        {on && (
          <>
            <div>
              <p className="mb-2 text-xs font-semibold text-muted">Welche Fristen?</p>
              <div className="grid gap-2 sm:grid-cols-2">
                {CAL_KINDS.map(([k, label]) => (
                  <label key={k} className="flex items-center gap-2">
                    <input type="checkbox" className="size-4 accent-accent" checked={s.kinds.includes(k)} disabled={busy} onChange={() => save({ ...s, kinds: toggle(s.kinds, k) })} />
                    {label}
                  </label>
                ))}
              </div>
            </div>
            {spaces.length > 1 && (
              <div>
                <p className="mb-2 text-xs font-semibold text-muted">Aus welchen Bereichen? (nichts angehakt = alle)</p>
                <div className="grid gap-2 sm:grid-cols-2">
                  {spaces.map((sp) => (
                    <label key={sp.id} className="flex items-center gap-2">
                      <input type="checkbox" className="size-4 accent-accent" checked={s.spaces.includes(sp.id)} disabled={busy} onChange={() => save({ ...s, spaces: toggle(s.spaces, sp.id) })} />
                      {sp.name}
                    </label>
                  ))}
                </div>
              </div>
            )}
            <Field label="Erinnerung auf dem Handy">
              <Select value={String(s.remind)} disabled={busy} onChange={(e) => save({ ...s, remind: Number(e.target.value) })}>
                <option value="-1">wie bei der Frist eingestellt</option>
                <option value="0">am Tag selbst</option>
                <option value="1">1 Tag vorher</option>
                <option value="3">3 Tage vorher</option>
                <option value="7">1 Woche vorher</option>
                <option value="14">2 Wochen vorher</option>
                <option value="30">1 Monat vorher</option>
              </Select>
            </Field>
            <div className="flex flex-wrap items-center gap-3">
              <Button variant="secondary" disabled={busy} onClick={sync}>
                Jetzt abgleichen
              </Button>
              {st?.last && (
                <span className="text-xs text-muted">
                  {typeof st.count === "number" && st.count >= 0 && <>{st.count} Termin(e) im Kalender · </>}
                  zuletzt {fmtDateTime(st.last)}
                </span>
              )}
            </div>
            <p className="text-xs text-muted">
              Neue, geänderte und erledigte Fristen werden beim Öffnen der App und nach jeder Änderung automatisch übernommen.
            </p>
          </>
        )}
      </div>
    </Card>
  );
}
