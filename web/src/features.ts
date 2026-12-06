import { useEffect, useState } from "react";
import { loadFeatures, type FeatureInfo, type Features } from "./api";

/** Eingeschaltete Funktionen (null während des Ladens) */
export function useFeatures(): FeatureInfo | null {
  const [f, setF] = useState<FeatureInfo | null>(null);
  useEffect(() => {
    loadFeatures()
      .then(setF)
      .catch(() => {});
  }, []);
  return f;
}

/** Dokumentarten benutzen? (an, bis die Einstellung geladen ist und „aus“ sagt) */
export function useDocTypes(): boolean {
  return useFeatures()?.features.doc_types !== false;
}

/** „zwischen 22 und 6 Uhr oder sobald der Server wenig zu tun hat, spätestens nach 24 Std.“ */
export function ocrPlan(f: Features): string {
  const win =
    f.ocr_from === f.ocr_to
      ? "rund um die Uhr"
      : `zwischen ${f.ocr_from} und ${f.ocr_to} Uhr`;
  const idle = `sobald der Server wenig zu tun hat (unter ${f.ocr_idle_percent} % Auslastung)`;
  const when =
    f.ocr_schedule === "window"
      ? win
      : f.ocr_schedule === "idle"
        ? idle
        : f.ocr_schedule === "window_or_idle"
          ? `${win} oder ${idle}`
          : "sofort";
  return f.ocr_max_wait_hours > 0 && f.ocr_schedule !== "always"
    ? `${when}, spätestens nach ${f.ocr_max_wait_hours} Std.`
    : when;
}
