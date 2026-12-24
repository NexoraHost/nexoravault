// Angefangene Texte in diesem Browser-Tab, je Nutzer getrennt.
const PREFIX = 'nv-vorlage-'

export const draftKeyOf = (user: string, id: string | undefined) => `${PREFIX}${user}-${id ?? 'neu'}`

/** Entwürfe löschen – alle (Abmelden) oder nur die anderer Nutzer. */
export function dropDrafts(keepUser?: string) {
  try {
    for (const k of Object.keys(sessionStorage)) if (k.startsWith(PREFIX) && !(keepUser && k.startsWith(`${PREFIX}${keepUser}-`))) sessionStorage.removeItem(k)
  } catch {
    /* kein Speicher */
  }
}
