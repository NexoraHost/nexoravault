import { Component, lazy, type ComponentType, type ReactNode } from 'react'
import { useLocation } from 'react-router'
import { RefreshCw } from 'lucide-react'
import { Button } from './ui'

const KEY = 'nv-reload'

/**
 * Seite erst beim Öffnen laden. Nach einem Update kennt ein noch offener Tab nur die alten
 * Dateinamen, und die gibt es auf dem Server nicht mehr: Dann die App einmal neu laden – die
 * Adresse stimmt schon, man landet also auf der gewünschten Seite. Hilft das nicht (oder ist der
 * Server nicht erreichbar), zeigt [PageError], was los ist, statt einer leeren Seite.
 */
export function lazyPage<T extends ComponentType>(load: () => Promise<{ default: T }>) {
  return lazy(async () => {
    try {
      return await load()
    } catch (e) {
      const reachable = await fetch('/', { cache: 'no-store' }).then((r) => r.ok, () => false)
      if (!reachable || !mayReload()) throw e
      location.reload()
      return await new Promise<never>(() => {}) // Ladeanzeige bleibt stehen, bis neu geladen ist
    }
  })
}

/** Höchstens einmal pro Minute, damit nie eine Endlosschleife entsteht */
function mayReload() {
  try {
    if (Date.now() - Number(sessionStorage.getItem(KEY) ?? 0) < 60_000) return false
    sessionStorage.setItem(KEY, String(Date.now()))
    return true
  } catch {
    return false
  }
}

/** Fängt Fehler einer Seite ab; das Menü bleibt bedienbar, und die nächste Seite geht wieder. */
export function PageError({ children }: { children: ReactNode }) {
  return <Boundary path={useLocation().pathname}>{children}</Boundary>
}

class Boundary extends Component<{ path: string; children: ReactNode }, { failed: boolean }> {
  state = { failed: false }
  static getDerivedStateFromError() {
    return { failed: true }
  }
  componentDidUpdate(before: { path: string }) {
    if (this.state.failed && before.path !== this.props.path) this.setState({ failed: false })
  }
  render() {
    if (!this.state.failed) return this.props.children
    return (
      <div className="mx-auto max-w-md py-16 text-center">
        <h1 className="text-lg font-semibold">Diese Seite ließ sich nicht öffnen</h1>
        <p className="mt-2 text-sm text-muted">Vielleicht gab es gerade ein Update, oder die Verbindung zum Server ist weg. Meistens hilft neu laden.</p>
        <Button className="mt-5" icon={<RefreshCw className="size-4" />} onClick={() => location.reload()}>
          Neu laden
        </Button>
      </div>
    )
  }
}
