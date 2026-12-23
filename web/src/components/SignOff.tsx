import { Link } from 'react-router'
import { FileSignature } from 'lucide-react'
import { useApp } from '../app'
import { Button, Card, Empty } from '../ui'

/** Anzeige, solange das Zusatzmodul „Verträge unterschreiben“ aus ist */
export default function SignOff() {
  const { me } = useApp()
  return (
    <Card>
      <Empty
        icon={<FileSignature className="size-5" />}
        title="Modul nicht eingeschaltet"
        text="Mit „Verträge unterschreiben“ schickst du PDFs an Kunden, die sie direkt am Handy unterschreiben."
        action={
          me.is_admin && (
            <Link to="/settings?tab=features">
              <Button>Einschalten</Button>
            </Link>
          )
        }
      />
    </Card>
  )
}
