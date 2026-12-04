// ---------------------------------------------------------------- Zeitzone
// Uhrzeiten zeigen wir in der Zeitzone des Servers (dort, wo NexoraVault steht), nicht in der
// des Browsers. Hat der Server keine (Docker ohne TZ → UTC), nehmen wir die des Browsers.
let timeZone: string | undefined;

export function setTimeZone(
  tz: string | undefined,
  explicit: boolean | undefined,
) {
  if (!tz || explicit === false) {
    timeZone = undefined;
    return;
  }
  try {
    new Intl.DateTimeFormat("de-DE", { timeZone: tz });
    timeZone = tz;
  } catch {
    timeZone = undefined;
  }
}

export function currentTimeZone(): string {
  return timeZone ?? Intl.DateTimeFormat().resolvedOptions().timeZone;
}

function parts(
  d: string | Date,
  opts: Intl.DateTimeFormatOptions,
): Record<string, string> {
  const date = typeof d === "string" ? new Date(d) : d;
  const out: Record<string, string> = {};
  for (const p of new Intl.DateTimeFormat("de-DE", {
    ...opts,
    timeZone,
  }).formatToParts(date))
    out[p.type] = p.value;
  return out;
}

/** Zeitstempel (mit Uhrzeit) oder reines Datum → „04.12.2026“ */
export function fmtDate(d: string | null | undefined): string {
  if (!d) return "–";
  if (d.length > 10 && d.includes("T")) {
    const p = parts(d, { day: "2-digit", month: "2-digit", year: "numeric" });
    if (p.day) return `${p.day}.${p.month}.${p.year}`;
  }
  const [y, m, day] = d.slice(0, 10).split("-");
  return `${day}.${m}.${y}`;
}

/** Uhrzeit eines Zeitstempels in Server-Zeit → „19:30“ */
export function fmtTime(d: string | null | undefined): string {
  if (!d) return "";
  const p = parts(d, { hour: "2-digit", minute: "2-digit", hourCycle: "h23" });
  return p.hour ? `${p.hour}:${p.minute}` : "";
}

/** „04.12.2026 19:30“ */
export function fmtDateTime(d: string | null | undefined): string {
  if (!d) return "–";
  return `${fmtDate(d)} ${fmtTime(d)}`.trim();
}

/** Aktuelle Stunde in Server-Zeit (für „Guten Morgen“) */
export function nowHour(): number {
  return Number(
    parts(new Date(), { hour: "2-digit", hourCycle: "h23" }).hour ??
      new Date().getHours(),
  );
}

/** Dateityp lesbar: „PDF“, „JPEG“, „PNG“ … */
export function fileKind(mime: string): string {
  if (mime === "application/pdf") return "PDF";
  if (mime === "image/jpeg" || mime === "image/jpg") return "JPEG";
  if (mime === "image/png") return "PNG";
  if (mime === "image/heic" || mime === "image/heif") return "HEIC";
  if (mime === "image/tiff") return "TIFF";
  if (mime.startsWith("image/")) return "Bild";
  if (mime.startsWith("text/")) return "Text";
  if (/officedocument|msword|opendocument/.test(mime)) return "Office";
  return "Andere";
}

export function fmtCount(n: number): string {
  if (n >= 1_000_000)
    return `${(n / 1_000_000).toLocaleString("de-DE", { maximumFractionDigits: 1 })} Mio.`;
  if (n >= 10_000)
    return `${Math.round(n / 1000).toLocaleString("de-DE")} Tsd.`;
  return n.toLocaleString("de-DE");
}

/** „gerade eben“, „vor 3 Std.“, „vor 2 Tagen“ – für Zeitstempel (ISO, UTC) */
export function fmtAgo(d: string | null | undefined): string {
  if (!d) return "–";
  const s = (Date.now() - new Date(d).getTime()) / 1000;
  if (!isFinite(s)) return "–";
  if (s < 90) return "gerade eben";
  if (s < 3600) return `vor ${Math.round(s / 60)} Min.`;
  if (s < 86400) return `vor ${Math.round(s / 3600)} Std.`;
  const days = Math.round(s / 86400);
  return days === 1 ? "gestern" : `vor ${days} Tagen`;
}

export function fmtMoney(cents: number): string {
  return (cents / 100).toLocaleString("de-DE", {
    style: "currency",
    currency: "EUR",
  });
}

export function fmtSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  if (bytes < 1024 ** 3) return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
  return `${(bytes / 1024 ** 3).toFixed(2)} GB`;
}

/** Tage von heute bis zum Datum (negativ = vorbei). */
export function daysUntil(d: string): number {
  const today = new Date();
  today.setHours(0, 0, 0, 0);
  const target = new Date(d.slice(0, 10) + "T00:00:00");
  return Math.round((target.getTime() - today.getTime()) / 86400000);
}

export function relDays(d: string): string {
  const n = daysUntil(d);
  if (n === 0) return "heute";
  if (n === 1) return "morgen";
  if (n === -1) return "gestern";
  if (n < 0) return `vor ${-n} Tagen`;
  if (n < 60) return `in ${n} Tagen`;
  return `in ${Math.round(n / 30)} Monaten`;
}

export const CATEGORIES: Record<string, string> = {
  "strom-gas": "Strom & Gas",
  "internet-telefon": "Internet & Telefon",
  mobilfunk: "Mobilfunk",
  versicherung: "Versicherung",
  streaming: "Streaming",
  software: "Software & Apps",
  fitness: "Fitness & Sport",
  miete: "Miete & Wohnen",
  kredit: "Kredit & Finanzen",
  auto: "Auto & Mobilität",
  zeitung: "Zeitung & Magazine",
  verein: "Verein & Mitgliedschaft",
  sonstiges: "Sonstiges",
};

export const INTERVALS: Record<string, string> = {
  monthly: "monatlich",
  quarterly: "vierteljährlich",
  halfyearly: "halbjährlich",
  yearly: "jährlich",
  once: "einmalig",
  none: "kostenlos",
};

export const DEADLINE_KINDS: Record<string, string> = {
  payment: "Zahlung",
  warranty: "Garantie",
  renewal: "Verlängerung / Ablauf",
  tax: "Steuer & Behörde",
  other: "Sonstiges",
};
