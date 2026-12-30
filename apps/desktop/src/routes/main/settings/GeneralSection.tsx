import { useEffect, useState } from 'react'
import { Input } from '@/components/ui/input'
import { Switch } from '@/components/ui/switch'
import { Segmented } from '@/components/common'
import { useApp, useT } from '@/lib/store'
import type { Language, Theme } from '@/lib/types'
import { KeepAwakeRow } from './KeepAwakeRow'
import { LoginScreenRow } from './LoginScreenRow'
import { Group, Row } from './primitives'
import { useSettings } from './useSetting'

export function GeneralSection() {
  const t = useT()
  const { settings, patch, locked } = useSettings()
  const loginScreen = useApp((s) => s.state?.loginScreen.state === 'on')
  const [name, setName] = useState(settings?.deviceName ?? '')
  useEffect(() => {
    if (settings) setName(settings.deviceName)
  }, [settings?.deviceName])
  if (!settings) return null

  const commitName = () => {
    const v = name.trim()
    if (v && v !== settings.deviceName) void patch({ deviceName: v })
    else setName(settings.deviceName)
  }

  return (
    <>
      <Group footer={t('general.deviceNameHint')}>
        <Row label={t('general.deviceName')} htmlFor="device-name">
          <Input
            id="device-name"
            value={name}
            maxLength={64}
            onChange={(e) => setName(e.target.value)}
            onBlur={commitName}
            onKeyDown={(e) => {
              if (e.key === 'Enter') (e.target as HTMLInputElement).blur()
              if (e.key === 'Escape') {
                e.stopPropagation()
                setName(settings.deviceName)
              }
            }}
            className="w-[220px] text-right focus:text-left"
          />
        </Row>
      </Group>
      <Group>
        <Row
          label={t('general.launchAtLogin')}
          hint={t(loginScreen ? 'general.launchAtLoginNeeded' : 'general.launchAtLoginHint')}
        >
          <Switch
            disabled={locked || (loginScreen && settings.launchAtLogin)}
            checked={settings.launchAtLogin}
            onCheckedChange={(v) => void patch({ launchAtLogin: v })}
            aria-label={t('general.launchAtLogin')}
          />
        </Row>
        <LoginScreenRow locked={locked} />
        <KeepAwakeRow />
        <Row label={t('general.autoUpdate')} hint={t('general.autoUpdateHint')}>
          <Switch
            disabled={locked}
            checked={settings.autoUpdate}
            onCheckedChange={(v) => void patch({ autoUpdate: v })}
            aria-label={t('general.autoUpdate')}
          />
        </Row>
      </Group>
      <Group>
        <Row label={t('general.appearance')}>
          <Segmented<Theme>
            label={t('general.appearance')}
            value={settings.theme}
            onChange={(v) => void patch({ theme: v })}
            options={[
              { value: 'system', label: t('theme.system') },
              { value: 'light', label: t('theme.light') },
              { value: 'dark', label: t('theme.dark') },
            ]}
          />
        </Row>
        <Row label={t('general.language')}>
          <Segmented<Language>
            label={t('general.language')}
            value={settings.language}
            onChange={(v) => void patch({ language: v })}
            options={[
              { value: 'system', label: t('lang.system') },
              { value: 'en', label: 'English' },
              { value: 'de', label: 'Deutsch' },
            ]}
          />
        </Row>
      </Group>
    </>
  )
}
