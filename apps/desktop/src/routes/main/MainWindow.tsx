import { useEffect, useState } from 'react'
import { FlaskConical } from 'lucide-react'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Button } from '@/components/ui/button'
import { Segmented } from '@/components/common'
import { toast } from '@/components/toast'
import { api } from '@/lib/api'
import { useApp, useT } from '@/lib/store'
import { startUpdateChecks } from '@/lib/updater'
import { setWindowTitle } from '@/lib/platform'
import { isTauri } from '@/lib/transport'
import type { DebugAction } from '@/lib/types'
import { Header } from './Header'
import { ThisComputer } from './ThisComputer'
import { PermissionCard, usePermissionsNeeded } from './PermissionCard'
import { LoginScreenCard } from './LoginScreenCard'
import { ConnectCard } from './ConnectCard'
import { Devices } from './Devices'
import { History } from './History'
import { SettingsSheet, type SettingsTab } from './settings/SettingsSheet'

type MainView = 'devices' | 'history'
const VIEW_KEY = 'rc.mainView'

function initialSettings(): SettingsTab | null {
  const v = new URLSearchParams(window.location.search).get('settings')
  return v === 'general' || v === 'security' || v === 'connection' || v === 'about' ? v : null
}

function initialView(): MainView {
  const v = new URLSearchParams(window.location.search).get('view') ?? sessionStorage.getItem(VIEW_KEY)
  return v === 'history' ? 'history' : 'devices'
}

export function MainWindow() {
  const t = useT()
  const loadError = useApp((s) => s.loadError)
  const [settingsTab, setSettingsTab] = useState<SettingsTab>(() => initialSettings() ?? 'general')
  const [settingsOpen, setSettingsOpen] = useState(() => initialSettings() != null)
  const permsNeeded = usePermissionsNeeded()
  const [permDismissed, setPermDismissed] = useState(() => sessionStorage.getItem('rc.permDismissed') === '1')
  const permVisible = permsNeeded && !permDismissed
  const [devMenu, setDevMenu] = useState(() => !isTauri && new URLSearchParams(window.location.search).has('dev'))
  const [view, setView] = useState<MainView>(initialView)

  useEffect(() => {
    void setWindowTitle('RemoteControl')
    startUpdateChecks()
  }, [])

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const mod = e.metaKey || e.ctrlKey
      if (mod && e.key === ',') {
        e.preventDefault()
        setSettingsTab('general')
        setSettingsOpen(true)
      }
      if (mod && e.shiftKey && e.code === 'KeyD') {
        e.preventDefault()
        setDevMenu((v) => !v)
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  return (
    <div className="flex h-full flex-col">
      <Header
        onOpenSettings={() => {
          setSettingsTab('general')
          setSettingsOpen(true)
        }}
      />
      {loadError ? (
        <div className="flex flex-1 items-center justify-center p-8 text-center">
          <div>
            <p className="text-sm font-semibold">{t('main.loadError')}</p>
            <p className="mt-1 max-w-sm text-xs text-muted-foreground">{loadError}</p>
          </div>
        </div>
      ) : (
        <main className="grid min-h-0 flex-1 grid-cols-[300px_minmax(0,1fr)] gap-5 px-5 pb-5">
          <div className="min-h-0 overflow-y-auto pr-0.5">
            <ThisComputer showHint={!permVisible} />
            <PermissionCard
              visible={permVisible}
              onDismiss={() => {
                sessionStorage.setItem('rc.permDismissed', '1')
                setPermDismissed(true)
              }}
            />
            <LoginScreenCard allowed={!permsNeeded} />
          </div>
          <div className="flex min-h-0 flex-col gap-4">
            <ConnectCard />
            <DevicesOrHistory view={view} onChange={setView} />
          </div>
        </main>
      )}
      <SettingsSheet open={settingsOpen} onOpenChange={setSettingsOpen} initialTab={settingsTab} />
      {devMenu && <DevMenu t={t} />}
    </div>
  )
}

function DevicesOrHistory({ view, onChange }: { view: MainView; onChange: (v: MainView) => void }) {
  const t = useT()
  const switcher = (
    <Segmented
      size="sm"
      value={view}
      onChange={(v) => {
        sessionStorage.setItem(VIEW_KEY, v)
        onChange(v)
      }}
      label={t('main.view')}
      options={[
        { value: 'devices', label: t('devices.title') },
        { value: 'history', label: t('history.title') },
      ]}
    />
  )
  return view === 'history' ? <History switcher={switcher} /> : <Devices switcher={switcher} />
}

function DevMenu({ t }: { t: ReturnType<typeof useT> }) {
  const run = (a: DebugAction) => void api.debugAction(a).catch((e) => toast(String(e?.message ?? e), 'error'))
  return (
    <div className="fixed bottom-4 left-4 z-30">
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button size="icon-sm" variant="outline" aria-label={t('dev.title')}>
            <FlaskConical />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent side="top" align="start" className="min-w-[230px]">
          <DropdownMenuLabel className="text-xs text-muted-foreground">{t('dev.title')}</DropdownMenuLabel>
          <DropdownMenuItem onSelect={() => run('incoming')}>{t('dev.incoming')}</DropdownMenuItem>
          <DropdownMenuItem onSelect={() => run('host-session')}>{t('dev.hostSession')}</DropdownMenuItem>
          <DropdownMenuItem onSelect={() => run('relay-offline')}>{t('dev.relayOffline')}</DropdownMenuItem>
          <DropdownMenuItem onSelect={() => run('relay-online')}>{t('dev.relayOnline')}</DropdownMenuItem>
          <DropdownMenuItem onSelect={() => run('permissions-denied')}>{t('dev.permissions')}</DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  )
}
