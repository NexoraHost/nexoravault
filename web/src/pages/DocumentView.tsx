import { copyText } from '../clipboard'
import { useEffect, useState } from "react";
import { Link, useNavigate, useParams } from "react-router";
import {
  AlertTriangle,
  ArrowLeft,
  CalendarPlus,
  Copy,
  Copy as CopyIcon,
  Download,
  ExternalLink,
  FileDown,
  FilePenLine,
  FileText,
  Handshake,
  ListPlus,
  Mail,
  Link2,
  FileSignature,
  Moon,
  MoreHorizontal,
  Network,
  Printer,
  RefreshCw,
  Sparkles,
  Trash2,
} from "lucide-react";
import {
  api,
  type CustomField,
  type Deadline,
  type DocDetail,
  type Extracted,
  type FieldValue,
} from "../api";
import { invalidateMeta, useApp, useMeta } from "../app";
import { fmtDate, fmtDateTime, fmtMoney, fmtSize } from "../format";
import { ocrPlan, useFeatures } from "../features";
import SignDialog from "../components/SignDialog";

/** Erkannte Fristarten: Beschriftung, Knopf und Art der Frist */
const DUE: Record<string, { label: string; button: string; title: string; kind: Deadline["kind"] }> = {
  payment: { label: "Zahlbar bis", button: "Zahlung als Frist eintragen", title: "Zahlung", kind: "payment" },
  debit: { label: "Abbuchung am", button: "Abbuchung als Frist eintragen", title: "Abbuchung", kind: "payment" },
  objection: { label: "Einspruch bis", button: "Einspruchsfrist eintragen", title: "Einspruch", kind: "tax" },
  reply: { label: "Frist bis", button: "Frist eintragen", title: "Frist", kind: "other" },
};

/** Was der Brief verlangt */
const ACTION: Record<string, string> = {
  appointment: "Termin",
  sign: "Unterschreiben und zurücksenden",
  submit: "Unterlagen einreichen",
  reply: "Antworten",
};
import PdfView from "../components/PdfView";
import { MetaSelect, TagPicker } from "../components/Pickers";
import {
  Badge,
  Button,
  Card,
  CardHeader,
  confirmAction,
  Field,
  Input,
  Loading,
  Textarea,
  useToast,
} from "../ui";
import { StatusBadge } from "./Documents";
import {
  CustomFieldsEditor,
  HistoryTab,
  Menu,
  MenuItem,
  NewFieldModal,
  PageEditor,
  PermissionsTab,
  printPdf,
  SendModal,
  useFields,
} from "../components/DocTools";
import { ShareDialog } from "../components/ShareDialog";
import { cx } from "../ui";
import { DeadlineModal } from "./Deadlines";

const SOURCES: Record<string, string> = {
  upload: "Hochgeladen",
  mobile: "Mit dem Handy gescannt",
  paperless: "Aus Paperless übernommen",
  mail: "Per E-Mail",
};

export default function DocumentView() {
  const { id } = useParams();
  const nav = useNavigate();
  const { spaces, bump, status } = useApp();
  const toast = useToast();
  const [data, setData] = useState<DocDetail | null>(null);
  const [form, setForm] = useState({
    title: "",
    doc_date: "",
    correspondent_id: null as string | null,
    doc_type_id: null as string | null,
    storage_path_id: null as string | null,
    tag_ids: [] as string[],
    notes: "",
    space_id: "",
  });
  const [dirty, setDirty] = useState(false);
  const [saving, setSaving] = useState(false);
  const [tab, setTab] = useState<
    "details" | "content" | "meta" | "notes" | "history" | "permissions"
  >("details");
  const [deadline, setDeadline] = useState<Partial<Deadline> | null>(null);
  const [values, setValues] = useState<FieldValue[]>([]);
  const [modal, setModal] = useState<"" | "send" | "pages" | "field" | "share" | "sign">("");
  const { meta, reload: reloadMeta } = useMeta(data?.document.space_id);
  const { fields, reload: reloadFields } = useFields(data?.document.space_id);
  const feats = useFeatures();
  const docTypes = feats?.features.doc_types !== false;

  const restoreTitle = async () => {
    try {
      await api(`/documents/${id}/title/restore`, { method: "POST" });
      toast.ok("Alter Titel ist zurück – er wird nicht mehr automatisch ersetzt");
      await load();
    } catch (e) {
      toast.error(e);
    }
  };

  const load = async () => {
    try {
      const d = await api<DocDetail>(`/documents/${id}`);
      setData(d);
      setForm({
        title: d.document.title,
        doc_date: d.document.doc_date ?? "",
        correspondent_id: d.document.correspondent_id,
        doc_type_id: d.document.doc_type_id,
        storage_path_id: d.document.storage_path_id,
        tag_ids: d.tag_ids,
        notes: d.document.notes,
        space_id: d.document.space_id,
      });
      setValues(d.custom_fields);
      setDirty(false);
    } catch (e) {
      toast.error(e);
      nav("/documents", { replace: true });
    }
  };
  useEffect(() => {
    load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [id]);

  // Während der Verarbeitung nachladen (Text, Datum, Vorschau kommen nach)
  const processing =
    data &&
    (data.document.status === "pending" ||
      data.document.status === "processing");
  useEffect(() => {
    if (!processing || dirty) return;
    const t = setInterval(load, 2500);
    return () => clearInterval(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [processing, dirty]);

  if (!data) return <Loading />;
  const doc = data.document;
  const canEdit = data.role !== "viewer";
  const set = <K extends keyof typeof form>(k: K, v: (typeof form)[K]) => {
    setForm((f) => ({ ...f, [k]: v }));
    setDirty(true);
  };
  const fileUrl = `/api/documents/${doc.id}/file${doc.has_archive ? "?variant=archive" : ""}`;
  const isPdf = doc.mime === "application/pdf" || doc.has_archive;
  const isImage = doc.mime.startsWith("image/") && !doc.mime.includes("svg");

  const save = async () => {
    setSaving(true);
    try {
      // Felder zuerst (gehören zum bisherigen Bereich), dann die Angaben
      const before = new Set(data.custom_fields.map((v) => v.field_id));
      const changes = [
        ...values.map((v) => ({ field_id: v.field_id, value: v.value })),
        ...data.custom_fields
          .filter((v) => !values.some((x) => x.field_id === v.field_id))
          .map((v) => ({ field_id: v.field_id, value: null })),
      ];
      if (
        changes.length &&
        (changes.some((c) => !before.has(c.field_id)) ||
          JSON.stringify(values) !== JSON.stringify(data.custom_fields))
      )
        await api(`/documents/${doc.id}/fields`, {
          method: "PUT",
          body: { values: changes },
        });
      await api(`/documents/${doc.id}`, {
        method: "PUT",
        body: { ...form, doc_date: form.doc_date || null },
      });
      if (form.space_id !== doc.space_id) invalidateMeta();
      toast.ok("Gespeichert");
      bump();
      await load();
    } catch (e) {
      toast.error(e);
    } finally {
      setSaving(false);
    }
  };

  const remove = async (ask = true) => {
    if (ask && !confirmAction(`„${doc.title}“ in den Papierkorb legen? Dort bleibt es 30 Tage.`)) return;
    try {
      await api(`/documents/${doc.id}`, { method: "DELETE" });
      toast.ok("In den Papierkorb gelegt – dort 30 Tage wiederherstellbar");
      bump();
      nav("/documents");
    } catch (e) {
      toast.error(e);
    }
  };

  const addField = (f: CustomField) => {
    if (!values.some((v) => v.field_id === f.id))
      setValues((v) => [...v, { field_id: f.id, value: "" }]);
    setDirty(true);
    setTab("details");
  };
  const print = () =>
    printPdf(isPdf ? fileUrl : `/api/documents/${doc.id}/file`).catch(
      toast.error,
    );
  const moveTo = async (space_id: string) => {
    if (space_id === doc.space_id) return;
    const name = spaces.find((s) => s.id === space_id)?.name;
    if (
      !confirmAction(
        `Dokument nach „${name}“ verschieben? Danach sehen es nur noch die Personen in diesem Bereich.`,
      )
    )
      return;
    try {
      await api(`/documents/${doc.id}`, {
        method: "PUT",
        body: { ...form, doc_date: form.doc_date || null, space_id },
      });
      invalidateMeta();
      toast.ok(`Verschoben nach „${name}“`);
      bump();
      await load();
    } catch (e) {
      toast.error(e);
    }
  };

  const reprocess = async () => {
    try {
      await api(`/documents/${doc.id}/reprocess`, { method: "POST" });
      toast.ok("Wird neu gelesen");
      load();
    } catch (e) {
      toast.error(e);
    }
  };

  const correspondentName =
    meta?.correspondents.find((c) => c.id === form.correspondent_id)?.name ??
    "";
  const ex = data.extracted;
  const contractUrl = () => {
    const p = new URLSearchParams({
      space: doc.space_id,
      doc: doc.id,
      provider: correspondentName,
      title: form.title,
    });
    if (ex?.amount_cents)
      p.set("amount", (ex.amount_cents / 100).toFixed(2).replace(".", ","));
    if (ex?.contract_number) p.set("contract_number", ex.contract_number);
    if (ex?.category) p.set("category", ex.category);
    if (ex?.interval) p.set("interval", ex.interval);
    if (ex?.customer_number) p.set("customer_number", ex.customer_number);
    if (ex?.start_date) p.set("start_date", ex.start_date);
    if (ex?.term_months) p.set("term", String(ex.term_months));
    if (ex?.renewal_months) {
      p.set("renewal", "renew");
      p.set("renewal_months", String(ex.renewal_months));
    } else if (ex?.renewal_open) p.set("renewal", "open");
    if (ex?.notice_value) {
      p.set("notice_value", String(ex.notice_value));
      p.set("notice_unit", ex.notice_unit ?? "months");
    }
    return `/contracts/new?${p}`;
  };
  const notSimilar = async () => {
    try {
      await api("/notices/dismiss", {
        body: { key: `similar:${doc.id}`, space_id: doc.space_id },
      });
      load();
    } catch (e) {
      toast.error(e);
    }
  };

  return (
    <>
      <div className="mb-4 flex flex-wrap items-center justify-between gap-3">
        <button
          onClick={() => nav(-1)}
          className="flex items-center gap-1.5 text-sm text-muted hover:text-fg"
        >
          <ArrowLeft className="size-4" /> Zurück
        </button>
        {/* Handy: feste Leiste unten über der Menüleiste (wie in Handy-Apps), Desktop: Knöpfe oben */}
        <div className="nv-doc-bar flex flex-wrap items-center gap-2">
          {canEdit && (
            <Button
              variant="danger"
              icon={<Trash2 className="size-4 max-md:size-5" />}
              onClick={() => remove()}
              className="max-md:flex-col max-md:gap-0.5 max-md:border-0 max-md:bg-transparent max-md:px-2 max-md:py-1 max-md:text-[11px] max-md:font-medium max-md:text-bad max-md:shadow-none"
            >
              <span className="sm:inline md:hidden lg:inline">Löschen</span>
            </Button>
          )}
          <Menu bar barLabel="Laden" label="Herunterladen" icon={<Download className="size-4 max-md:size-5" />}>
            {(close) => (
              <>
                {doc.has_archive && (
                  <MenuItem
                    icon={<FileDown className="size-4" />}
                    href={`/api/documents/${doc.id}/file?variant=archive&download=1`}
                    onClick={close}
                    hint="PDF mit erkanntem Text – durchsuchbar und kopierbar"
                  >
                    Durchsuchbares PDF
                  </MenuItem>
                )}
                <MenuItem
                  icon={<Download className="size-4" />}
                  href={`/api/documents/${doc.id}/file?download=1`}
                  onClick={close}
                  hint={`${doc.original_name} · ${fmtSize(doc.size)}`}
                >
                  Original
                </MenuItem>
              </>
            )}
          </Menu>
          <Menu bar barLabel="Mehr" label="Aktionen" icon={<MoreHorizontal className="size-4 max-md:size-5" />} align="right">
            {(close) => (
              <>
                <MenuItem
                  icon={<RefreshCw className="size-4" />}
                  disabled={!canEdit || processing === true}
                  onClick={() => (close(), reprocess())}
                >
                  Erneut verarbeiten
                </MenuItem>
                <MenuItem
                  icon={<Printer className="size-4" />}
                  disabled={!isPdf && !isImage}
                  onClick={() => (close(), print())}
                >
                  Drucken
                </MenuItem>
                <MenuItem
                  icon={<Network className="size-4" />}
                  onClick={() => (
                    close(),
                    nav(`/documents?more_like=${doc.id}`)
                  )}
                >
                  Ähnliche Dokumente
                </MenuItem>
                <MenuItem
                  icon={<FilePenLine className="size-4" />}
                  disabled={
                    !canEdit ||
                    doc.source === "signed" ||
                    doc.mime !== "application/pdf" ||
                    processing === true
                  }
                  onClick={() => (close(), setModal("pages"))}
                  hint="Seiten drehen oder löschen"
                >
                  PDF bearbeiten
                </MenuItem>
              </>
            )}
          </Menu>
          {canEdit && (
            <Menu
              label={
                <span className="hidden sm:inline">
                  Benutzerdefinierte Felder
                </span>
              }
              icon={<ListPlus className="size-4 max-md:size-5" />}
              align="right"
              bar
              barLabel="Felder"
            >
              {(close) => (
                <>
                  {fields.length === 0 && (
                    <p className="px-3 py-2 text-xs text-muted">
                      Noch keine Felder in diesem Bereich.
                    </p>
                  )}
                  {fields.map((f) => (
                    <MenuItem
                      key={f.id}
                      disabled={values.some((v) => v.field_id === f.id)}
                      onClick={() => (close(), addField(f))}
                    >
                      {f.name}
                    </MenuItem>
                  ))}
                  <div className="my-1 border-t border-line" />
                  <MenuItem
                    icon={<ListPlus className="size-4" />}
                    onClick={() => (close(), setModal("field"))}
                  >
                    Neues Feld anlegen …
                  </MenuItem>
                </>
              )}
            </Menu>
          )}
          <Menu bar barLabel="Senden" label="Senden" icon={<Mail className="size-4 max-md:size-5" />} align="right">
            {(close) => (
              <>
                <MenuItem
                  icon={<Mail className="size-4" />}
                  disabled={!status.mail}
                  onClick={() => (close(), setModal("send"))}
                  hint={
                    status.mail
                      ? "Als Anhang an eine E-Mail-Adresse"
                      : "Erst E-Mail-Versand einrichten (Administrator)"
                  }
                >
                  Per E-Mail senden
                </MenuItem>
                <MenuItem
                  icon={<Link2 className="size-4" />}
                  disabled={!canEdit}
                  onClick={() => (close(), setModal("share"))}
                  hint="Link mit Ablaufdatum – ohne Konto, optional mit Passwort"
                >
                  Teilen-Link
                </MenuItem>
                {feats?.features.sign && (
                  <MenuItem
                    icon={<FileSignature className="size-4" />}
                    disabled={!canEdit || doc.mime !== "application/pdf" || doc.source === "signed"}
                    onClick={() => (close(), setModal("sign"))}
                    hint={doc.source === "signed" ? "Schon unterschrieben" : "Empfänger unterschreiben direkt am Handy"}
                  >
                    Unterschreiben lassen
                  </MenuItem>
                )}
                {"share" in navigator && (
                  <MenuItem
                    icon={<ExternalLink className="size-4" />}
                    onClick={async () => {
                      close();
                      try {
                        const blob = await fetch(
                          isPdf ? fileUrl : `/api/documents/${doc.id}/file`,
                          { credentials: "same-origin" },
                        ).then((r) => r.blob());
                        const file = new File(
                          [blob],
                          doc.has_archive
                            ? doc.original_name.replace(/\.[^.]+$/, "") + ".pdf"
                            : doc.original_name,
                          { type: blob.type },
                        );
                        await navigator.share({
                          files: [file],
                          title: doc.title,
                        });
                      } catch {
                        // abgebrochen
                      }
                    }}
                    hint="WhatsApp, Signal, AirDrop … (Handy)"
                  >
                    Teilen
                  </MenuItem>
                )}
              </>
            )}
          </Menu>
        </div>
      </div>

      <div className="grid grid-cols-1 gap-6 lg:grid-cols-[minmax(0,1fr)_420px] xl:grid-cols-[minmax(0,1fr)_480px]">
        <Card className="min-h-[300px] p-3 sm:p-4">
          {isPdf ? (
            <PdfView url={fileUrl} />
          ) : isImage ? (
            <img
              src={`/api/documents/${doc.id}/file`}
              alt={doc.title}
              className="mx-auto max-h-[80vh] rounded-md"
            />
          ) : doc.mime.startsWith("text/") ? (
            <pre className="max-h-[80vh] overflow-auto whitespace-pre-wrap p-2 text-sm">
              {doc.content}
            </pre>
          ) : (
            <div className="flex flex-col items-center gap-3 py-20 text-center text-sm text-muted">
              <FileText className="size-10" />
              Für diesen Dateityp gibt es keine Vorschau.
              <a
                href={`/api/documents/${doc.id}/file?download=1`}
                className="text-accent"
              >
                Herunterladen
              </a>
            </div>
          )}
          {isPdf && (
            <a
              href={fileUrl}
              target="_blank"
              rel="noopener"
              className="mt-2 inline-flex items-center gap-1.5 text-xs text-muted hover:text-fg"
            >
              <ExternalLink className="size-3.5" /> In neuem Tab öffnen
            </a>
          )}
        </Card>

        <div className="space-y-5">
          {data.similar && (
            <div className="flex items-start gap-3 rounded-xl border border-accent/30 bg-accent/5 px-4 py-3 text-sm">
              <CopyIcon className="mt-0.5 size-4 shrink-0 text-accent" />
              <div className="min-w-0 flex-1">
                <p className="font-medium">
                  {data.similar.percent >= 90 ? "Doppelt eingescannt" : "Doppelt eingescannt?"}
                  {data.similar.percent > 0 && (
                    <span className="ml-1.5 font-normal text-muted">· {data.similar.percent} % gleicher Text</span>
                  )}
                </p>
                <p className="text-muted">
                  {data.similar.percent >= 90 ? "Fast Wort für Wort dasselbe wie" : "Sieht fast genauso aus wie"}{" "}
                  <Link
                    to={`/documents/${data.similar.id}`}
                    className="text-accent underline"
                  >
                    „{data.similar.title}“
                  </Link>
                  {data.similar.doc_date &&
                    ` vom ${fmtDate(data.similar.doc_date)}`}
                  .
                </p>
                {canEdit && (
                  <div className="mt-2.5 flex flex-wrap gap-2">
                    <Button variant="secondary" onClick={() => remove(false)}>
                      Dieses Duplikat löschen
                    </Button>
                    <Button variant="ghost" onClick={notSimilar}>
                      Beide behalten
                    </Button>
                  </div>
                )}
              </div>
            </div>
          )}
          <Card className="overflow-hidden">
            <div className="border-b border-line">
              <div
                className="no-scrollbar -mb-px flex overflow-x-auto px-2"
                role="tablist"
              >
                {(
                  [
                    ["details", "Details"],
                    ["content", "Inhalt"],
                    ["meta", "Metadaten"],
                    ["notes", "Notizen"],
                    ["history", "Verlauf"],
                    ["permissions", "Berechtigungen"],
                  ] as const
                ).map(([k, label]) => (
                  <button
                    key={k}
                    role="tab"
                    aria-selected={tab === k}
                    onClick={() => setTab(k)}
                    className={cx(
                      "whitespace-nowrap border-b-2 px-2 py-3 text-[13px] font-medium",
                      tab === k
                        ? "border-accent text-fg"
                        : "border-transparent text-muted hover:text-fg",
                    )}
                  >
                    {label}
                    {k === "notes" && form.notes.trim() && (
                      <span className="ml-1 inline-block size-1.5 rounded-full bg-accent align-middle" />
                    )}
                  </button>
                ))}
              </div>
            </div>
            {doc.needs_ocr && (
              <div className="mx-5 mt-4 flex items-start gap-2 rounded-lg bg-surface-2 px-3 py-2 text-xs text-muted">
                <Moon className="mt-0.5 size-3.5 shrink-0" />
                <span className="min-w-0 flex-1">
                  Die Texterkennung ist eingeplant –{" "}
                  {feats ? ocrPlan(feats.features) : "laut Einstellung"}. Danach
                  wird das Dokument automatisch zugeordnet.
                </span>
                {canEdit && (
                  <button
                    onClick={reprocess}
                    className="shrink-0 font-medium text-accent hover:underline"
                  >
                    Jetzt lesen
                  </button>
                )}
              </div>
            )}
            {doc.status === "failed" && (
              <p className="mx-5 mt-4 rounded-lg bg-bad/10 px-3 py-2 text-sm text-bad">
                {doc.error || "Verarbeitung fehlgeschlagen"}
              </p>
            )}
            {doc.status === "done" && doc.error && (
              <div className="mx-5 mt-4 flex items-start gap-2 rounded-lg bg-warn/10 px-3 py-2 text-sm text-warn">
                <AlertTriangle className="mt-0.5 size-4 shrink-0" />
                <span className="min-w-0 flex-1 break-words">{doc.error}</span>
                {canEdit && (
                  <button
                    onClick={reprocess}
                    className="shrink-0 font-medium underline underline-offset-2 hover:no-underline"
                  >
                    Erneut versuchen
                  </button>
                )}
              </div>
            )}

            {tab === "details" && (
              <div className="space-y-4 px-5 py-4">
                {doc.status !== "done" && <StatusBadge status={doc.status} />}
                {data.paper && (
                  <div
                    className={cx(
                      "rounded-lg border px-3 py-2 text-sm",
                      data.paper.keep ? "border-amber-500/40 bg-amber-500/10" : "border-emerald-500/40 bg-emerald-500/10",
                    )}
                  >
                    {data.paper.keep ? (
                      <>
                        <span className="font-medium">Original aufheben</span>
                        <span className="text-muted"> – {data.paper.keep}. Der Scan ersetzt das Papier hier nicht.</span>
                      </>
                    ) : (
                      <>
                        <span className="font-medium">Papier kann weg</span>
                        <span className="text-muted"> – der Scan reicht für private Unterlagen. Mit persönlichen Daten: schreddern statt Altpapier.</span>
                      </>
                    )}
                  </div>
                )}
                <Field label="Titel">
                  <Input
                    value={form.title}
                    onChange={(e) => set("title", e.target.value)}
                    disabled={!canEdit}
                  />
                  {doc.title_before && form.title === doc.title && (
                    <p className="mt-1 flex flex-wrap items-center gap-x-1.5 text-xs text-muted">
                      <Sparkles className="size-3 text-accent" />
                      Automatisch vergeben – vorher „{doc.title_before}“
                      {canEdit && (
                        <button
                          type="button"
                          className="font-medium text-accent hover:underline"
                          onClick={restoreTitle}
                        >
                          Zurücksetzen
                        </button>
                      )}
                    </p>
                  )}
                </Field>
                <div className={docTypes ? "grid grid-cols-2 gap-3" : ""}>
                  <Field label="Datum">
                    <Input
                      type="date"
                      value={form.doc_date}
                      onChange={(e) => set("doc_date", e.target.value)}
                      disabled={!canEdit}
                    />
                  </Field>
                  {docTypes && (
                    <Field label="Art">
                      <MetaSelect
                        spaceId={doc.space_id}
                        kind="types"
                        items={meta?.types ?? []}
                        value={form.doc_type_id}
                        onChange={(v) => set("doc_type_id", v)}
                        onCreated={reloadMeta}
                        placeholder="–"
                        disabled={!canEdit}
                      />
                    </Field>
                  )}
                </div>
                <Field label="Absender">
                  <MetaSelect
                    spaceId={doc.space_id}
                    kind="correspondents"
                    items={meta?.correspondents ?? []}
                    value={form.correspondent_id}
                    onChange={(v) => set("correspondent_id", v)}
                    onCreated={reloadMeta}
                    placeholder="Unbekannt"
                    disabled={!canEdit}
                  />
                </Field>
                <Field label="Tags">
                  <TagPicker
                    spaceId={doc.space_id}
                    tags={meta?.tags ?? []}
                    value={form.tag_ids}
                    onChange={(v) => set("tag_ids", v)}
                    onCreated={reloadMeta}
                    disabled={!canEdit}
                  />
                </Field>
                {((meta?.paths.length ?? 0) > 0 || data.mirror_path) && (
                  <Field
                    label="Speicherpfad"
                    hint={
                      data.mirror_path ? (
                        <span className="break-all">
                          Im Ablage-Ordner: {data.mirror_path}
                        </span>
                      ) : (
                        "Legt fest, wo die Datei im Ablage-Ordner liegt"
                      )
                    }
                  >
                    <MetaSelect
                      spaceId={doc.space_id}
                      kind="paths"
                      items={meta?.paths ?? []}
                      value={form.storage_path_id}
                      onChange={(v) => set("storage_path_id", v)}
                      onCreated={reloadMeta}
                      placeholder="Standard des Bereichs"
                      disabled={!canEdit}
                    />
                  </Field>
                )}
                <CustomFieldsEditor
                  fields={fields}
                  values={values}
                  canEdit={canEdit}
                  onChange={(v) => {
                    setValues(v);
                    setDirty(true);
                  }}
                />
                {canEdit && (
                  <Button
                    onClick={save}
                    loading={saving}
                    disabled={!dirty}
                    className="w-full"
                  >
                    Speichern
                  </Button>
                )}
              </div>
            )}

            {tab === "content" && (
              <div>
                <div className="flex items-center justify-between gap-2 px-5 pt-4">
                  <p className="text-xs text-muted">
                    {doc.content
                      ? `${doc.content.length.toLocaleString("de-DE")} Zeichen erkannt`
                      : "Kein Text erkannt."}
                  </p>
                  <div className="flex gap-1">
                    {doc.content && (
                      <Button
                        variant="ghost"
                        icon={<Copy className="size-4" />}
                        onClick={() =>
                          copyText(doc.content)
                            .then(() => toast.ok("Text kopiert")).catch(toast.error)
                        }
                      >
                        Kopieren
                      </Button>
                    )}
                    {canEdit && doc.status !== "processing" && (
                      <Button
                        variant="ghost"
                        icon={<RefreshCw className="size-4" />}
                        onClick={reprocess}
                        title="Text neu erkennen"
                      >
                        Neu lesen
                      </Button>
                    )}
                  </div>
                </div>
                <pre className="max-h-[70vh] overflow-auto whitespace-pre-wrap px-5 py-4 text-xs leading-relaxed text-muted">
                  {doc.content || "–"}
                </pre>
              </div>
            )}

            {tab === "meta" && (
              <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-2 px-5 py-4 text-sm">
                {(
                  [
                    ["Dateiname", doc.original_name],
                    ["Dateityp", doc.mime],
                    ["Größe", fmtSize(doc.size)],
                    ["Durchsuchbares PDF", doc.has_archive ? "ja" : "nein"],
                    ["Hinzugefügt", fmtDateTime(doc.added_at)],
                    ["Geändert", fmtDateTime(doc.updated_at)],
                    ["Herkunft", SOURCES[doc.source] ?? doc.source],
                    ["Hinzugefügt von", data.owner ?? "–"],
                    ["Im Ablage-Ordner", data.mirror_path ?? "–"],
                    [
                      "Prüfsumme (SHA-256)",
                      <span key="sha" className="break-all font-mono text-xs">
                        {data.sha256}
                      </span>,
                    ],
                    [
                      "ID",
                      <span key="id" className="break-all font-mono text-xs">
                        {doc.id}
                      </span>,
                    ],
                  ] as [string, React.ReactNode][]
                ).map(([k, v]) => (
                  <div key={k} className="contents">
                    <dt className="text-muted">{k}</dt>
                    <dd className="min-w-0 break-words text-right">{v}</dd>
                  </div>
                ))}
              </dl>
            )}

            {tab === "notes" && (
              <div className="space-y-3 px-5 py-4">
                <Textarea
                  rows={8}
                  value={form.notes}
                  onChange={(e) => set("notes", e.target.value)}
                  disabled={!canEdit}
                  placeholder="z. B. „Original liegt im Ordner Versicherungen“, „mit Steuerberater besprochen“ …"
                />
                <p className="text-xs text-muted">
                  Notizen werden mit durchsucht.
                </p>
                {canEdit && (
                  <Button
                    onClick={save}
                    loading={saving}
                    disabled={!dirty}
                    className="w-full"
                  >
                    Speichern
                  </Button>
                )}
              </div>
            )}

            {tab === "history" && (
              <HistoryTab key={doc.updated_at} docId={doc.id} />
            )}

            {tab === "permissions" && (
              <PermissionsTab
                docId={doc.id}
                spaces={spaces}
                canMove={canEdit}
                spaceId={doc.space_id}
                onMove={moveTo}
              />
            )}
          </Card>

          <Card>
            <CardHeader title="Verknüpft" />
            <div className="space-y-2 px-5 py-4 text-sm">
              {data.contracts.map((c) => (
                <Link
                  key={c.id}
                  to={`/contracts/${c.id}`}
                  className="flex items-center gap-2 hover:text-accent"
                >
                  <Handshake className="size-4 text-muted" /> {c.title}
                </Link>
              ))}
              {data.deadlines.map((f) => (
                <Link
                  key={f.id}
                  to={`/deadlines/${f.id}`}
                  className="flex items-center gap-2 hover:text-accent"
                >
                  <CalendarPlus className="size-4 text-muted" /> {f.title} ·{" "}
                  {fmtDate(f.due_date)}{" "}
                  {f.done_at && <Badge tone="ok">erledigt</Badge>}
                </Link>
              ))}
              {canEdit && (
                <div className="flex flex-wrap gap-2 pt-1">
                  <Button
                    variant="secondary"
                    icon={<CalendarPlus className="size-4" />}
                    onClick={() =>
                      setDeadline({
                        space_id: doc.space_id,
                        document_id: doc.id,
                        title: form.title,
                      })
                    }
                  >
                    Frist eintragen
                  </Button>
                  <Button
                    variant="secondary"
                    icon={<Handshake className="size-4" />}
                    onClick={() => nav(contractUrl())}
                  >
                    Als Vertrag anlegen
                  </Button>
                </div>
              )}
            </div>
          </Card>

          {ex && (
            <Recognized
              ex={ex}
              canEdit={canEdit}
              onDeadline={() =>
                setDeadline({
                  space_id: doc.space_id,
                  document_id: doc.id,
                  title: `${DUE[ex.due_kind ?? "payment"].title}: ${correspondentName || form.title}`,
                  kind: DUE[ex.due_kind ?? "payment"].kind,
                  due_date: ex.due_date,
                  remind_days: ex.due_kind === "objection" ? 7 : 3,
                  notes: [
                    ex.amount_cents ? fmtMoney(ex.amount_cents) : "",
                    ex.iban ? `IBAN ${ex.iban}` : "",
                    ex.invoice_number ? `Rechnung ${ex.invoice_number}` : "",
                  ]
                    .filter(Boolean)
                    .join(" · "),
                })
              }
              onContract={() => nav(contractUrl())}
              onTask={() => {
                const in14 = new Date(Date.now() + 14 * 864e5).toISOString().slice(0, 10);
                setDeadline({
                  space_id: doc.space_id,
                  document_id: doc.id,
                  title: `${ACTION[ex.action ?? "reply"]}: ${correspondentName || form.title}`,
                  kind: "other",
                  due_date: ex.action_date ?? ex.due_date ?? in14,
                  remind_days: ex.action === "appointment" ? 1 : 5,
                  notes: ex.action_hint ? `„${ex.action_hint}“` : "",
                });
              }}
            />
          )}
        </div>
      </div>
      <SignDialog
        doc={modal === "sign" ? { id: doc.id, title: doc.title } : null}
        onClose={() => setModal("")}
        onSent={(id) => nav(`/contracts/signatures?id=${id}`)}
      />
      <ShareDialog
        open={modal === "share"}
        onClose={() => setModal("")}
        documentIds={[doc.id]}
        title={doc.title}
      />
      <SendModal
        open={modal === "send"}
        onClose={() => setModal("")}
        docId={doc.id}
        title={doc.title}
        hasArchive={doc.has_archive}
      />
      <PageEditor
        open={modal === "pages"}
        onClose={() => setModal("")}
        docId={doc.id}
        onSaved={load}
      />
      <NewFieldModal
        open={modal === "field"}
        onClose={() => setModal("")}
        spaceId={doc.space_id}
        onCreated={(f) => {
          reloadFields();
          addField(f);
        }}
      />
      <DeadlineModal
        open={!!deadline}
        onClose={() => setDeadline(null)}
        initial={deadline ?? {}}
        onSaved={() => {
          setDeadline(null);
          load();
        }}
      />
      <div className="nv-doc-bar-space md:hidden" />
    </>
  );
}

const UNIT: Record<string, [string, string]> = {
  days: ["Tag", "Tage"],
  weeks: ["Woche", "Wochen"],
  months: ["Monat", "Monate"],
};
const months = (n: number) =>
  n % 12 === 0
    ? `${n / 12} ${n === 12 ? "Jahr" : "Jahre"}`
    : `${n} ${n === 1 ? "Monat" : "Monate"}`;

/** Automatisch erkannte Angaben mit Vorschlägen per Klick */
function Recognized({
  ex,
  canEdit,
  onDeadline,
  onContract,
  onTask,
}: {
  ex: Extracted;
  canEdit: boolean;
  onDeadline: () => void;
  onContract: () => void;
  onTask: () => void;
}) {
  const toast = useToast();
  const rows: [string, React.ReactNode][] = [];
  if (ex.action)
    rows.push([
      "Zu tun",
      `${ACTION[ex.action] ?? "Antworten"}${ex.action_date ? ` · ${fmtDate(ex.action_date)}` : ""}`,
    ]);
  if (ex.amount_cents)
    rows.push([ex.amount_label || "Betrag", fmtMoney(ex.amount_cents)]);
  if (ex.due_date) rows.push([DUE[ex.due_kind ?? "payment"].label, fmtDate(ex.due_date)]);
  if (ex.paid) rows.push(["Bezahlung", "bezahlt bzw. Lastschrift"]);
  if (ex.iban)
    rows.push([
      "IBAN",
      <button
        key="iban"
        className="inline-flex items-center gap-1 font-mono hover:text-accent"
        title="Kopieren"
        onClick={() =>
          copyText(ex.iban!.replace(/ /g, ""))
            .then(() => toast.ok("IBAN kopiert")).catch(toast.error)
        }
      >
        {ex.iban} <Copy className="size-3" />
      </button>,
    ]);
  if (ex.invoice_number) rows.push(["Rechnungsnummer", ex.invoice_number]);
  if (ex.customer_number) rows.push(["Kundennummer", ex.customer_number]);
  if (ex.contract_number) rows.push(["Vertragsnummer", ex.contract_number]);
  if (ex.start_date) rows.push(["Beginn", fmtDate(ex.start_date)]);
  if (ex.term_months) rows.push(["Laufzeit", months(ex.term_months)]);
  if (ex.notice_value)
    rows.push([
      "Kündigungsfrist",
      `${ex.notice_value} ${UNIT[ex.notice_unit ?? "months"][ex.notice_value === 1 ? 0 : 1]}`,
    ]);
  if (ex.renewal_months)
    rows.push(["Verlängerung", `um ${months(ex.renewal_months)}`]);
  else if (ex.renewal_open) rows.push(["Danach", "jederzeit kündbar"]);
  if (ex.end_date) rows.push(["Vertragsende", fmtDate(ex.end_date)]);
  if (rows.length === 0) return null;
  const contractish = ex.kind === "contract";
  return (
    <Card>
      <CardHeader
        title={
          <span className="flex items-center gap-2">
            <Sparkles className="size-4 text-accent" /> Erkannt
          </span>
        }
        subtitle="Automatisch aus dem Text gelesen – bitte kurz prüfen"
      />
      <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1.5 px-5 py-4 text-sm">
        {rows.map(([k, v]) => (
          <div key={k} className="contents">
            <dt className="text-muted">{k}</dt>
            <dd className="truncate text-right">{v}</dd>
          </div>
        ))}
      </dl>
      {canEdit && (ex.due_date || contractish || ex.action) && (
        <div className="flex flex-wrap gap-2 border-t border-line px-5 py-3">
          {ex.action && (
            <Button
              variant="secondary"
              icon={<CalendarPlus className="size-4" />}
              onClick={onTask}
            >
              Als Aufgabe eintragen
            </Button>
          )}
          {ex.due_date && !ex.action && (
            <Button
              variant="secondary"
              icon={<CalendarPlus className="size-4" />}
              onClick={onDeadline}
            >
              {DUE[ex.due_kind ?? "payment"].button}
            </Button>
          )}
          {contractish && (
            <Button
              variant="secondary"
              icon={<Handshake className="size-4" />}
              onClick={onContract}
            >
              Vertrag mit diesen Angaben anlegen
            </Button>
          )}
        </div>
      )}
    </Card>
  );
}
