import { useEffect, useState } from 'react'
import { Check, CircleAlert } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Switch } from '@/components/ui/switch'
import { Segmented, Spinner } from '@/components/common'
import { api } from '@/lib/api'
import { useT } from '@/lib/store'
import type { Quality, RelayTestResult } from '@/lib/types'
import { cn } from '@/lib/utils'
import { Group, Row } from './primitives'
import { useSettings } from './useSetting'

const isRelayUrl = (v: string) => /^wss?:\/\/[^\s/]+/i.test(v.trim())

export function ConnectionSection() {
  const t = useT()
  const { settings, patch, locked } = useSettings()
  const [mode, setMode] = useState<'codext' | 'custom'>(settings?.relayUrl ? 'custom' : 'codext')
  const [url, setUrl] = useState(settings?.relayUrl ?? '')
  const [test, setTest] = useState<RelayTestResult | 'testing' | null>(null)
  useEffect(() => {
    setTest(null)
  }, [url])
  if (!settings) return null

  const runTest = async () => {
    if (!isRelayUrl(url)) {
      setTest({ ok: false, error: t('conn.invalidUrl') })
      return
    }
    setTest('testing')
    try {
      setTest(await api.testRelay(url.trim()))
    } catch (e) {
      setTest({ ok: false, error: e instanceof Error ? e.message : String(e) })
    }
  }

  const inUse = settings.relayUrl != null && settings.relayUrl === url.trim()

  const choose = (m: 'codext' | 'custom') => {
    setMode(m)
    if (m === 'codext' && settings.relayUrl) void patch({ relayUrl: null })
  }

  return (
    <>
      <Group title={t('conn.server')}>
        <div role="radiogroup" aria-label={t('conn.server')}>
          <ServerOption
            checked={mode === 'codext'}
            onSelect={() => choose('codext')}
            title={t('conn.codext')}
            hint={t('conn.codextHint')}
          />
          <div className="border-t border-separator">
            <ServerOption
              checked={mode === 'custom'}
              onSelect={() => choose('custom')}
              title={t('conn.custom')}
              hint={t('conn.customHint')}
            />
            {mode === 'custom' && (
              <div className="px-3.5 pb-3 pl-[42px]">
                <div className="flex gap-2">
                  <Input
                    value={url}
                    onChange={(e) => setUrl(e.target.value)}
                    placeholder="wss://relay.example.com"
                    aria-label={t('conn.custom')}
                    aria-invalid={test !== null && test !== 'testing' && !test.ok}
                    onKeyDown={(e) => e.key === 'Enter' && void runTest()}
                    className="flex-1 font-mono text-xs"
                    autoFocus={!settings.relayUrl}
                  />
                  <Button
                    size="default"
                    variant="outline"
                    onClick={() => void runTest()}
                    disabled={!url.trim() || test === 'testing'}
                  >
                    {test === 'testing' ? <Spinner className="size-3.5" /> : null}
                    {t(test === 'testing' ? 'conn.testing' : 'conn.test')}
                  </Button>
                </div>
                <div className="flex min-h-[30px] items-center justify-between gap-2 pt-1.5" aria-live="polite">
                  <span className="text-xs">
                    {test && test !== 'testing' && (
                      <span
                        className={cn(
                          'inline-flex items-center gap-1 font-medium',
                          test.ok ? 'text-success' : 'text-destructive',
                        )}
                      >
                        {test.ok ? (
                          <Check className="size-3.5" strokeWidth={2.5} />
                        ) : (
                          <CircleAlert className="size-3.5" />
                        )}
                        {test.ok
                          ? t('conn.testOk', { ms: test.latencyMs ?? 0 })
                          : t('conn.testFail', { error: test.error ?? '' })}
                      </span>
                    )}
                  </span>
                  {inUse ? (
                    <span className="text-xs font-medium text-muted-foreground">{t('conn.inUse')}</span>
                  ) : (
                    <Button
                      size="sm"
                      disabled={locked || !isRelayUrl(url)}
                      onClick={() => void patch({ relayUrl: url.trim() })}
                    >
                      {t('conn.apply')}
                    </Button>
                  )}
                </div>
              </div>
            )}
          </div>
        </div>
      </Group>
      <Group>
        <Row label={t('conn.direct')} hint={t('conn.directHint')}>
          <Switch
            disabled={locked}
            checked={settings.directConnections}
            onCheckedChange={(v) => void patch({ directConnections: v })}
            aria-label={t('conn.direct')}
          />
        </Row>
      </Group>
      <Group>
        <Row label={t('conn.quality')} hint={t(`quality.${settings.defaultQuality}Hint`)}>
          <Segmented<Quality>
            label={t('conn.quality')}
            value={settings.defaultQuality}
            onChange={(v) => void patch({ defaultQuality: v })}
            options={[
              { value: 'speed', label: t('quality.speed') },
              { value: 'balanced', label: t('quality.balanced') },
              { value: 'quality', label: t('quality.quality') },
            ]}
          />
        </Row>
        <Row label={t('conn.fps')} hint={t('conn.fpsHint')}>
          <Segmented<string>
            label={t('conn.fps')}
            value={String(settings.maxFps)}
            onChange={(v) => void patch({ maxFps: Number(v) })}
            options={[
              { value: '30', label: '30' },
              { value: '60', label: '60' },
              { value: '0', label: t('fps.max') },
            ]}
          />
        </Row>
        <Row label={t('conn.clipboard')}>
          <Switch
            checked={settings.syncClipboard}
            onCheckedChange={(v) => void patch({ syncClipboard: v })}
            aria-label={t('conn.clipboard')}
          />
        </Row>
      </Group>
    </>
  )
}

function ServerOption({
  checked,
  onSelect,
  title,
  hint,
  disabled,
}: {
  disabled?: boolean
  checked: boolean
  onSelect: () => void
  title: string
  hint: string
}) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={checked}
      disabled={disabled}
      onClick={onSelect}
      className="flex w-full items-start gap-3 px-3.5 py-2.5 text-left outline-none focus-visible:bg-accent"
    >
      <span
        className={cn(
          'mt-0.5 inline-flex size-[16px] shrink-0 items-center justify-center rounded-full transition-colors',
          checked ? 'bg-primary' : 'shadow-[inset_0_0_0_1px_var(--input)] bg-card',
        )}
      >
        {checked && <span className="size-[6px] rounded-full bg-white" />}
      </span>
      <span className="min-w-0">
        <span className="block text-sm">{title}</span>
        <span className="block text-xs leading-[16px] text-muted-foreground">{hint}</span>
      </span>
    </button>
  )
}
