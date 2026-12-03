import { useEffect, useState } from 'react'
import { loadFeatures, type FeatureInfo } from './api'

/** Eingeschaltete Funktionen (null während des Ladens) */
export function useFeatures(): FeatureInfo | null {
  const [f, setF] = useState<FeatureInfo | null>(null)
  useEffect(() => {
    loadFeatures().then(setF).catch(() => {})
  }, [])
  return f
}
