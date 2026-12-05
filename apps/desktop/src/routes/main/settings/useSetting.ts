import { toast } from '@/components/toast'
import { useApp, useT } from '@/lib/store'
import type { Settings } from '@/lib/types'

export function useSettings() {
  const settings = useApp((s) => s.settings)
  const patchSettings = useApp((s) => s.patchSettings)
  const t = useT()
  const patch = async (p: Partial<Settings>) => {
    try {
      await patchSettings(p)
    } catch (e) {
      toast(t('settings.saveError', { message: e instanceof Error ? e.message : String(e) }), 'error')
    }
  }
  const locked = useApp((s) => (s.state?.hostSessions.length ?? 0) > 0)
  return { settings, patch, locked }
}
