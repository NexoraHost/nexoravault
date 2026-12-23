/**
 * Text kopieren. Ohne https (z. B. im Heimnetz, auch in der Handy-App) gibt der Browser
 * `navigator.clipboard` nicht her – dann über ein unsichtbares Textfeld.
 */
export async function copyText(text: string): Promise<void> {
  try {
    if (navigator.clipboard) return await navigator.clipboard.writeText(text)
  } catch {
    /* nicht erlaubt → alter Weg */
  }
  const el = document.createElement('textarea')
  el.value = text
  el.readOnly = true
  el.style.cssText = 'position:fixed;top:0;left:0;opacity:0;font-size:16px'
  document.body.appendChild(el)
  el.select()
  el.setSelectionRange(0, text.length)
  const ok = document.execCommand('copy')
  el.remove()
  if (!ok) throw new Error('Kopieren nicht möglich')
}
