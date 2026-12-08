import { useEffect, useState } from 'react'
import { Link } from 'react-router'
import { ArrowLeft, Link2 } from 'lucide-react'
import { api } from '../api'
import { loadAddresses, ShareList, type ShareLink } from '../components/ShareDialog'
import { Card, confirmAction, Empty, Loading, PageHeader, useToast } from '../ui'

export default function Shares() {
  const toast = useToast()
  const [links, setLinks] = useState<ShareLink[] | null>(null)
  const [addresses, setAddresses] = useState<Awaited<ReturnType<typeof loadAddresses>> | null>(null)
  const load = () =>
    api<ShareLink[]>('/shares')
      .then(setLinks)
      .catch((e) => (toast.error(e), setLinks([])))
  useEffect(() => {
    load()
    loadAddresses().then(setAddresses).catch(() => {})
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])
  const end = async (l: ShareLink) => {
    if (!confirmAction(`Link „${l.title}“ beenden? Wer ihn hat, kommt dann nicht mehr an die Dokumente.`)) return
    try {
      await api(`/shares/${l.id}`, { method: 'DELETE' })
      toast.ok('Link beendet')
      load()
    } catch (e) {
      toast.error(e)
    }
  }
  if (!links) return <Loading />
  const active = links.filter((l) => !l.expired).length
  return (
    <>
      <Link to="/documents" className="mb-3 inline-flex items-center gap-1.5 text-sm text-muted hover:text-fg">
        <ArrowLeft className="size-4" /> Dokumente
      </Link>
      <PageHeader title="Geteilte Links" subtitle={links.length ? `${active} aktiv · abgelaufene verschwinden nach 30 Tagen` : undefined} />
      <Card className="px-5">
        {links.length === 0 ? (
          <Empty icon={<Link2 className="size-5" />} title="Noch nichts geteilt" text="Öffne ein Dokument und wähle „Senden → Teilen-Link“. So bekommt z. B. dein Steuerberater genau diese Dokumente – ohne Konto und nur für eine begrenzte Zeit." />
        ) : (
          <ShareList links={links} addresses={addresses} onEnd={end} />
        )}
      </Card>
    </>
  )
}
