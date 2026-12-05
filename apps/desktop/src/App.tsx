import { lazy, Suspense, useEffect } from 'react'
import { TooltipProvider } from '@/components/ui/tooltip'
import { Toaster } from '@/components/toast'
import { bootstrap } from '@/lib/store'
import { api } from '@/lib/api'
import { useRoute } from './router'
import { MainWindow } from './routes/main/MainWindow'

const SessionWindow = lazy(() => import('./routes/session/SessionWindow'))
const IncomingPrompt = lazy(() => import('./routes/incoming/IncomingPrompt'))
const HostOverlay = lazy(() => import('./routes/host-overlay/HostOverlay'))

export function App() {
  const route = useRoute()
  useEffect(() => {
    void bootstrap().then(() => requestAnimationFrame(() => void api.uiReady()))
  }, [])
  return (
    <TooltipProvider>
      <Suspense fallback={null}>
        {route.name === 'main' && <MainWindow />}
        {route.name === 'session' && <SessionWindow key={route.id} sessionId={route.id} />}
        {route.name === 'incoming' && <IncomingPrompt key={route.id} requestId={route.id} />}
        {route.name === 'host-overlay' && <HostOverlay />}
      </Suspense>
      {route.name !== 'host-overlay' && <Toaster />}
    </TooltipProvider>
  )
}
