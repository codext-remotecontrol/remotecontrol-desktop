import { ExternalLink } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { LogoMark, Spinner } from '@/components/common'
import { useApp, useT } from '@/lib/store'
import { checkForUpdates, installUpdate, useUpdater } from '@/lib/updater'
import { openUrl } from '@/lib/platform'

const REPO = 'https://github.com/codext-remotecontrol/remotecontrol-desktop'
const SITE = 'https://codext.de/remotecontrol'

export function AboutSection() {
  const t = useT()
  const version = useApp((s) => s.state?.version ?? '2.0.0')
  const phase = useUpdater((s) => s.phase)
  const next = useUpdater((s) => s.version)
  const progress = useUpdater((s) => s.progress)

  let status: string | null = null
  if (phase === 'up-to-date') status = t('about.upToDate')
  if (phase === 'available' && next) status = t('about.available', { version: next })
  if (phase === 'error') status = t('about.checkFailed')

  return (
    <div className="flex min-h-full flex-col items-center pt-6 pb-4 text-center">
      <LogoMark className="size-[72px]" />
      <h3 className="mt-4 text-xl font-semibold tracking-[-0.01em]">RemoteControl</h3>
      <p className="mt-0.5 text-sm text-muted-foreground tabular">{t('about.version', { version })}</p>
      <p className="mt-2 text-sm text-foreground/80">{t('about.tagline')}</p>
      <div className="mt-5 flex items-center gap-2">
        {phase === 'available' ? (
          <Button onClick={() => void installUpdate()}>{t('about.install')}</Button>
        ) : (
          <Button
            variant="outline"
            onClick={() => void checkForUpdates()}
            disabled={phase === 'checking' || phase === 'downloading' || phase === 'installing'}
          >
            {phase === 'checking' || phase === 'downloading' ? <Spinner className="size-3.5" /> : null}
            {phase === 'downloading'
              ? `${Math.round((progress ?? 0) * 100)} %`
              : t(phase === 'checking' ? 'about.checking' : 'about.check')}
          </Button>
        )}
      </div>
      <p className="mt-2 h-4 text-xs text-muted-foreground" aria-live="polite">
        {status}
      </p>
      <div className="mt-auto flex items-center gap-1 pt-8">
        <Button variant="link" size="sm" onClick={() => void openUrl(REPO)}>
          {t('about.source')}
          <ExternalLink className="size-3" />
        </Button>
        <span className="text-tertiary">·</span>
        <Button variant="link" size="sm" onClick={() => void openUrl(SITE)}>
          {t('about.website')}
          <ExternalLink className="size-3" />
        </Button>
      </div>
      <p className="mt-1 text-[11px] text-muted-foreground">{t('about.license')}</p>
    </div>
  )
}
