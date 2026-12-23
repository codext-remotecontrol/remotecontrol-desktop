import UIKit

/// What gestures and pointing devices do on the computer.
extension ScreenView: TouchGesturesDelegate, PointingDeviceDelegate, UIPointerInteractionDelegate {
  private enum Feel {
    /// A tap this close to the last one is meant for the same spot, so the computer sees a double click.
    static let doubleTap = (seconds: 0.4, distance: CGFloat(20))
    /// How far beside the picture a finger still means its edge.
    static let edge: CGFloat = 24
    static let dragEdge: CGFloat = 44
    static let dragEdgeSpeed: CGFloat = 600
  }

  // MARK: Sending

  func movePointer(to p: CGPoint) {
    pointer = p
    pointerMovedAt = CACurrentMediaTime()
    session?.move(p)
  }

  private func press(_ button: MouseButton) {
    typing.forget()
    heldModifiers = modifiers
    for code in heldModifiers.codes { session?.key(code, down: true) }
    session?.button(button, down: true)
  }

  private func release(_ button: MouseButton) {
    session?.button(button, down: false)
    releaseModifiers()
  }

  private func releaseModifiers() {
    guard !heldModifiers.isEmpty else { return }
    for code in heldModifiers.codes.reversed() { session?.key(code, down: false) }
    heldModifiers = []
    onModifiersUsed()
  }

  private func click(_ button: MouseButton) {
    press(button)
    release(button)
    pointerMovedAt = CACurrentMediaTime()
  }

  private func feel(_ generator: UIImpactFeedbackGenerator) {
    if haptics { generator.impactOccurred() }
  }

  func inputEnabledChanged() {
    for r in gestureRecognizers ?? [] { r.isEnabled = inputEnabled }
    if !inputEnabled {
      letGo()
      session?.releaseAll()
      viewport.release()
      place()
    }
    updateFocus()
  }

  /// Ends whatever is held: the app goes away, the view disappears or shows something else.
  func letGo() {
    gestures.cancel()
    scrollMomentum = .zero
    dragLocation = nil
    let holding = keys.hasPressedKeys || !mouseButtons.isEmpty
    keys.reset()
    mouseButtons = []
    if holding { session?.releaseAll() }
  }

  // MARK: Fingers

  func touchesBegan() -> Bool {
    takeFocus()
    usesMouse = false
    hidesPointer = pointerMode == .touch
    placeCursor()
    if haptics {
      lightTap.prepare()
      mediumTap.prepare()
    }
    onInteraction(["active": true])
    let scrolled = hypot(scrollMomentum.dx, scrollMomentum.dy) > 100
    scrollMomentum = .zero
    let glided = viewport.stop()
    return scrolled || glided
  }

  func touchesEnded() {
    viewport.release()
    place()
    wake()
    onInteraction(["active": false])
    guard hidesPointer else { return }
    // Until the computer has moved its pointer to the tap.
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { [weak self] in
      guard let self, !self.gestures.isActive else { return }
      self.hidesPointer = false
      self.placeCursor()
    }
  }

  func tapped(at p: CGPoint) {
    guard aim(at: p, snapping: true) else { return }
    click(.left)
    feel(lightTap)
  }

  func secondaryTapped(at p: CGPoint) {
    guard aim(at: p) else { return }
    click(.right)
    feel(mediumTap)
  }

  func threeFingersTapped() {
    onToggleControls()
  }

  func longPressed() {
    feel(mediumTap)
  }

  /// In touch mode the pointer goes where the finger is. False beside the picture.
  private func aim(at p: CGPoint, snapping: Bool = false) -> Bool {
    guard viewport.isReady else { return false }
    guard pointerMode == .touch else { return true }
    guard viewport.frame.insetBy(dx: -Feel.edge, dy: -Feel.edge).contains(p) else { return false }
    let now = CACurrentMediaTime()
    if snapping, let last = lastTap, now - last.at < Feel.doubleTap.seconds,
      hypot(p.x - last.location.x, p.y - last.location.y) < Feel.doubleTap.distance
    {
      lastTap?.at = now
      movePointer(to: last.pointer)
    } else {
      movePointer(to: viewport.normalized(p))
      lastTap = (now, p, pointer)
    }
    return true
  }

  private var pansPicture: Bool { pointerMode == .touch && viewport.isZoomed }

  func moveBegan(at p: CGPoint) {
    pointerBeforeMove = pointer
    if pointerMode == .touch, !pansPicture {
      hidesPointer = false
      point(at: p)
    }
  }

  func moved(to p: CGPoint, by d: CGVector, seconds: TimeInterval) {
    if pansPicture {
      viewport.pan(by: d)
      place()
    } else {
      steer(to: p, by: d, seconds)
    }
  }

  func moveEnded(velocity: CGVector?) {
    guard pansPicture else { return }
    viewport.release(velocity: velocity ?? .zero)
    wake()
  }

  func moveUndone() {
    if pansPicture {
      viewport.release()
    } else {
      movePointer(to: pointerBeforeMove)
      placeCursor()
    }
  }

  func dragBegan(at p: CGPoint) {
    guard aim(at: p) else { return }
    hidesPointer = false
    press(.left)
    if pointerMode == .trackpad { feel(mediumTap) }
    dragLocation = p
    placeCursor()
    wake()
  }

  func dragged(to p: CGPoint, by d: CGVector, seconds: TimeInterval) {
    guard dragLocation != nil else { return }
    dragLocation = p
    steer(to: p, by: d, seconds)
  }

  func dragEnded() {
    guard dragLocation != nil else { return }
    dragLocation = nil
    release(.left)
  }

  private func steer(to p: CGPoint, by d: CGVector, _ seconds: TimeInterval) {
    if pointerMode == .touch { return point(at: p) }
    let frame = viewport.frame
    guard frame.width > 0, frame.height > 0 else { return }
    let speed = hypot(d.dx, d.dy) / CGFloat(max(seconds, 0.004))
    // Slow fingers aim, fast ones cross the screen.
    let gain = (0.55 + 2 * (1 - exp(-speed / 900))) * pointerSpeed
    movePointer(
      to: CGPoint(
        x: (pointer.x + d.dx * gain / frame.width).clamped(0, 1),
        y: (pointer.y + d.dy * gain / frame.height).clamped(0, 1)))
    if viewport.follow(pointer) { place() } else { placeCursor() }
  }

  private func point(at p: CGPoint) {
    movePointer(to: viewport.normalized(p))
    placeCursor()
  }

  /// Dragging to the edge of a zoomed picture in touch mode moves the picture on.
  func stepDrag(_ dt: CGFloat) -> Bool {
    guard let p = dragLocation else { return false }
    guard pansPicture else { return true }
    let safe = viewport.area.insetBy(dx: Feel.dragEdge, dy: Feel.dragEdge)
    let over = CGVector(dx: p.x.clamped(safe.minX, safe.maxX) - p.x, dy: p.y.clamped(safe.minY, safe.maxY) - p.y)
    guard over.dx != 0 || over.dy != 0 else { return true }
    let step = dt * Feel.dragEdgeSpeed / Feel.dragEdge
    if viewport.shift(by: CGVector(dx: over.dx * step, dy: over.dy * step)) {
      movePointer(to: viewport.normalized(p))
      place()
    }
    return true
  }

  // MARK: Scrolling

  /// Wheel pixels per point of finger movement. In touch mode the page sticks to the finger.
  private var wheelGain: CGFloat {
    guard pointerMode == .touch, viewport.isReady else { return 2 * scrollSpeed }
    let display = session?.display ?? (viewport.picture.width, 1)
    return (display.width / display.scale / viewport.frame.width).clamped(1, 6) * scrollSpeed
  }

  private func scroll(by d: CGVector, natural: Bool) {
    let gain = natural ? -wheelGain : wheelGain
    session?.wheel(CGVector(dx: d.dx * gain, dy: d.dy * gain))
  }

  /// The computer scrolls what is under its pointer.
  func scrollBegan(at p: CGPoint) {
    if pointerMode == .touch { _ = aim(at: p) }
  }

  func scrolled(by d: CGVector) {
    scroll(by: d, natural: naturalScrolling)
  }

  func scrollEnded(velocity: CGVector) {
    let gain = naturalScrolling ? -wheelGain : wheelGain
    startMomentum(CGVector(dx: velocity.dx * gain, dy: velocity.dy * gain))
  }

  private func startMomentum(_ v: CGVector) {
    guard hypot(v.dx, v.dy) > 100 else { return }
    scrollMomentum = v
    wake()
  }

  func stepScroll(_ dt: CGFloat) -> Bool {
    guard scrollMomentum != .zero else { return false }
    let decay = pow(0.998, dt * 1000)
    let seconds = (decay - 1) / (1000 * log(0.998))
    session?.wheel(CGVector(dx: scrollMomentum.dx * seconds, dy: scrollMomentum.dy * seconds))
    scrollMomentum = CGVector(dx: scrollMomentum.dx * decay, dy: scrollMomentum.dy * decay)
    if hypot(scrollMomentum.dx, scrollMomentum.dy) < 20 { scrollMomentum = .zero }
    return scrollMomentum != .zero
  }

  // MARK: Zoom

  func pinched(from: CGPoint, to: CGPoint, factor: CGFloat) {
    if pointerMode == .trackpad {
      let at = viewport.location(of: pointer)
      viewport.pinch(from: at, to: at, factor: factor)
    } else {
      viewport.pinch(from: from, to: to, factor: factor)
    }
    place()
  }

  func pinchEnded() {
    viewport.release()
    wake()
  }

  func trackpadPinched(at p: CGPoint, factor: CGFloat, state: UIGestureRecognizer.State) {
    switch state {
    case .began, .changed: pinched(from: p, to: p, factor: factor)
    default: pinchEnded()
    }
  }

  // MARK: Mouse and trackpad

  func hovered(at p: CGPoint) {
    guard mouseButtons.isEmpty else { return }
    let inside = viewport.frame.contains(p)
    usesMouse = inside
    if inside { movePointer(to: viewport.normalized(p)) }
    placeCursor()
  }

  func hoverEnded() {
    guard mouseButtons.isEmpty else { return }
    usesMouse = false
    placeCursor()
  }

  func mouse(at p: CGPoint, buttons: UIEvent.ButtonMask) {
    let pressed = mouseButtons
    if pressed.isEmpty {
      guard !buttons.isEmpty, viewport.frame.contains(p) else { return }
      takeFocus()
      onInteraction(["active": true])
    }
    usesMouse = true
    movePointer(to: viewport.normalized(p))
    placeCursor()
    for (mask, button) in Self.mouseButtonMasks where pressed.contains(mask) != buttons.contains(mask) {
      if buttons.contains(mask) { press(button) } else { release(button) }
    }
    mouseButtons = buttons
    if buttons.isEmpty { onInteraction(["active": false]) }
  }

  private static let mouseButtonMasks: [(UIEvent.ButtonMask, MouseButton)] = [
    (.primary, .left), (.secondary, .right), (.button(3), .middle), (.button(4), .back), (.button(5), .forward),
  ]

  /// iPadOS has applied its own scroll direction already.
  func wheelTurned(by d: CGVector) {
    scrollMomentum = .zero
    scroll(by: d, natural: true)
  }

  func wheelReleased(velocity v: CGVector) {
    startMomentum(CGVector(dx: -v.dx * wheelGain, dy: -v.dy * wheelGain))
  }

  func pointerInteraction(
    _: UIPointerInteraction, regionFor request: UIPointerRegionRequest, defaultRegion: UIPointerRegion
  ) -> UIPointerRegion? {
    viewport.frame.contains(request.location) ? UIPointerRegion(rect: viewport.frame) : nil
  }

  func pointerInteraction(_: UIPointerInteraction, styleFor _: UIPointerRegion) -> UIPointerStyle? {
    .hidden()
  }
}
