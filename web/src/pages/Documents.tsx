import { useDocTypes } from "../features";
import { ShareDialog } from "../components/ShareDialog";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Link, useNavigate, useSearchParams } from "react-router";
import {
  ArrowDown,
  ArrowUp,
  CalendarRange,
  Check,
  ChevronDown,
  Columns3,
  Download,
  FileImage,
  FileText,
  FileWarning,
  FolderClosed,
  FolderTree,
  LayoutGrid,
  List,
  Loader2,
  RefreshCw,
  Save,
  Search,
  Tag,
  Trash2,
  Link2,
  User,
  X,
  Shapes,
  MoreHorizontal,
  SlidersHorizontal,
} from "lucide-react";
import {
  api,
  downloadPost,
  viewsChanged,
  type DocRow,
  type MetaItem,
  type SavedView,
  type SpaceMeta,
} from "../api";
import { useAllMeta, useApp, useViews } from "../app";
import SentHits from "../components/SentHits";
import FolderView from "../components/FolderView";
import { fileKind, fmtCount, fmtDate, fmtSize } from "../format";
import {
  Badge,
  Button,
  Card,
  confirmAction,
  cx,
  Empty,
  Field,
  Input,
  Loading,
  Modal,
  PageHeader,
  Select,
  TagChip,
  useToast,
} from "../ui";

interface ListResult {
  total: number;
  page: number;
  per_page: number;
  items: DocRow[];
}

export function DocThumb({
  id,
  hasThumb,
  mime,
  className,
}: {
  id: string;
  hasThumb: boolean;
  mime: string;
  className?: string;
}) {
  const [failed, setFailed] = useState(false);
  const isImage = mime.startsWith("image/") && !mime.includes("svg");
  const src = hasThumb
    ? `/api/documents/${id}/thumb`
    : isImage
      ? `/api/documents/${id}/file`
      : null;
  return (
    <div
      className={cx(
        "overflow-hidden rounded-lg border border-line bg-surface-2",
        className,
      )}
    >
      {src && !failed ? (
        <img
          src={src}
          alt=""
          loading="lazy"
          onError={() => setFailed(true)}
          className="size-full object-cover object-top"
        />
      ) : (
        <div className="grid size-full place-items-center text-muted">
          {mime.startsWith("image/") ? (
            <FileImage className="size-7" />
          ) : (
            <FileText className="size-7" />
          )}
        </div>
      )}
    </div>
  );
}

/** Treffer-Ausschnitt: [[wort]] → hervorgehoben, ohne HTML einzuschleusen. */
import { Snippet } from "../components/Snippet";
export { Snippet };

export function StatusBadge({ status }: { status: DocRow["status"] }) {
  if (status === "pending" || status === "processing")
    return (
      <Badge tone="accent">
        <Loader2 className="size-3 animate-spin" /> wird gelesen
      </Badge>
    );
  if (status === "failed")
    return (
      <Badge tone="bad">
        <FileWarning className="size-3" /> Fehler
      </Badge>
    );
  return null;
}

// ---------------------------------------------------------------- Filter-Bausteine

/** Aufklappbares Menü, schließt bei Klick daneben oder Escape */
export function Popover({
  button,
  children,
  align = "left",
  wide,
}: {
  button: (open: boolean, toggle: () => void) => ReactNode;
  children: (close: () => void) => ReactNode;
  align?: "left" | "right";
  wide?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const [shift, setShift] = useState(0);
  const [maxH, setMaxH] = useState<number | undefined>(undefined);
  // Am Handy steht der Knopf oft am linken Rand: Menü in den sichtbaren Bereich schieben
  useLayoutEffect(() => {
    if (!open || !panel.current) return setShift(0);
    const r = panel.current.getBoundingClientRect();
    // Unten nicht unter die Menüleiste (Handy) rutschen: dann im Menü scrollen
    const nav = window.innerWidth < 768 ? 80 : 16;
    setMaxH(Math.max(200, window.innerHeight - r.top - nav));
    const left = r.left - shift;
    const right = r.right - shift;
    const margin = 8;
    if (left < margin) setShift(margin - left);
    else if (right > window.innerWidth - margin) setShift(window.innerWidth - margin - right);
    else setShift(0);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);
  useEffect(() => {
    if (!open) return;
    const down = (e: MouseEvent) =>
      !ref.current?.contains(e.target as Node) && setOpen(false);
    const key = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("mousedown", down);
    document.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("mousedown", down);
      document.removeEventListener("keydown", key);
    };
  }, [open]);
  return (
    <div ref={ref} className="relative">
      {button(open, () => setOpen((o) => !o))}
      {open && (
        <div
          ref={panel}
          style={{ transform: shift ? `translateX(${shift}px)` : undefined, maxHeight: maxH, overflowY: maxH ? "auto" : undefined }}
          className={cx(
            "absolute top-full z-40 mt-1 rounded-xl border border-line bg-surface p-2 shadow-2xl",
            align === "right" ? "right-0" : "left-0",
            wide ? "w-80" : "w-64",
            "max-w-[calc(100vw-2rem)]",
          )}
        >
          {children(() => setOpen(false))}
        </div>
      )}
    </div>
  );
}

function FilterButton({
  icon,
  label,
  value,
  active,
  onClick,
  onClear,
}: {
  icon: ReactNode;
  label: string;
  value?: string;
  active: boolean;
  onClick: () => void;
  onClear?: () => void;
}) {
  return (
    <div
      className={cx(
        "flex items-center rounded-lg border text-sm transition-colors",
        active
          ? "border-accent/50 bg-accent/10 text-fg"
          : "border-line text-muted hover:border-muted/50 hover:text-fg",
      )}
    >
      <button
        type="button"
        onClick={onClick}
        className="flex items-center gap-1.5 py-1.5 pl-2.5 pr-2"
      >
        {icon}
        <span className="max-w-40 truncate">
          {active && value ? value : label}
        </span>
        {!active && <ChevronDown className="size-3.5" />}
      </button>
      {active && onClear && (
        <button
          type="button"
          onClick={onClear}
          className="py-1.5 pl-0.5 pr-2 text-muted hover:text-fg"
          aria-label={`${label} zurücksetzen`}
        >
          <X className="size-3.5" />
        </button>
      )}
    </div>
  );
}

interface Option {
  /** Anzeigename = Schlüssel (gleichnamige Einträge mehrerer Bereiche werden zusammengefasst) */
  name: string;
  ids: string[];
  count: number;
  color?: string | null;
}

/** Einträge aller Bereiche nach Name zusammenfassen */
function mergeOptions(metas: SpaceMeta[], kind: keyof SpaceMeta): Option[] {
  const map = new Map<string, Option>();
  for (const m of metas)
    for (const i of m[kind] as MetaItem[]) {
      const o = map.get(i.name) ?? {
        name: i.name,
        ids: [],
        count: 0,
        color: i.color,
      };
      o.ids.push(i.id);
      o.count += i.documents;
      map.set(i.name, o);
    }
  return [...map.values()].sort((a, b) => a.name.localeCompare(b.name, "de"));
}

function MultiFilter({
  icon,
  label,
  noneLabel,
  options,
  selected,
  none,
  onChange,
}: {
  icon: ReactNode;
  label: string;
  noneLabel: string;
  options: Option[];
  /** ausgewählte Namen */
  selected: string[];
  none: boolean;
  onChange: (names: string[], none: boolean) => void;
}) {
  const [q, setQ] = useState("");
  const shown = options.filter((o) =>
    o.name.toLowerCase().includes(q.toLowerCase()),
  );
  const active = selected.length > 0 || none;
  const value = none
    ? noneLabel
    : selected.length === 1
      ? selected[0]
      : `${label} (${selected.length})`;
  const toggle = (name: string) =>
    onChange(
      selected.includes(name)
        ? selected.filter((n) => n !== name)
        : [...selected, name],
      false,
    );
  return (
    <Popover
      button={(_, toggleOpen) => (
        <FilterButton
          icon={icon}
          label={label}
          value={value}
          active={active}
          onClick={toggleOpen}
          onClear={() => onChange([], false)}
        />
      )}
    >
      {() => (
        <div>
          {options.length > 7 && (
            <Input
              autoFocus
              value={q}
              onChange={(e) => setQ(e.target.value)}
              placeholder="Suchen …"
              className="mb-2 h-8 text-sm"
            />
          )}
          <div className="max-h-72 overflow-y-auto">
            <button
              type="button"
              onClick={() => onChange([], !none)}
              className="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm text-muted hover:bg-surface-2"
            >
              <span
                className={cx(
                  "grid size-4 place-items-center rounded border",
                  none
                    ? "border-accent bg-accent text-on-accent"
                    : "border-line",
                )}
              >
                {none && <Check className="size-3" />}
              </span>
              <span className="italic">{noneLabel}</span>
            </button>
            {shown.map((o) => {
              const on = selected.includes(o.name);
              return (
                <button
                  key={o.name}
                  type="button"
                  onClick={() => toggle(o.name)}
                  className="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm hover:bg-surface-2"
                >
                  <span
                    className={cx(
                      "grid size-4 shrink-0 place-items-center rounded border",
                      on
                        ? "border-accent bg-accent text-on-accent"
                        : "border-line",
                    )}
                  >
                    {on && <Check className="size-3" />}
                  </span>
                  {o.color ? (
                    <TagChip name={o.name} color={o.color} />
                  ) : (
                    <span className="min-w-0 flex-1 truncate">{o.name}</span>
                  )}
                  <span className="ml-auto text-xs tabular-nums text-muted">
                    {o.count}
                  </span>
                </button>
              );
            })}
            {options.length === 0 && (
              <p className="px-2 py-2 text-sm text-muted">
                Noch keine angelegt
              </p>
            )}
          </div>
        </div>
      )}
    </Popover>
  );
}

function iso(d: Date) {
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

function DateFilter({
  from,
  to,
  onChange,
}: {
  from: string;
  to: string;
  onChange: (from: string, to: string) => void;
}) {
  const y = new Date().getFullYear();
  const presets: [string, string, string][] = [
    ["Dieses Jahr", `${y}-01-01`, `${y}-12-31`],
    ["Letztes Jahr", `${y - 1}-01-01`, `${y - 1}-12-31`],
    ["Letzte 30 Tage", iso(new Date(Date.now() - 30 * 86400000)), ""],
    ["Letzte 12 Monate", iso(new Date(Date.now() - 365 * 86400000)), ""],
  ];
  const active = !!(from || to);
  const value =
    from &&
    to &&
    from.slice(0, 4) === to.slice(0, 4) &&
    from.endsWith("-01-01") &&
    to.endsWith("-12-31")
      ? from.slice(0, 4)
      : `${from ? fmtDate(from) : "…"} – ${to ? fmtDate(to) : "…"}`;
  return (
    <Popover
      button={(_, t) => (
        <FilterButton
          icon={<CalendarRange className="size-4" />}
          label="Datum"
          value={value}
          active={active}
          onClick={t}
          onClear={() => onChange("", "")}
        />
      )}
    >
      {(close) => (
        <div className="space-y-2 p-1">
          <div className="grid grid-cols-2 gap-1">
            {presets.map(([l, f, t]) => (
              <button
                key={l}
                type="button"
                onClick={() => {
                  onChange(f, t);
                  close();
                }}
                className="rounded-md border border-line px-2 py-1.5 text-xs hover:bg-surface-2"
              >
                {l}
              </button>
            ))}
          </div>
          <Field label="Von">
            <Input
              type="date"
              value={from}
              onChange={(e) => onChange(e.target.value, to)}
            />
          </Field>
          <Field label="Bis">
            <Input
              type="date"
              value={to}
              onChange={(e) => onChange(from, e.target.value)}
            />
          </Field>
          <p className="text-xs text-muted">
            Dokumentdatum (oder Datum des Hinzufügens, wenn keins erkannt wurde)
          </p>
        </div>
      )}
    </Popover>
  );
}

// ---------------------------------------------------------------- Spalten

const COLUMNS = [
  { key: "correspondent", label: "Absender", sort: "correspondent" },
  { key: "doc_type", label: "Art", sort: "doc_type" },
  { key: "tags", label: "Tags", sort: "" },
  { key: "storage_path", label: "Speicherpfad", sort: "storage_path" },
  { key: "doc_date", label: "Datum", sort: "date" },
  { key: "added_at", label: "Hinzugefügt", sort: "added" },
  { key: "space", label: "Bereich", sort: "" },
  { key: "file_type", label: "Dateityp", sort: "mime" },
  { key: "chars", label: "Zeichen", sort: "chars" },
  { key: "size", label: "Größe", sort: "size" },
  { key: "notes", label: "Notiz", sort: "" },
] as const;
type ColKey = (typeof COLUMNS)[number]["key"];
const DEFAULT_COLS: ColKey[] = [
  "correspondent",
  "doc_type",
  "tags",
  "doc_date",
  "file_type",
  "chars",
];

/** Gespeicherte Spalten; neue Spalten (Dateityp, Zeichen) einmalig dazunehmen */
function storedCols(): ColKey[] {
  const cols = stored<ColKey[]>("nv-cols", DEFAULT_COLS).filter((c) =>
    COLUMNS.some((x) => x.key === c),
  );
  if (!stored("nv-cols-v2", false)) {
    store("nv-cols-v2", true);
    const merged = [
      ...cols,
      ...(["file_type", "chars"] as ColKey[]).filter((c) => !cols.includes(c)),
    ];
    store("nv-cols", merged);
    return merged;
  }
  return cols;
}

function stored<T>(key: string, fallback: T): T {
  try {
    const v = localStorage.getItem(key);
    return v ? (JSON.parse(v) as T) : fallback;
  } catch {
    return fallback;
  }
}
function store(key: string, v: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify(v));
  } catch {
    /* egal */
  }
}

// ---------------------------------------------------------------- Seite

/** Parameter, die zur Filterung gehören (und in Ansichten gespeichert werden) */
const FILTER_KEYS = [
  "q",
  "tag",
  "correspondent",
  "doc_type",
  "storage_path",
  "from",
  "to",
  "status",
  "sort",
  "dir",
  "more_like",
] as const;

export default function Documents() {
  const { space, spaces, revision, bump, reloadSpaces } = useApp();
  const docTypes = useDocTypes();
  const [params, setParams] = useSearchParams();
  const nav = useNavigate();
  const [query, setQuery] = useState(params.get("q") ?? "");
  const [data, setData] = useState<ListResult | null>(null);
  const [loadingMore, setLoadingMore] = useState(false);
  const [view, setView] = useState<"grid" | "list">(() =>
    stored("nv-view2", "list"),
  );
  const [allCols, setCols] = useState<ColKey[]>(storedCols);
  // Dokumentarten ausgeschaltet → Spalte „Art“ gar nicht zeigen
  const cols = docTypes ? allCols : allCols.filter((c) => c !== "doc_type");
  const columns = COLUMNS.filter((c) => docTypes || c.key !== "doc_type");
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [saving, setSaving] = useState<null | "new" | SavedView>(null);
  const toast = useToast();
  const { metas, reload: reloadMeta } = useAllMeta();
  const views = useViews();
  const currentView = views.find((v) => v.id === params.get("view"));

  // Filter wirken im gewählten Bereich oder über alle Bereiche (gleiche Namen zusammengefasst)
  const scopeMetas = useMemo(
    () =>
      (space
        ? [metas.get(space)].filter(Boolean)
        : [...metas.values()]) as SpaceMeta[],
    [metas, space],
  );
  const allMetas = useMemo(() => [...metas.values()], [metas]);
  const options = useMemo(
    () => ({
      tags: mergeOptions(scopeMetas, "tags"),
      correspondents: mergeOptions(scopeMetas, "correspondents"),
      types: mergeOptions(scopeMetas, "types"),
      paths: mergeOptions(scopeMetas, "paths"),
    }),
    [scopeMetas],
  );
  const tagMap = useMemo(
    () => new Map(allMetas.flatMap((m) => m.tags).map((t) => [t.id, t])),
    [allMetas],
  );
  const nameOf = useMemo(() => {
    const m = new Map<string, string>();
    allMetas.forEach((x) =>
      [...x.tags, ...x.correspondents, ...x.types, ...x.paths].forEach((i) =>
        m.set(i.id, i.name),
      ),
    );
    return m;
  }, [allMetas]);

  const filters = Object.fromEntries(
    FILTER_KEYS.map((k) => [k, params.get(k) ?? ""]),
  ) as Record<(typeof FILTER_KEYS)[number], string>;
  const key = JSON.stringify([filters, space, revision]);

  const buildQs = (page: number) => {
    const qs = new URLSearchParams();
    if (space) qs.set("space", space);
    Object.entries(filters).forEach(([k, v]) => v && qs.set(k, v));
    qs.set("page", String(page));
    qs.set("per_page", "50");
    return qs.toString();
  };

  useEffect(() => {
    let live = true;
    api<ListResult>("/documents?" + buildQs(1))
      .then((d) => live && setData(d))
      .catch(toast.error);
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);
  // Auswahl gilt für die aktuelle Liste
  useEffect(() => setSelected(new Set()), [JSON.stringify([filters, space])]); // eslint-disable-line react-hooks/exhaustive-deps

  const processing = data?.items.some(
    (d) => d.status === "pending" || d.status === "processing",
  );
  useEffect(() => {
    if (!processing) return;
    const t = setInterval(() => {
      api<ListResult>("/documents?" + buildQs(1))
        .then((fresh) =>
          setData((old) =>
            old && old.items.length > fresh.items.length
              ? {
                  ...fresh,
                  items: [
                    ...fresh.items,
                    ...old.items.slice(fresh.items.length),
                  ],
                }
              : fresh,
          ),
        )
        .catch(() => {});
    }, 3000);
    return () => clearInterval(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [processing, key]);

  const first = useRef(true);
  useEffect(() => {
    if (first.current) {
      first.current = false;
      return;
    }
    const t = setTimeout(() => setFilters({ q: query.trim() }), 300);
    return () => clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [query]);
  // Ansicht gewechselt → Suchfeld nachziehen
  // Ansicht gewechselt oder Suche oben benutzt → Suchfeld nachziehen
  useEffect(
    () => setQuery(params.get("q") ?? ""),
    [params.get("view"), params.get("q")],
  ); // eslint-disable-line react-hooks/exhaustive-deps

  const setFilters = (changes: Record<string, string>) => {
    const p = new URLSearchParams(params);
    Object.entries(changes).forEach(([k, v]) =>
      v ? p.set(k, v) : p.delete(k),
    );
    setParams(p, { replace: true });
  };

  // IDs ⇄ Namen (für die Auswahl in den Filtern)
  const idsToNames = (v: string) => [
    ...new Set(
      v
        .split(/[,;]/)
        .filter((x) => x && x !== "none")
        .map((id) => nameOf.get(id))
        .filter(Boolean) as string[],
    ),
  ];
  const namesToIds = (opts: Option[], names: string[]) =>
    opts.filter((o) => names.includes(o.name)).flatMap((o) => o.ids);
  const setMulti =
    (k: "correspondent" | "doc_type" | "storage_path", opts: Option[]) =>
    (names: string[], none: boolean) =>
      setFilters({ [k]: none ? "none" : namesToIds(opts, names).join(",") });
  const setTags = (names: string[], none: boolean) =>
    setFilters({
      tag: none
        ? "none"
        : names
            .map(
              (n) =>
                options.tags.find((o) => o.name === n)?.ids.join(",") ?? "",
            )
            .filter(Boolean)
            .join(";"),
    });

  const more = async () => {
    if (!data) return;
    setLoadingMore(true);
    try {
      const next = await api<ListResult>(
        "/documents?" + buildQs(data.page + 1),
      );
      setData({ ...next, items: [...data.items, ...next.items] });
    } catch (e) {
      toast.error(e);
    } finally {
      setLoadingMore(false);
    }
  };

  const switchView = (v: "grid" | "list") => {
    setView(v);
    store("nv-view2", v);
  };
  const toggleCol = (c: ColKey) => {
    const next = allCols.includes(c)
      ? allCols.filter((x) => x !== c)
      : COLUMNS.map((x) => x.key).filter((k) => k === c || allCols.includes(k));
    setCols(next);
    store("nv-cols", next);
  };
  const sortBy = (s: string) => {
    if (!s) return;
    const cur = filters.sort || (filters.q ? "" : "added");
    if (cur === s)
      setFilters({
        dir:
          filters.dir === "asc"
            ? "desc"
            : filters.dir === "desc"
              ? "asc"
              : ["title", "correspondent", "doc_type", "storage_path"].includes(
                    s,
                  )
                ? "desc"
                : "asc",
      });
    else setFilters({ sort: s, dir: "" });
  };

  const [showFilters, setShowFilters] = useState(false);
  const activeFilters = !!(
    filters.tag ||
    filters.correspondent ||
    filters.doc_type ||
    filters.storage_path ||
    filters.from ||
    filters.to ||
    filters.status
  );
  const items = data?.items ?? [];
  const byId = new Map(items.map((d) => [d.id, d]));
  const toggleSel = (id: string) =>
    setSelected((s) => {
      const n = new Set(s);
      if (n.has(id)) n.delete(id);
      else n.add(id);
      return n;
    });
  const allSelected =
    items.length > 0 && items.every((d) => selected.has(d.id));
  const selectAll = () =>
    setSelected(allSelected ? new Set() : new Set(items.map((d) => d.id)));

  const viewQuery = () => {
    const p = new URLSearchParams();
    FILTER_KEYS.forEach((k) => filters[k] && p.set(k, filters[k]));
    return p.toString();
  };

  // Liste oder Ordner (zuletzt gewählte Art merken)
  const folderMode = params.has("ordner");
  useEffect(() => {
    if (params.toString() === "" && stored<string>("nv-docmode", "list") === "ordner")
      setParams({ ordner: "" }, { replace: true });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const setMode = (m: "list" | "ordner") => {
    store("nv-docmode", m);
    const next = new URLSearchParams(params);
    if (m === "ordner") next.set("ordner", "");
    else next.delete("ordner");
    setParams(next);
  };
  const modeSwitch = (
    <div className="flex rounded-lg border border-line p-0.5 text-sm font-medium">
      {(
        [
          ["list", "Liste", <List key="l" className="size-4" />],
          ["ordner", "Ordner", <FolderClosed key="o" className="size-4" />],
        ] as const
      ).map(([m, label, icon]) => (
        <button
          key={m}
          onClick={() => setMode(m)}
          className={cx(
            "flex items-center gap-1.5 rounded-md px-3 py-1.5",
            (m === "ordner") === folderMode ? "bg-surface-2 text-fg" : "text-muted hover:text-fg",
          )}
        >
          {icon}
          {label}
        </button>
      ))}
    </div>
  );
  if (folderMode)
    return (
      <>
        <PageHeader title="Dokumente" subtitle="Sortieren sich von selbst in Ordner" actions={modeSwitch} />
        <FolderView />
      </>
    );

  return (
    <>
      {filters.more_like && (
        <SimilarBanner
          id={filters.more_like}
          onClear={() => setFilters({ more_like: "" })}
        />
      )}
      <PageHeader
        title={currentView?.name ?? "Dokumente"}
        subtitle={
          data
            ? `${data.total} ${data.total === 1 ? "Dokument" : "Dokumente"}${filters.q ? ` für „${filters.q}“` : ""}${space ? ` · ${spaces.find((s) => s.id === space)?.name ?? ""}` : ""}`
            : undefined
        }
        actions={
          <div className="flex flex-wrap gap-2">
            {modeSwitch}
            {/* Handy: Nebensachen in ein Menü statt zwei Reihen Knöpfe */}
            <div className="md:hidden">
              <Popover
                align="right"
                button={(_, t) => (
                  <button type="button" onClick={t} className="rounded-lg border border-line p-2 text-muted hover:text-fg" aria-label="Weitere">
                    <MoreHorizontal className="size-5" />
                  </button>
                )}
              >
                {(close) => (
                  <div className="min-w-52">
                    <Link to="/shares" onClick={close} className="flex items-center gap-2 rounded-md px-2 py-2 text-sm hover:bg-surface-2">
                      <Link2 className="size-4" /> Geteilte Links
                    </Link>
                    <Link to="/trash" onClick={close} className="flex items-center gap-2 rounded-md px-2 py-2 text-sm hover:bg-surface-2">
                      <Trash2 className="size-4" /> Papierkorb
                    </Link>
                    <button
                      type="button"
                      onClick={() => {
                        close();
                        setSaving(currentView ?? "new");
                      }}
                      className="flex w-full items-center gap-2 rounded-md px-2 py-2 text-left text-sm hover:bg-surface-2"
                    >
                      <Save className="size-4" /> {currentView ? "Ansicht bearbeiten" : "Als Ansicht speichern"}
                    </button>
                  </div>
                )}
              </Popover>
            </div>
            <div className="hidden flex-wrap gap-2 md:flex">
            <Link to="/shares" title="Geteilte Links">
              <Button variant="ghost" icon={<Link2 className="size-4" />}>
                Geteilt
              </Button>
            </Link>
            <Link to="/trash" title="Papierkorb">
              <Button variant="ghost" icon={<Trash2 className="size-4" />}>
                Papierkorb
              </Button>
            </Link>
            <Button
              variant="secondary"
              icon={<Save className="size-4" />}
              onClick={() => setSaving(currentView ?? "new")}
            >
              {currentView ? "Ansicht bearbeiten" : "Als Ansicht speichern"}
            </Button>
            </div>
          </div>
        }
      />
      <SentHits q={filters.q ?? ""} space={space} />
      {views.length > 0 && (
        <div className="no-scrollbar -mx-4 mb-3 flex gap-2 overflow-x-auto px-4 md:hidden">
          {views.map((v) => (
            <Link
              key={v.id}
              to={`/documents?${v.query}${v.query ? "&" : ""}view=${v.id}`}
              className={cx(
                "whitespace-nowrap rounded-full border px-3 py-1 text-sm",
                currentView?.id === v.id
                  ? "border-accent bg-accent/10"
                  : "border-line text-muted",
              )}
            >
              {v.name}
            </Link>
          ))}
        </div>
      )}
      <div className="mb-4 space-y-3">
        <div className="relative">
          <Search className="pointer-events-none absolute left-3 top-1/2 size-4 -translate-y-1/2 text-muted" />
          <Input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Suchen – auch Wortteile, „genaue Phrase“, -ausschließen"
            title="Findet auch Wortteile (versicherung → Hausratversicherung). „In Anführungszeichen“ = genaue Phrase, -wort = ohne dieses Wort. Durchsucht Titel, Text, Notizen, Tags, Absender und Art."
            className="h-11 pl-10 text-base sm:text-sm"
            type="search"
          />
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {/* Handy: Filter auf Knopfdruck, damit die Liste gleich oben beginnt */}
          <Button
            variant={activeFilters ? "primary" : "secondary"}
            icon={<SlidersHorizontal className="size-4" />}
            onClick={() => setShowFilters((v) => !v)}
            className="px-3 py-1.5 md:hidden"
            aria-expanded={showFilters}
          >
            Filter{activeFilters ? " aktiv" : ""}
          </Button>
          <div className={cx("w-full flex-wrap items-center gap-2 md:contents", showFilters ? "flex" : "hidden")}>
          <MultiFilter
            icon={<Tag className="size-4" />}
            label="Tags"
            noneLabel="Ohne Tag"
            options={options.tags}
            selected={idsToNames(filters.tag)}
            none={filters.tag === "none"}
            onChange={setTags}
          />
          <MultiFilter
            icon={<User className="size-4" />}
            label="Absender"
            noneLabel="Ohne Absender"
            options={options.correspondents}
            selected={idsToNames(filters.correspondent)}
            none={filters.correspondent === "none"}
            onChange={setMulti("correspondent", options.correspondents)}
          />
          {docTypes && (
            <MultiFilter
              icon={<Shapes className="size-4" />}
              label="Art"
              noneLabel="Ohne Art"
              options={options.types}
              selected={idsToNames(filters.doc_type)}
              none={filters.doc_type === "none"}
              onChange={setMulti("doc_type", options.types)}
            />
          )}
          {options.paths.length > 0 && (
            <MultiFilter
              icon={<FolderTree className="size-4" />}
              label="Speicherpfad"
              noneLabel="Ohne Speicherpfad"
              options={options.paths}
              selected={idsToNames(filters.storage_path)}
              none={filters.storage_path === "none"}
              onChange={setMulti("storage_path", options.paths)}
            />
          )}
          <DateFilter
            from={filters.from}
            to={filters.to}
            onChange={(from, to) => setFilters({ from, to })}
          />
          {activeFilters && (
            <Button
              variant="ghost"
              icon={<X className="size-4" />}
              onClick={() =>
                setParams(filters.q ? { q: filters.q } : {}, { replace: true })
              }
              className="px-2.5 py-1.5"
            >
              Zurücksetzen
            </Button>
          )}
          </div>
          <div className="ml-auto flex flex-wrap items-center justify-end gap-2">
            <Select
              value={filters.sort}
              onChange={(e) => setFilters({ sort: e.target.value, dir: "" })}
              className="h-9 w-auto! py-1 text-sm"
              aria-label="Sortierung"
            >
              <option value="">
                {filters.q ? "Beste Treffer" : "Neueste zuerst"}
              </option>
              <option value="added">Zuletzt hinzugefügt</option>
              <option value="date">Dokumentdatum</option>
              <option value="title">Titel A–Z</option>
              <option value="correspondent">Absender</option>
              {docTypes && <option value="doc_type">Art</option>}
              <option value="size">Größe</option>
              <option value="chars">Erkannte Zeichen</option>
              <option value="mime">Dateityp</option>
            </Select>
            {view === "list" && (
              <Popover
                align="right"
                button={(_, t) => (
                  <button
                    type="button"
                    onClick={t}
                    className="rounded-lg border border-line p-2 text-muted hover:text-fg"
                    title="Spalten wählen"
                    aria-label="Spalten wählen"
                  >
                    <Columns3 className="size-4" />
                  </button>
                )}
              >
                {() => (
                  <div>
                    <p className="px-2 pb-1 text-xs font-semibold text-muted">
                      Spalten
                    </p>
                    {columns.map((c) => (
                      <label
                        key={c.key}
                        className="flex cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-sm hover:bg-surface-2"
                      >
                        <input
                          type="checkbox"
                          checked={cols.includes(c.key)}
                          onChange={() => toggleCol(c.key)}
                        />
                        {c.label}
                      </label>
                    ))}
                  </div>
                )}
              </Popover>
            )}
            <div className="flex rounded-lg border border-line p-0.5">
              <button
                onClick={() => switchView("list")}
                className={cx(
                  "rounded-md p-1.5",
                  view === "list" ? "bg-surface-2 text-fg" : "text-muted",
                )}
                aria-label="Liste"
                title="Liste"
              >
                <List className="size-4" />
              </button>
              <button
                onClick={() => switchView("grid")}
                className={cx(
                  "rounded-md p-1.5",
                  view === "grid" ? "bg-surface-2 text-fg" : "text-muted",
                )}
                aria-label="Kacheln"
                title="Kacheln"
              >
                <LayoutGrid className="size-4" />
              </button>
            </div>
          </div>
        </div>
      </div>

      {selected.size > 0 && (
        <BulkBar
          ids={[...selected]}
          rows={
            [...selected].map((id) => byId.get(id)).filter(Boolean) as DocRow[]
          }
          metas={metas}
          onDone={() => {
            setSelected(new Set());
            reloadMeta();
            reloadSpaces();
            bump();
          }}
          onClear={() => setSelected(new Set())}
        />
      )}

      {!data ? (
        <Loading />
      ) : items.length === 0 ? (
        <Card>
          <Empty
            icon={<FileText className="size-5" />}
            title={
              filters.q || activeFilters
                ? "Nichts gefunden"
                : "Noch keine Dokumente"
            }
            text={
              filters.q || activeFilters
                ? "Versuch es mit weniger oder anderen Wörtern oder Filtern."
                : "Zieh Dateien hierher, nutze „Hochladen“, scanne Briefe mit dem Handy oder richte den E-Mail-Import ein."
            }
            action={
              !filters.q && !activeFilters ? (
                <Button
                  variant="secondary"
                  onClick={() => nav("/settings?tab=mailimport")}
                >
                  E-Mail-Import einrichten
                </Button>
              ) : undefined
            }
          />
        </Card>
      ) : view === "grid" ? (
        <>
          <div className="mb-2 flex items-center gap-2 text-sm text-muted">
            <label className="flex cursor-pointer items-center gap-2">
              <input
                type="checkbox"
                checked={allSelected}
                onChange={selectAll}
              />{" "}
              Alle auswählen
            </label>
          </div>
          <div className="grid grid-cols-2 gap-x-3 gap-y-5 sm:grid-cols-3 lg:grid-cols-4 xl:grid-cols-6">
            {items.map((d) => {
              const on = selected.has(d.id);
              return (
                <div key={d.id} className="group relative min-w-0">
                  <Link to={`/documents/${d.id}`} className="block">
                    <div className="relative">
                      <DocThumb
                        id={d.id}
                        hasThumb={d.has_thumb}
                        mime={d.mime}
                        className={cx(
                          "aspect-[3/4] transition-colors group-hover:border-accent/60",
                          on && "border-accent ring-2 ring-accent/40",
                        )}
                      />
                      <div className="absolute left-2 top-2">
                        <StatusBadge status={d.status} />
                      </div>
                    </div>
                    <div className="mt-2 line-clamp-2 text-sm font-medium leading-snug group-hover:text-accent">
                      {d.title}
                    </div>
                    <div className="mt-0.5 truncate text-xs text-muted">
                      {fmtDate(d.doc_date)}
                      {d.correspondent && ` · ${d.correspondent}`}
                    </div>
                    {d.snippet && (
                      <div className="mt-1 line-clamp-3 text-xs text-muted">
                        <Snippet text={d.snippet} />
                      </div>
                    )}
                    <Tags ids={d.tag_ids} tagMap={tagMap} />
                  </Link>
                  <button
                    type="button"
                    onClick={() => toggleSel(d.id)}
                    className={cx(
                      "absolute right-2 top-2 grid size-6 place-items-center rounded-md border shadow transition-opacity",
                      on
                        ? "border-accent bg-accent text-on-accent opacity-100"
                        : "border-line bg-surface/90 opacity-100 sm:opacity-0 sm:group-hover:opacity-100",
                      selected.size > 0 && "sm:opacity-100",
                    )}
                    aria-label="Auswählen"
                  >
                    {on && <Check className="size-4" />}
                  </button>
                </div>
              );
            })}
          </div>
        </>
      ) : (
        <Card className="overflow-x-auto">
          <table className="w-full text-sm">
            <thead>
              <tr className="border-b border-line text-left text-xs text-muted">
                <th className="w-10 py-2.5 pl-4">
                  <input
                    type="checkbox"
                    checked={allSelected}
                    onChange={selectAll}
                    aria-label="Alle auswählen"
                  />
                </th>
                <SortHead
                  label="Titel"
                  sortKey="title"
                  filters={filters}
                  onSort={sortBy}
                  className="sm:w-[38%]"
                />
                {COLUMNS.filter((c) => cols.includes(c.key)).map((c) => (
                  <SortHead
                    key={c.key}
                    label={c.label}
                    sortKey={c.sort}
                    filters={filters}
                    onSort={sortBy}
                    className={
                      [
                        "notes",
                        "storage_path",
                        "space",
                        "size",
                        "added_at",
                        "file_type",
                        "chars",
                      ].includes(c.key)
                        ? "hidden lg:table-cell"
                        : c.key === "tags"
                          ? "hidden md:table-cell"
                          : "hidden sm:table-cell"
                    }
                  />
                ))}
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {items.map((d) => {
                const on = selected.has(d.id);
                return (
                  <tr
                    key={d.id}
                    className={cx("hover:bg-surface-2/50", on && "bg-accent/5")}
                  >
                    <td className="py-2 pl-4 align-middle">
                      <input
                        type="checkbox"
                        checked={on}
                        onChange={() => toggleSel(d.id)}
                        aria-label="Auswählen"
                      />
                    </td>
                    <td className="max-w-0 py-2 pr-3">
                      <Link
                        to={`/documents/${d.id}`}
                        className="flex min-w-0 items-center gap-3"
                      >
                        <DocThumb
                          id={d.id}
                          hasThumb={d.has_thumb}
                          mime={d.mime}
                          className="h-12 w-9 shrink-0"
                        />
                        <div className="min-w-0">
                          <div className="flex items-center gap-2">
                            <span className="truncate font-medium hover:text-accent">
                              {d.title}
                            </span>
                            <StatusBadge status={d.status} />
                            {d.has_note && (
                              <span
                                title="Kein Text erkannt – Details im Dokument"
                                className="shrink-0 text-warn"
                              >
                                <FileWarning className="size-3.5" />
                              </span>
                            )}
                          </div>
                          {d.snippet ? (
                            <div className="line-clamp-1 text-xs text-muted">
                              <Snippet text={d.snippet} />
                            </div>
                          ) : (
                            <div className="truncate text-xs text-muted sm:hidden">
                              {[fmtDate(d.doc_date), d.correspondent]
                                .filter(Boolean)
                                .join(" · ")}
                            </div>
                          )}
                        </div>
                      </Link>
                    </td>
                    {cols.includes("correspondent") && (
                      <td className="hidden max-w-40 truncate py-2 pr-3 sm:table-cell">
                        {d.correspondent ?? (
                          <span className="text-muted">–</span>
                        )}
                      </td>
                    )}
                    {cols.includes("doc_type") && (
                      <td className="hidden max-w-32 truncate py-2 pr-3 sm:table-cell">
                        {d.doc_type ?? <span className="text-muted">–</span>}
                      </td>
                    )}
                    {cols.includes("tags") && (
                      <td className="hidden py-2 pr-3 md:table-cell">
                        <Tags ids={d.tag_ids} tagMap={tagMap} inline />
                      </td>
                    )}
                    {cols.includes("storage_path") && (
                      <td className="hidden max-w-40 truncate py-2 pr-3 lg:table-cell">
                        {d.storage_path ?? (
                          <span className="text-muted">–</span>
                        )}
                      </td>
                    )}
                    {cols.includes("doc_date") && (
                      <td className="hidden whitespace-nowrap py-2 pr-3 tabular-nums sm:table-cell">
                        {fmtDate(d.doc_date)}
                      </td>
                    )}
                    {cols.includes("added_at") && (
                      <td className="hidden whitespace-nowrap py-2 pr-3 tabular-nums text-muted lg:table-cell">
                        {fmtDate(d.added_at)}
                      </td>
                    )}
                    {cols.includes("space") && (
                      <td className="hidden max-w-32 truncate py-2 pr-3 lg:table-cell">
                        {d.space_name}
                      </td>
                    )}
                    {cols.includes("file_type") && (
                      <td className="hidden py-2 pr-3 lg:table-cell">
                        <span className="rounded border border-line px-1.5 py-0.5 font-mono text-[10px] font-semibold text-muted">
                          {fileKind(d.mime)}
                        </span>
                      </td>
                    )}
                    {cols.includes("chars") && (
                      <td
                        className={cx(
                          "hidden whitespace-nowrap py-2 pr-3 tabular-nums lg:table-cell",
                          d.chars < 40 && d.status === "done"
                            ? "text-warn"
                            : "text-muted",
                        )}
                        title={
                          d.chars < 40 && d.status === "done"
                            ? "Kaum oder kein Text erkannt"
                            : `${d.chars.toLocaleString("de-DE")} Zeichen erkannt`
                        }
                      >
                        {d.status === "done" ? fmtCount(d.chars) : "…"}
                      </td>
                    )}
                    {cols.includes("size") && (
                      <td className="hidden whitespace-nowrap py-2 pr-3 tabular-nums text-muted lg:table-cell">
                        {fmtSize(d.size)}
                      </td>
                    )}
                    {cols.includes("notes") && (
                      <td className="hidden max-w-48 truncate py-2 pr-3 text-muted lg:table-cell">
                        {d.notes}
                      </td>
                    )}
                  </tr>
                );
              })}
            </tbody>
          </table>
        </Card>
      )}
      {data && items.length < data.total && (
        <div className="mt-6 flex justify-center">
          <Button variant="secondary" onClick={more} loading={loadingMore}>
            Weitere laden ({data.total - items.length})
          </Button>
        </div>
      )}
      {saving && (
        <ViewEditor
          view={saving === "new" ? null : saving}
          query={viewQuery()}
          onClose={() => setSaving(null)}
          onSaved={(id) => {
            viewsChanged();
            if (id)
              nav(
                `/documents?${viewQuery()}${viewQuery() ? "&" : ""}view=${id}`,
                { replace: true },
              );
          }}
          onDeleted={() => {
            viewsChanged();
            const p = new URLSearchParams(params);
            p.delete("view");
            setParams(p, { replace: true });
          }}
        />
      )}
    </>
  );
}

function SortHead({
  label,
  sortKey,
  filters,
  onSort,
  className,
}: {
  label: string;
  sortKey: string;
  filters: Record<string, string>;
  onSort: (s: string) => void;
  className?: string;
}) {
  const cur = filters.sort || (filters.q ? "" : "added");
  const active = !!sortKey && cur === sortKey;
  const desc = filters.dir
    ? filters.dir === "desc"
    : !["title", "correspondent", "doc_type", "storage_path"].includes(sortKey);
  return (
    <th className={cx("whitespace-nowrap py-2.5 pr-3 font-medium", className)}>
      {sortKey ? (
        <button
          type="button"
          onClick={() => onSort(sortKey)}
          className={cx(
            "inline-flex items-center gap-1 hover:text-fg",
            active && "text-fg",
          )}
        >
          {label}
          {active &&
            (desc ? (
              <ArrowDown className="size-3" />
            ) : (
              <ArrowUp className="size-3" />
            ))}
        </button>
      ) : (
        label
      )}
    </th>
  );
}

function Tags({
  ids,
  tagMap,
  inline,
}: {
  ids: string | null;
  tagMap: Map<string, { name: string; color: string | null }>;
  inline?: boolean;
}) {
  if (!ids) return null;
  const tags = ids
    .split(",")
    .map((id) => tagMap.get(id))
    .filter(Boolean) as { name: string; color: string | null }[];
  if (!tags.length) return null;
  return (
    <div className={cx("flex flex-wrap gap-1", !inline && "mt-1.5")}>
      {tags.slice(0, inline ? 4 : 3).map((t) => (
        <TagChip key={t.name} name={t.name} color={t.color} />
      ))}
      {tags.length > (inline ? 4 : 3) && (
        <span className="text-xs text-muted">
          +{tags.length - (inline ? 4 : 3)}
        </span>
      )}
    </div>
  );
}

// ---------------------------------------------------------------- Mehrfachbearbeitung

function BulkBar({
  ids,
  rows,
  metas,
  onDone,
  onClear,
}: {
  ids: string[];
  rows: DocRow[];
  metas: Map<string, SpaceMeta>;
  onDone: () => void;
  onClear: () => void;
}) {
  const [sharing, setSharing] = useState(false);
  const toast = useToast();
  const docTypes = useDocTypes();
  const [busy, setBusy] = useState(false);
  const spaceIds = new Set(rows.map((r) => r.space_id));
  // Zuordnungen nur, wenn alle ausgewählten Dokumente im selben Bereich liegen
  const meta = spaceIds.size === 1 ? metas.get([...spaceIds][0]) : undefined;
  const run = async (action: string, value: string | null, label: string) => {
    if (
      action === "delete" &&
      !confirmAction(`${ids.length} Dokumente in den Papierkorb legen? Dort bleiben sie 30 Tage.`)
    )
      return;
    setBusy(true);
    try {
      await api("/documents/bulk", { body: { ids, action, value } });
      toast.ok(label);
      onDone();
    } catch (e) {
      toast.error(e);
    } finally {
      setBusy(false);
    }
  };
  const pick = (
    action: string,
    items: MetaItem[],
    placeholder: string,
    noneLabel?: string,
  ) => (
    <Select
      value=""
      disabled={!meta || busy}
      onChange={(e) => {
        const v = e.target.value;
        if (!v) return;
        const name = items.find((i) => i.id === v)?.name;
        run(
          action,
          v === "__none__" ? null : v,
          `${ids.length} Dokumente geändert${name ? `: ${name}` : ""}`,
        );
      }}
      className="h-9 w-auto! py-1 text-sm"
      title={
        meta
          ? undefined
          : "Nur möglich, wenn alle ausgewählten Dokumente im selben Bereich liegen"
      }
    >
      <option value="">{placeholder}</option>
      {noneLabel && <option value="__none__">{noneLabel}</option>}
      {items.map((i) => (
        <option key={i.id} value={i.id}>
          {i.name}
        </option>
      ))}
    </Select>
  );
  return (
    <div className="sticky top-14 z-30 mb-4 flex flex-wrap items-center gap-2 rounded-xl border border-accent/40 bg-surface px-3 py-2 shadow-xl md:top-2">
      <span className="mr-1 text-sm font-medium">{ids.length} ausgewählt</span>
      {pick("add_tag", meta?.tags ?? [], "+ Tag")}
      {pick("remove_tag", meta?.tags ?? [], "− Tag")}
      {pick(
        "set_correspondent",
        meta?.correspondents ?? [],
        "Absender …",
        "– kein Absender –",
      )}
      {docTypes && pick("set_doc_type", meta?.types ?? [], "Art …", "– keine Art –")}
      {(meta?.paths.length ?? 0) > 0 &&
        pick(
          "set_storage_path",
          meta?.paths ?? [],
          "Speicherpfad …",
          "– Standard –",
        )}
      <Button
        variant="ghost"
        icon={<Download className="size-4" />}
        onClick={async () => {
          setBusy(true);
          try {
            await downloadPost(
              "/documents/download",
              { ids, variant: "archive" },
              "NexoraVault-Dokumente.zip",
            );
          } catch (e) {
            toast.error(e);
          } finally {
            setBusy(false);
          }
        }}
        disabled={busy}
        className="px-2.5 py-1.5"
        title="Als ZIP herunterladen (durchsuchbare PDFs, sonst Original)"
      >
        Herunterladen
      </Button>
      <Button
        variant="ghost"
        icon={<RefreshCw className="size-4" />}
        onClick={() => run("reprocess", null, "Wird neu gelesen")}
        disabled={busy}
        className="px-2.5 py-1.5"
      >
        Neu lesen
      </Button>
      <Button
        variant="ghost"
        icon={<Link2 className="size-4" />}
        onClick={() => setSharing(true)}
        disabled={busy || spaceIds.size !== 1}
        className="px-2.5 py-1.5"
        title={spaceIds.size !== 1 ? "Nur Dokumente aus einem Bereich zusammen teilen" : "Link mit Ablaufdatum erstellen"}
      >
        Teilen
      </Button>
      <ShareDialog
        open={sharing}
        onClose={() => setSharing(false)}
        documentIds={ids}
        title={rows[0]?.title ?? ""}
      />
      <Button
        variant="danger"
        icon={<Trash2 className="size-4" />}
        onClick={() => run("delete", null, "In den Papierkorb gelegt")}
        disabled={busy}
        className="px-2.5 py-1.5"
      >
        Löschen
      </Button>
      <button
        type="button"
        onClick={onClear}
        className="ml-auto rounded-md p-1.5 text-muted hover:text-fg"
        aria-label="Auswahl aufheben"
        title="Auswahl aufheben"
      >
        <X className="size-4" />
      </button>
      {spaceIds.size > 1 && (
        <p className="w-full text-xs text-muted">
          Tags, Absender und Art lassen sich nur ändern, wenn alle
          ausgewählten Dokumente im selben Bereich liegen.
        </p>
      )}
    </div>
  );
}

function SimilarBanner({ id, onClear }: { id: string; onClear: () => void }) {
  const [title, setTitle] = useState("");
  useEffect(() => {
    api<{ document: { title: string } }>(`/documents/${id}`)
      .then((d) => setTitle(d.document.title))
      .catch(() => {});
  }, [id]);
  return (
    <div className="mb-4 flex items-center gap-3 rounded-xl border border-accent/30 bg-accent/5 px-4 py-2.5 text-sm">
      <span className="min-w-0 flex-1">
        Ähnlich wie{" "}
        <Link
          to={`/documents/${id}`}
          className="font-medium text-accent hover:underline"
        >
          „{title || "…"}“
        </Link>
      </span>
      <button
        onClick={onClear}
        className="rounded p-1 text-muted hover:text-fg"
        aria-label="Ähnliche Dokumente beenden"
      >
        <X className="size-4" />
      </button>
    </div>
  );
}

// ---------------------------------------------------------------- Ansicht speichern

function ViewEditor({
  view,
  query,
  onClose,
  onSaved,
  onDeleted,
}: {
  view: SavedView | null;
  query: string;
  onClose: () => void;
  onSaved: (id: string | null) => void;
  onDeleted: () => void;
}) {
  const toast = useToast();
  const [name, setName] = useState(view?.name ?? "");
  const [sidebar, setSidebar] = useState(view?.in_sidebar ?? true);
  const [overview, setOverview] = useState(view?.on_overview ?? true);
  const [replace, setReplace] = useState(true);
  const [busy, setBusy] = useState(false);
  const save = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    try {
      const body = {
        name: name.trim(),
        query: view && !replace ? view.query : query,
        in_sidebar: sidebar,
        on_overview: overview,
      };
      if (view) {
        await api(`/views/${view.id}`, { method: "PUT", body });
        onSaved(null);
      } else {
        const { id } = await api<{ id: string }>("/views", { body });
        onSaved(id);
      }
      toast.ok("Ansicht gespeichert");
      onClose();
    } catch (err) {
      toast.error(err);
    } finally {
      setBusy(false);
    }
  };
  const remove = async () => {
    if (
      !view ||
      !confirmAction(
        `Ansicht „${view.name}“ löschen? Die Dokumente bleiben erhalten.`,
      )
    )
      return;
    await api(`/views/${view.id}`, { method: "DELETE" }).catch(toast.error);
    onDeleted();
    onClose();
  };
  return (
    <Modal
      open
      onClose={onClose}
      title={view ? "Ansicht bearbeiten" : "Als Ansicht speichern"}
      footer={
        <>
          {view && (
            <Button
              variant="danger"
              icon={<Trash2 className="size-4" />}
              onClick={remove}
              className="mr-auto"
            >
              Löschen
            </Button>
          )}
          <Button variant="ghost" onClick={onClose}>
            Abbrechen
          </Button>
          <Button type="submit" form="view-edit" loading={busy}>
            Speichern
          </Button>
        </>
      }
    >
      <form id="view-edit" onSubmit={save} className="space-y-4">
        <p className="text-sm text-muted">
          Speichert Suche, Filter und Sortierung – z. B. „Posteingang“,
          „Rechnungen 2025“ oder „Alles von der Versicherung“. Ansichten sind
          nur für dich sichtbar.
        </p>
        <Field label="Name">
          <Input
            value={name}
            onChange={(e) => setName(e.target.value)}
            required
            maxLength={60}
            autoFocus
            placeholder="z. B. Rechnungen 2025"
          />
        </Field>
        <label className="flex items-center gap-2 text-sm">
          <input
            type="checkbox"
            checked={sidebar}
            onChange={(e) => setSidebar(e.target.checked)}
          />{" "}
          In der Seitenleiste zeigen
        </label>
        <label className="flex items-center gap-2 text-sm">
          <input
            type="checkbox"
            checked={overview}
            onChange={(e) => setOverview(e.target.checked)}
          />{" "}
          Auf der Übersicht zeigen (neueste 5)
        </label>
        {view && view.query !== query && (
          <label className="flex items-center gap-2 text-sm">
            <input
              type="checkbox"
              checked={replace}
              onChange={(e) => setReplace(e.target.checked)}
            />{" "}
            Aktuelle Filter übernehmen
          </label>
        )}
      </form>
    </Modal>
  );
}
