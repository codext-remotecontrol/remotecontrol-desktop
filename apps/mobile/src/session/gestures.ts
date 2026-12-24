import type { PointerMode } from '@/engine'
import type { MessageKey } from '@/i18n'

type GestureRow = { does: MessageKey; how: MessageKey }

/** docs/MOBILE.md, the ones that matter first. */
export const gestures: Record<PointerMode, GestureRow[]> = {
  trackpad: [
    { does: 'gestures.move', how: 'gestures.oneFinger' },
    { does: 'gestures.click', how: 'gestures.tap' },
    { does: 'gestures.rightClick', how: 'gestures.twoFingerTap' },
    { does: 'gestures.scroll', how: 'gestures.twoFingerMove' },
    { does: 'gestures.drag', how: 'gestures.doubleTapMove' },
    { does: 'gestures.zoom', how: 'gestures.pinch' },
    { does: 'gestures.controls', how: 'gestures.threeFingerTap' },
  ],
  touch: [
    { does: 'gestures.click', how: 'gestures.tapThere' },
    { does: 'gestures.rightClick', how: 'gestures.twoFingerTapOrHold' },
    { does: 'gestures.scroll', how: 'gestures.twoFingerMove' },
    { does: 'gestures.drag', how: 'gestures.holdMove' },
    { does: 'gestures.pan', how: 'gestures.oneFingerZoomed' },
    { does: 'gestures.zoom', how: 'gestures.pinch' },
    { does: 'gestures.controls', how: 'gestures.threeFingerTap' },
  ],
}
