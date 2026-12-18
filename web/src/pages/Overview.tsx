import { useDocTypes } from "../features";
import { useEffect, useState } from "react";
import { Link } from "react-router";
import {
  Copy as CopyIcon,
  FileQuestion,
  TrendingUp,
  X,
  AlertTriangle,
  ArrowRight,
  CalendarClock,
  Check,
  FileText,
  Handshake,
  Loader2,
  SlidersHorizontal,
  Wallet,
} from "lucide-react";
import {
  api,
  type DocRow,
  type Notice,
  type Overview as OverviewData,
  type SavedView,
  type Stats,
} from "../api";
import { useApp, useViews } from "../app";
import {
  CATEGORIES,
  daysUntil,
  fmtCount,
  fmtDate,
  fmtMoney,
  fmtSize,
  nowHour,
  relDays,
} from "../format";
import {
  Badge,
  Card,
  CardHeader,
  cx,
  Empty,
  Loading,
  PageHeader,
  useToast,
} from "../ui";
import { DocThumb, Popover } from "./Documents";
import Todo from "../components/Todo";
import PaperCard from "../components/PaperCard";

// ---------------------------------------------------------------- Anpassen
// Welche Bereiche die Übersicht zeigt, merkt sich der Browser (pro Gerät).
const SECTIONS = [
  { key: "kpis", label: "Kennzahlen" },
  { key: "todo", label: "Zu erledigen (aus Dokumenten)" },
  { key: "stats", label: "Statistik" },
  { key: "paper", label: "Weniger Papier" },
    { key: "notices", label: "Hinweise" },
  { key: "views", label: "Gespeicherte Ansichten" },
  { key: "next", label: "Als Nächstes (Fristen)" },
  { key: "costs", label: "Wofür das Geld geht" },
  { key: "recent", label: "Zuletzt hinzugefügt" },
] as const;
type SectionKey = (typeof SECTIONS)[number]["key"];

function useHidden(): [Set<SectionKey>, (k: SectionKey) => void] {
  const [hidden, setHidden] = useState<Set<SectionKey>>(() => {
    try {
      return new Set(
        JSON.parse(
          localStorage.getItem("nv-overview-hidden") ?? "[]",
        ) as SectionKey[],
      );
    } catch {
      return new Set();
    }
  });
  const toggle = (k: SectionKey) =>
    setHidden((h) => {
      const n = new Set(h);
      if (n.has(k)) n.delete(k);
      else n.add(k);
      try {
        localStorage.setItem("nv-overview-hidden", JSON.stringify([...n]));
      } catch {
        /* egal */
      }
      return n;
    });
  return [hidden, toggle];
}

export default function Overview() {
  const { space, me, revision, spaces } = useApp();
  const [data, setData] = useState<OverviewData | null>(null);
  const toast = useToast();
  const [hidden, toggle] = useHidden();
  const show = (k: SectionKey) => !hidden.has(k);

  useEffect(() => {
    api<OverviewData>("/overview" + (space ? `?space=${space}` : ""))
      .then(setData)
      .catch(toast.error);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [space, revision]);

  if (!data) return <Loading />;
  const markDone = async (id: string) => {
    try {
      await api(`/deadlines/${id}/done`, { body: { done: true } });
      setData((d) => d && { ...d, upcoming: d.upcoming.filter((x) => !(x.kind === "deadline" && x.id === id)) });
      toast.ok("Erledigt");
    } catch (e) {
      toast.error(e);
    }
  };
  const name = me.display_name || me.username;
  const hour = nowHour();
  const greeting =
    hour < 11 ? "Guten Morgen" : hour < 18 ? "Hallo" : "Guten Abend";
  const soon = data.upcoming.filter((u) => daysUntil(u.date) <= 14).length;
  const spaceName = space ? spaces.find((s) => s.id === space)?.name : null;

  return (
    <>
      <PageHeader
        title={`${greeting}, ${name}`}
        subtitle={
          soon === 0
            ? "In den nächsten zwei Wochen steht nichts an."
            : soon === 1
              ? "In den nächsten zwei Wochen steht eine Frist an."
              : `In den nächsten zwei Wochen stehen ${soon} Fristen an.`
        }
        actions={
          <Popover
            align="right"
            button={(_, t) => (
              <button
                type="button"
                onClick={t}
                className="flex items-center gap-2 rounded-lg border border-line px-3 py-2 text-sm text-muted hover:text-fg"
              >
                <SlidersHorizontal className="size-4" /> Anpassen
              </button>
            )}
          >
            {() => (
              <div>
                <p className="px-2 pb-1 text-xs font-semibold text-muted">
                  Was die Übersicht zeigt
                </p>
                {SECTIONS.map((c) => (
                  <label
                    key={c.key}
                    className="flex cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-sm hover:bg-surface-2"
                  >
                    <input
                      type="checkbox"
                      checked={show(c.key)}
                      onChange={() => toggle(c.key)}
                    />
                    {c.label}
                  </label>
                ))}
              </div>
            )}
          </Popover>
        }
      />

      {show("kpis") && (
        <div className="mb-6 grid grid-cols-2 gap-3 lg:grid-cols-4">
          <Stat
            icon={<Wallet className="size-4" />}
            label="Fixkosten pro Monat"
            value={fmtMoney(data.costs.monthly_cents)}
            hint={`${fmtMoney(data.costs.yearly_cents)} im Jahr`}
          />
          <Stat
            icon={<Handshake className="size-4" />}
            label="Laufende Verträge"
            value={String(data.contracts_active)}
            to="/contracts"
          />
          <Stat
            icon={<CalendarClock className="size-4" />}
            label="Fristen (120 Tage)"
            value={String(data.upcoming.length)}
            to="/deadlines"
            tone={soon > 0 ? "warn" : undefined}
          />
          <Stat
            icon={<FileText className="size-4" />}
            label="Dokumente"
            value={String(data.documents.total)}
            to="/documents"
            hint={
              data.documents.processing
                ? `${data.documents.processing} in Bearbeitung`
                : data.documents.failed
                  ? `${data.documents.failed} mit Fehler`
                  : spaceName
                    ? `in „${spaceName}“`
                    : undefined
            }
          />
        </div>
      )}

      {show("todo") && <Todo />}
      {show("stats") && (
        <StatsCard
          space={space}
          revision={revision}
          spaceName={spaceName ?? null}
        />
      )}
      {show("paper") && <PaperCard space={space} revision={revision} />}
      {show("notices") && <Notices />}
      {show("views") && <ViewCards />}

      {(show("next") || show("costs")) && (
        <div className="grid grid-cols-1 gap-6 lg:grid-cols-5">
          {show("next") && (
            <Card className={show("costs") ? "lg:col-span-3" : "lg:col-span-5"}>
              <CardHeader
                title="Als Nächstes"
                actions={
                  <Link
                    to="/deadlines"
                    className="text-sm text-muted hover:text-fg"
                  >
                    Alle Fristen
                  </Link>
                }
              />
              {data.upcoming.length === 0 ? (
                <Empty
                  icon={<CalendarClock className="size-5" />}
                  title="Keine Fristen in Sicht"
                  text="Lege Verträge mit Laufzeit an oder trage eigene Fristen ein – z. B. Garantie, TÜV oder eine offene Rechnung."
                />
              ) : (
                <ul className="divide-y divide-line">
                  {data.upcoming.slice(0, 8).map((u) => {
                    const d = daysUntil(u.date);
                    return (
                      <li key={u.kind + u.id} className="flex items-center">
                        {u.kind === "deadline" && (
                          <button
                            type="button"
                            title="Erledigt"
                            aria-label="Als erledigt abhaken"
                            onClick={() => markDone(u.id)}
                            className="ml-3 flex size-6 shrink-0 items-center justify-center rounded-full border border-line text-transparent hover:border-ok hover:text-ok"
                          >
                            <Check className="size-3.5" />
                          </button>
                        )}
                        <Link
                          to={
                            u.kind === "contract"
                              ? `/contracts/${u.id}`
                              : `/deadlines/${u.id}`
                          }
                          className={cx("flex min-w-0 flex-1 items-center gap-4 py-3 pr-5 hover:bg-surface-2/50", u.kind === "deadline" ? "pl-3" : "pl-5")}
                        >
                          <DateTile date={u.date} urgent={d <= 7} />
                          <div className="min-w-0 flex-1">
                            <div className="truncate font-medium">
                              {u.title}
                            </div>
                            {u.detail && (
                              <div className="truncate text-sm text-muted">
                                {u.detail}
                              </div>
                            )}
                          </div>
                          <Badge
                            tone={d < 0 ? "bad" : d <= 7 ? "warn" : "neutral"}
                          >
                            {relDays(u.date)}
                          </Badge>
                        </Link>
                      </li>
                    );
                  })}
                </ul>
              )}
            </Card>
          )}

          {show("costs") && (
            <Card className={show("next") ? "lg:col-span-2" : "lg:col-span-5"}>
              <CardHeader
                title="Wofür das Geld geht"
                subtitle="Laufende Verträge, pro Monat"
              />
              {data.costs.categories.length === 0 ? (
                <Empty
                  icon={<Wallet className="size-5" />}
                  title="Noch keine Kosten"
                  text="Trage bei Verträgen den Betrag ein, dann siehst du hier, wohin dein Geld fließt."
                  action={
                    <Link
                      to="/contracts/new"
                      className="text-sm font-medium text-accent"
                    >
                      Vertrag anlegen
                    </Link>
                  }
                />
              ) : (
                <div className="space-y-3.5 px-5 py-4">
                  {data.costs.categories.map((c) => (
                    <div key={c.category}>
                      <div className="mb-1 flex justify-between text-sm">
                        <span>{CATEGORIES[c.category] ?? c.category}</span>
                        <span className="tabular-nums text-muted">
                          {fmtMoney(c.monthly_cents)}
                        </span>
                      </div>
                      <div className="h-1.5 overflow-hidden rounded-full bg-surface-2">
                        <div
                          className="h-full rounded-full bg-accent"
                          style={{
                            width: `${(c.monthly_cents / Math.max(1, data.costs.monthly_cents)) * 100}%`,
                          }}
                        />
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </Card>
          )}
        </div>
      )}

      {show("recent") && (
        <div className="mt-8">
          <div className="mb-3 flex items-center justify-between">
            <h2 className="font-semibold">Zuletzt hinzugefügt</h2>
            <Link
              to="/documents"
              className="flex items-center gap-1 text-sm text-muted hover:text-fg"
            >
              Alle Dokumente <ArrowRight className="size-3.5" />
            </Link>
          </div>
          {data.recent.length === 0 ? (
            <Card>
              <Empty
                icon={<FileText className="size-5" />}
                title="Noch keine Dokumente"
                text="Zieh Dateien ins Fenster, lade sie über „Hochladen“ hoch oder scanne mit dem Handy. Aus Paperless kannst du alles unter Einstellungen → Import übernehmen."
              />
            </Card>
          ) : (
            <div className="grid grid-cols-2 gap-3 sm:grid-cols-4 lg:grid-cols-8">
              {data.recent.map((d) => (
                <Link key={d.id} to={`/documents/${d.id}`} className="group">
                  <DocThumb
                    id={d.id}
                    hasThumb={d.has_thumb}
                    mime={d.mime}
                    className="aspect-[3/4]"
                  />
                  <div className="mt-1.5 truncate text-xs font-medium group-hover:text-accent">
                    {d.title}
                  </div>
                  <div className="text-[11px] text-muted">
                    {fmtDate(d.doc_date)}
                  </div>
                </Link>
              ))}
            </div>
          )}
        </div>
      )}
      {data.documents.failed > 0 && (
        <Link
          to="/documents?status=failed"
          className="mt-6 flex items-center gap-2 rounded-lg border border-warn/30 bg-warn/10 px-4 py-3 text-sm text-warn"
        >
          <AlertTriangle className="size-4" /> {data.documents.failed}{" "}
          Dokument(e) konnten nicht verarbeitet werden – ansehen
        </Link>
      )}
      {data.documents.processing > 0 && (
        <p className="mt-4 flex items-center gap-2 text-sm text-muted">
          <Loader2 className="size-4 animate-spin" />{" "}
          {data.documents.processing} Dokument(e) werden gerade gelesen …
        </p>
      )}
    </>
  );
}

function Stat({
  icon,
  label,
  value,
  hint,
  to,
  tone,
}: {
  icon: React.ReactNode;
  label: string;
  value: string;
  hint?: string;
  to?: string;
  tone?: "warn";
}) {
  const body = (
    <Card
      className={cx(
        "h-full px-4 py-3.5 transition-colors",
        to && "hover:border-muted/40",
      )}
    >
      <div className="flex items-center gap-2 text-xs text-muted">
        {icon}
        {label}
      </div>
      <div
        className={cx(
          "mt-1.5 text-2xl font-semibold tabular-nums",
          tone === "warn" && "text-warn",
        )}
      >
        {value}
      </div>
      {hint && <div className="mt-0.5 truncate text-xs text-muted">{hint}</div>}
    </Card>
  );
  return to ? <Link to={to}>{body}</Link> : body;
}

export function DateTile({ date, urgent }: { date: string; urgent?: boolean }) {
  const d = new Date(date + "T00:00:00");
  return (
    <div
      className={cx(
        "grid w-12 shrink-0 place-items-center rounded-lg border py-1 text-center",
        urgent ? "border-warn/40 bg-warn/10" : "border-line bg-surface-2",
      )}
    >
      <div
        className={cx(
          "text-[10px] font-semibold uppercase",
          urgent ? "text-warn" : "text-muted",
        )}
      >
        {d.toLocaleDateString("de-DE", { month: "short" }).replace(".", "")}
      </div>
      <div className="text-lg font-semibold leading-none tabular-nums">
        {d.getDate()}
      </div>
    </div>
  );
}

const NOTICE_ICON = {
  missing: <FileQuestion className="size-4 text-warn" />,
  price: <TrendingUp className="size-4 text-bad" />,
  similar: <CopyIcon className="size-4 text-accent" />,
  contract_price: <TrendingUp className="size-4 text-warn" />,
};

/** Hinweise: fehlende Dokumente, Preiserhöhungen, doppelte Scans */
function Notices() {
  const { space, revision, spaces } = useApp();
  const toast = useToast();
  const [items, setItems] = useState<Notice[]>([]);
  useEffect(() => {
    api<{ notices: Notice[] }>("/notices" + (space ? `?space=${space}` : ""))
      .then((r) => setItems(r.notices))
      .catch(() => setItems([]));
  }, [space, revision]);
  if (items.length === 0) return null;
  const dismiss = async (n: Notice) => {
    try {
      await api("/notices/dismiss", {
        body: { key: n.key, space_id: n.space_id },
      });
      setItems((list) => list.filter((x) => x.key !== n.key));
    } catch (e) {
      toast.error(e);
    }
  };
  return (
    <Card className="mb-6">
      <CardHeader
        title="Hinweise"
        subtitle="Von NexoraVault bemerkt – abschaltbar unter Einstellungen → Funktionen"
      />
      <ul className="divide-y divide-line">
        {items.slice(0, 6).map((n) => {
          const canEdit =
            spaces.find((s) => s.id === n.space_id)?.role !== "viewer";
          return (
            <li key={n.key} className="flex items-start gap-3 px-5 py-3">
              <span className="mt-0.5">{NOTICE_ICON[n.kind]}</span>
              <Link
                to={`/documents/${n.document_id}`}
                className="min-w-0 flex-1 hover:text-accent"
              >
                <span className="block text-sm font-medium">{n.title}</span>
                <span className="block text-xs text-muted">{n.detail}</span>
              </Link>
              {canEdit && (
                <button
                  onClick={() => dismiss(n)}
                  title={
                    n.kind === "similar"
                      ? "Kein Duplikat – ausblenden"
                      : "Ausblenden"
                  }
                  className="rounded p-1 text-muted hover:bg-surface-2 hover:text-fg"
                >
                  <X className="size-4" />
                </button>
              )}
            </li>
          );
        })}
      </ul>
      {items.length > 6 && (
        <p className="border-t border-line px-5 py-2 text-xs text-muted">
          … und {items.length - 6} weitere
        </p>
      )}
    </Card>
  );
}

/** Gespeicherte Ansichten mit den neuesten Dokumenten (wie die Dashboard-Ansichten in Paperless) */
function ViewCards() {
  const views = useViews().filter((v) => v.on_overview);
  if (!views.length) return null;
  return (
    <div
      className={cx(
        "mb-6 grid grid-cols-1 gap-6",
        views.length > 1 && "lg:grid-cols-2",
      )}
    >
      {views.map((v) => (
        <ViewCard key={v.id} view={v} />
      ))}
    </div>
  );
}

function ViewCard({ view }: { view: SavedView }) {
  const { space, revision } = useApp();
  const [data, setData] = useState<{ total: number; items: DocRow[] } | null>(
    null,
  );
  useEffect(() => {
    const p = new URLSearchParams(view.query);
    if (space) p.set("space", space);
    p.set("per_page", "5");
    api<{ total: number; items: DocRow[] }>("/documents?" + p.toString())
      .then(setData)
      .catch(() => setData({ total: 0, items: [] }));
  }, [view.query, space, revision]);
  const link = `/documents?${view.query}${view.query ? "&" : ""}view=${view.id}`;
  return (
    <Card>
      <CardHeader
        title={view.name}
        subtitle={
          data
            ? `${data.total} ${data.total === 1 ? "Dokument" : "Dokumente"}`
            : undefined
        }
        actions={
          <Link
            to={link}
            className="flex items-center gap-1 text-sm text-muted hover:text-fg"
          >
            Alle <ArrowRight className="size-3.5" />
          </Link>
        }
      />
      {!data ? (
        <div className="h-24" />
      ) : data.items.length === 0 ? (
        <p className="px-5 py-6 text-sm text-muted">Nichts – alles erledigt.</p>
      ) : (
        <ul className="divide-y divide-line">
          {data.items.map((d) => (
            <li key={d.id}>
              <Link
                to={`/documents/${d.id}`}
                className="flex items-center gap-3 px-5 py-2.5 hover:bg-surface-2/50"
              >
                <DocThumb
                  id={d.id}
                  hasThumb={d.has_thumb}
                  mime={d.mime}
                  className="h-10 w-8 shrink-0"
                />
                <div className="min-w-0 flex-1">
                  <div className="truncate text-sm font-medium">{d.title}</div>
                  <div className="truncate text-xs text-muted">
                    {[d.correspondent, d.doc_type]
                      .filter(Boolean)
                      .join(" · ") || d.original_name}
                  </div>
                </div>
                <span className="shrink-0 text-xs tabular-nums text-muted">
                  {fmtDate(d.doc_date)}
                </span>
              </Link>
            </li>
          ))}
        </ul>
      )}
    </Card>
  );
}

// ---------------------------------------------------------------- Statistik

function StatsCard({
  space,
  revision,
  spaceName,
}: {
  space: string | null;
  revision: number;
  spaceName: string | null;
}) {
  const [s, setS] = useState<Stats | null>(null);
  const docTypes = useDocTypes();
  const [compare, setCompare] = useState(() => {
    try {
      return localStorage.getItem("nv-stats-prev") !== "0";
    } catch {
      return true;
    }
  });
  const toggleCompare = () => {
    setCompare(!compare);
    try {
      localStorage.setItem("nv-stats-prev", compare ? "0" : "1");
    } catch {
      /* egal */
    }
  };
  useEffect(() => {
    api<Stats>("/stats" + (space ? `?space=${space}` : ""))
      .then(setS)
      .catch(() => setS(null));
  }, [space, revision]);
  if (!s || s.total === 0) return null;
  const pct = (n: number) =>
    `${Math.round((n / Math.max(1, s.total)) * 100)} %`;
  const hasPrev = s.months.some((m) => m.prev > 0);
  const showPrev = compare && hasPrev;
  const maxMonth = Math.max(1, ...s.months.map((m) => Math.max(m.count, showPrev ? m.prev : 0)));
  const thisYear = String(new Date().getFullYear());
  const delta = s.ytd.prev > 0 ? Math.round(((s.ytd.count - s.ytd.prev) / s.ytd.prev) * 100) : null;
  const maxYear = Math.max(1, ...s.years.map((y) => y.count));
  const monthName = (m: string) =>
    new Date(m + "-01T12:00:00")
      .toLocaleDateString("de-DE", { month: "short" })
      .replace(".", "");
  return (
    <Card className="mb-6">
      <CardHeader
        title="Statistik"
        subtitle={spaceName ? `Bereich „${spaceName}“` : "Alle deine Bereiche"}
      />
      <div className="grid grid-cols-2 gap-px bg-line sm:grid-cols-4">
        <Mini
          label="Dokumente"
          value={fmtCount(s.total)}
          hint={s.this_month ? `+${s.this_month} diesen Monat` : undefined}
        />
        <Mini
          label="Speicher"
          value={fmtSize(s.size)}
          hint={`Ø ${fmtSize(Math.round(s.size / Math.max(1, s.total)))} je Dokument`}
        />
        <Mini
          label="Erkannte Zeichen"
          value={fmtCount(s.chars)}
          hint={`Ø ${fmtCount(Math.round(s.chars / Math.max(1, s.total)))} je Dokument`}
        />
        <Mini
          label="Ohne Text"
          value={String(s.no_text)}
          tone={s.no_text > 0 ? "warn" : undefined}
          hint={s.no_text > 0 ? "ansehen" : "alles lesbar"}
          to={s.no_text > 0 ? "/documents?sort=chars&dir=asc" : undefined}
        />
      </div>
      <div className="grid gap-6 border-t border-line px-5 py-4 md:grid-cols-3">
        <Bars
          title="Dateitypen"
          rows={s.kinds.map((k) => ({
            label: k.kind,
            count: k.count,
            extra: fmtSize(k.size),
          }))}
          total={s.total}
        />
        <Bars
          title="Häufigste Absender"
          rows={s.senders.map((x) => ({ label: x.name, count: x.count }))}
          total={s.total}
          empty="Noch keine Absender zugeordnet"
        />
        {docTypes && (
          <Bars
            title="Dokumentarten"
            rows={s.types.map((x) => ({ label: x.name, count: x.count }))}
            total={s.total}
            empty="Noch keine Arten zugeordnet"
          />
        )}
      </div>
      <div className="grid gap-6 border-t border-line px-5 py-4 md:grid-cols-3">
        <div className="min-w-0 md:col-span-2">
          <div className="mb-2 flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1">
            <span className="text-xs font-semibold text-muted">Neu pro Monat</span>
            <span className="text-xs text-muted">
              {thisYear} bis heute: <b className="font-medium text-fg tabular-nums">{s.ytd.count}</b>
              {s.ytd.prev > 0 && (
                <>
                  {" "}· Vorjahr bis heute: <span className="tabular-nums">{s.ytd.prev}</span>
                  {delta !== null && (
                    <span className="ml-1 font-medium text-fg">
                      ({delta > 0 ? "+" : ""}
                      {delta} %)
                    </span>
                  )}
                </>
              )}
              {hasPrev && (
                <button onClick={toggleCompare} className="ml-3 underline-offset-2 hover:text-fg hover:underline">
                  {compare ? "Vorjahr ausblenden" : "Mit Vorjahr vergleichen"}
                </button>
              )}
            </span>
          </div>
          <div className="flex h-24 items-end gap-0.5 sm:gap-1.5">
            {s.months.map((m) => (
              <div
                key={m.month}
                className="flex min-w-0 flex-1 flex-col items-center gap-1"
                title={showPrev ? `${m.count} Dokument(e) · Vorjahr: ${m.prev}` : `${m.count} Dokument(e)`}
              >
                <span className="text-[10px] tabular-nums text-muted">
                  {m.count || ""}
                </span>
                <div className="flex w-full items-end gap-px">
                  {showPrev && (
                    <div
                      className="w-1/3 rounded-t bg-muted/35"
                      style={{ height: `${Math.max(m.prev ? 3 : 1, (m.prev / maxMonth) * 64)}px`, opacity: m.prev ? 1 : 0.3 }}
                    />
                  )}
                  <div
                    className="flex-1 rounded-t bg-accent/80"
                    style={{
                      height: `${Math.max(m.count ? 4 : 1, (m.count / maxMonth) * 64)}px`,
                      opacity: m.count ? 1 : 0.25,
                    }}
                  />
                </div>
                <span className="text-[10px] text-muted">
                  {monthName(m.month)}
                </span>
              </div>
            ))}
          </div>
          {showPrev && (
            <div className="mt-2 flex gap-4 text-xs text-muted">
              <span className="flex items-center gap-1.5"><span className="size-2 rounded-full bg-accent" /> letzte 12 Monate</span>
              <span className="flex items-center gap-1.5"><span className="size-2 rounded-full bg-muted/50" /> ein Jahr davor</span>
            </div>
          )}
          {s.years.length > 1 && (
            <div className="mt-4">
              <div className="mb-1.5 text-xs font-semibold text-muted">Je Jahr</div>
              <div className="space-y-1">
                {s.years.map((y) => (
                  <div key={y.year} className="flex items-center gap-2 text-xs">
                    <span className={cx("w-10 tabular-nums", y.year === thisYear ? "font-medium text-fg" : "text-muted")}>{y.year}</span>
                    <div className="h-2 flex-1 overflow-hidden rounded-full bg-surface-2">
                      <div className={cx("h-full rounded-full", y.year === thisYear ? "bg-accent" : "bg-accent/45")} style={{ width: `${(y.count / maxYear) * 100}%` }} />
                    </div>
                    <span className="w-12 text-right tabular-nums text-muted">{y.count}</span>
                  </div>
                ))}
              </div>
            </div>
          )}
        </div>
        <div className="space-y-2 text-sm">
          <div className="text-xs font-semibold text-muted">Zuordnung</div>
          <Progress
            label="mit Absender"
            value={s.with_sender}
            total={s.total}
            pct={pct(s.with_sender)}
            missing={{ to: "/documents?correspondent=none", label: "ohne Absender" }}
          />
          {docTypes && (
            <Progress
              label="mit Dokumentart"
              value={s.with_type}
              total={s.total}
              pct={pct(s.with_type)}
              missing={{ to: "/documents?doc_type=none", label: "ohne Art" }}
            />
          )}
          {s.total > 0 && (s.with_sender < s.total || (docTypes && s.with_type < s.total)) && (
            <p className="text-xs text-muted">
              Fehlt etwas, dort alle markieren und „Erneut lesen“ – oder Absender/Art einmal von Hand setzen, NexoraVault lernt daraus.
            </p>
          )}
          {(s.pending > 0 || s.failed > 0) && (
            <p className="pt-1 text-xs text-muted">
              {s.pending > 0 && `${s.pending} werden gerade gelesen`}
              {s.pending > 0 && s.failed > 0 && " · "}
              {s.failed > 0 && (
                <Link
                  to="/documents?status=failed"
                  className="text-bad hover:underline"
                >
                  {s.failed} mit Fehler
                </Link>
              )}
            </p>
          )}
        </div>
      </div>
    </Card>
  );
}

function Mini({
  label,
  value,
  hint,
  tone,
  to,
}: {
  label: string;
  value: string;
  hint?: string;
  tone?: "warn";
  to?: string;
}) {
  const body = (
    <div
      className={cx(
        "h-full bg-surface px-5 py-3.5",
        to && "hover:bg-surface-2/50",
      )}
    >
      <div className="text-xs text-muted">{label}</div>
      <div
        className={cx(
          "mt-0.5 text-xl font-semibold tabular-nums",
          tone === "warn" && "text-warn",
        )}
      >
        {value}
      </div>
      {hint && (
        <div className={cx("text-xs", to ? "text-accent" : "text-muted")}>
          {hint}
        </div>
      )}
    </div>
  );
  return to ? <Link to={to}>{body}</Link> : body;
}

function Bars({
  title,
  rows,
  total,
  empty,
}: {
  title: string;
  rows: { label: string; count: number; extra?: string }[];
  total: number;
  empty?: string;
}) {
  return (
    <div>
      <div className="mb-2 text-xs font-semibold text-muted">{title}</div>
      {rows.length === 0 ? (
        <p className="text-sm text-muted">{empty}</p>
      ) : (
        <div className="space-y-2">
          {rows.map((r) => (
            <div key={r.label}>
              <div className="mb-0.5 flex justify-between gap-2 text-sm">
                <span className="truncate">{r.label}</span>
                <span className="shrink-0 tabular-nums text-muted">
                  {r.count}
                  {r.extra && (
                    <span className="ml-1.5 text-xs">· {r.extra}</span>
                  )}
                </span>
              </div>
              <div className="h-1.5 overflow-hidden rounded-full bg-surface-2">
                <div
                  className="h-full rounded-full bg-accent"
                  style={{ width: `${(r.count / Math.max(1, total)) * 100}%` }}
                />
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

function Progress({
  label,
  value,
  total,
  pct,
  missing,
}: {
  label: string;
  value: number;
  total: number;
  pct: string;
  /** Link zu den Dokumenten, denen das noch fehlt */
  missing?: { to: string; label: string };
}) {
  const open = total - value;
  return (
    <div>
      <div className="mb-0.5 flex justify-between gap-2 text-sm">
        <span>{label}</span>
        <span className="tabular-nums text-muted">
          {missing && open > 0 ? (
            <Link to={missing.to} className="text-warn hover:underline" title="Diese Dokumente anzeigen">
              {open} {missing.label} →
            </Link>
          ) : (
            <>
              {value} von {total} · {pct}
            </>
          )}
        </span>
      </div>
      <div className="h-1.5 overflow-hidden rounded-full bg-surface-2">
        <div
          className="h-full rounded-full bg-ok"
          style={{ width: `${(value / Math.max(1, total)) * 100}%` }}
        />
      </div>
    </div>
  );
}
