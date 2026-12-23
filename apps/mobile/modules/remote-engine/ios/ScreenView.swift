import ExpoModulesCore
import UIKit

/// Shows a session and turns touches, mice and keyboards into its input. This file has the picture and the props,
/// `ScreenView+Input.swift` the pointer and `ScreenView+Keyboard.swift` the keys.
final class ScreenView: ExpoView {
  struct Obscured: Record {
    @Field var top: Double = 0
    @Field var right: Double = 0
    @Field var bottom: Double = 0
    @Field var left: Double = 0
  }

  let onFirstFrame = EventDispatcher()
  let onModifiersUsed = EventDispatcher()
  let onKeyboardClosed = EventDispatcher()
  let onKeyboardOutside = EventDispatcher()
  let onZoomChange = EventDispatcher()
  let onToggleControls = EventDispatcher()
  let onInteraction = EventDispatcher()

  // MARK: Props

  var sessionId = "" { didSet { if sessionId != oldValue { attach() } } }
  var pointerMode = PointerMode.touch {
    didSet {
      gestures.mode = pointerMode
      gestures.cancel()
      placeCursor()
    }
  }
  var wantsKeyboard = false { didSet { if wantsKeyboard != oldValue { updateFocus() } } }
  /// False while the app is locked: nothing reaches the computer.
  var inputEnabled = true { didSet { if inputEnabled != oldValue { inputEnabledChanged() } } }
  var modifiers: Modifiers = [] {
    didSet {
      // Else the keyboard puts a space before a swiped word, or deletes a whole one: the shortcut would be another.
      if oldValue.isEmpty, !modifiers.isEmpty { typing.forget() }
    }
  }
  var naturalScrolling = true
  var pointerSpeed: CGFloat = 1
  var scrollSpeed: CGFloat = 1
  var haptics = true
  var obscured = UIEdgeInsets.zero { didSet { if obscured != oldValue { layOut(animated: true) } } }

  // MARK: State

  private(set) var session: Session?
  var viewport = Viewport()
  let gestures = TouchGestures()
  let typing = TypingView()
  lazy var keys = HardwareKeyboard { [weak self] code, down in self?.sendKey(code, down: down) }

  /// 0...1 of the shared display.
  var pointer = CGPoint(x: 0.5, y: 0.5)
  var pointerMovedAt: CFTimeInterval = 0
  /// The finger covers the pointer or is about to tap.
  var hidesPointer = false
  var usesMouse = false
  var mouseButtons: UIEvent.ButtonMask = []
  var heldModifiers: Modifiers = []
  var lastTap: (at: CFTimeInterval, location: CGPoint, pointer: CGPoint)?
  var pointerBeforeMove = CGPoint.zero
  var scrollMomentum = CGVector.zero
  var dragLocation: CGPoint?
  /// On the screen, null without one.
  var keyboardFrame = CGRect.null
  var keyboardOutside: CGFloat = 0
  let lightTap = UIImpactFeedbackGenerator(style: .light)
  let mediumTap = UIImpactFeedbackGenerator(style: .medium)

  private var renderer = PictureRenderer()
  private let cursor = CursorLayer()
  private var link: CADisplayLink?
  private var steppedAt: CFTimeInterval = 0
  private var pictureShown = false
  private var renderedWidth: CGFloat = 0
  private var keyboardEdge: CGFloat = 0
  private var reportedZoom: (scale: CGFloat, at: CFTimeInterval) = (1, 0)
  private var devices: PointingDevices?

  required init(appContext: AppContext? = nil) {
    super.init(appContext: appContext)
    clipsToBounds = true
    isMultipleTouchEnabled = true
    cursor.isHidden = true
    layer.addSublayer(cursor)
    addSubview(typing)
    gestures.delegate = self
    let reader = InputReader(gestures: gestures)
    reader.devices = self
    addGestureRecognizer(reader)
    devices = PointingDevices(view: self) { [weak self] at, factor, state in
      self?.trackpadPinched(at: at, factor: factor, state: state)
    }
    devices?.delegate = self
    addInteraction(UIPointerInteraction(delegate: self))
    setUpRenderer()
    setUpKeyboard()
    observeApp()
  }

  override func willMove(toWindow window: UIWindow?) {
    super.willMove(toWindow: window)
    if window == nil {
      letGo()
      EdgeGestures.release(self)
      link?.invalidate()
      link = nil
    }
  }

  override func didMoveToWindow() {
    super.didMoveToWindow()
    guard window != nil else { return }
    EdgeGestures.claim(for: self)
    updateFocus()
    wake()
  }

  // MARK: Session

  private func attach() {
    detach()
    guard let session = Sessions[sessionId] else { return }
    self.session = session
    session.screen = self
    let renderer = renderer
    session.video.setSink { renderer.show($0) }
    if session.video.latest == nil { session.command(["t": "keyframe"]) }
    pointer = session.cursor.state.position ?? pointer
    hostCursorChanged()
  }

  private func detach() {
    guard let session else { return }
    letGo()
    if session.screen === self {
      session.screen = nil
      session.video.setSink(nil)
    }
    self.session = nil
    renderer.layer.removeFromSuperlayer()
    renderer = PictureRenderer()
    pictureShown = false
    setUpRenderer()
  }

  deinit {
    // Another view may show the session by now; it has its own sink then.
    if let session {
      DispatchQueue.main.async {
        if session.screen == nil { session.video.setSink(nil) }
      }
    }
  }

  private func setUpRenderer() {
    renderer.layer.isHidden = true
    layer.insertSublayer(renderer.layer, at: 0)
    renderer.drawn = { [weak self, weak renderer] size in
      guard let self, renderer === self.renderer else { return }
      self.drawn(size)
    }
    renderer.woke = { [weak self] in self?.wake() }
  }

  private func drawn(_ size: CGSize) {
    viewport.setPicture(size)
    place()
    guard !pictureShown else { return }
    pictureShown = true
    renderer.layer.isHidden = false
    placeCursor()
    onFirstFrame()
  }

  // MARK: App lifecycle

  private func observeApp() {
    let center = NotificationCenter.default
    center.addObserver(self, selector: #selector(resigned), name: UIApplication.willResignActiveNotification, object: nil)
    center.addObserver(
      self, selector: #selector(hidden), name: UIApplication.didEnterBackgroundNotification, object: nil)
    center.addObserver(
      self, selector: #selector(shown), name: UIApplication.willEnterForegroundNotification, object: nil)
  }

  @objc private func resigned() { letGo() }

  @objc private func hidden() { renderer.suspend() }

  @objc private func shown() {
    renderer.resume()
    wake()
  }

  // MARK: Layout

  override func layoutSubviews() {
    super.layoutSubviews()
    layOut(animated: false)
    measureKeyboard()
  }

  private func layOut(animated: Bool) {
    let area = bounds.inset(by: obscured)
    guard area.width > 0, area.height > 0 else { return }
    let landscape = bounds.width > bounds.height
    // A keyboard leaves little height in landscape. The picture stays as large as it was and shows the part with the
    // pointer.
    let keyboardMoved = animated && landscape && abs(obscured.bottom - keyboardEdge) > 100
    keyboardEdge = obscured.bottom
    viewport.setArea(
      area, sitsOnTop: !landscape, keepsSize: keyboardMoved, visible: pointer, animated: animated && window != nil)
    place()
    if viewport.isMoving { wake() }
  }

  func place() {
    guard viewport.isReady else { return }
    let layer = renderer.layer
    let scale = window?.screen.scale ?? traitCollection.displayScale
    var frame = viewport.frame
    CATransaction.begin()
    // Inside a rotation the picture turns along with everything else.
    let rotation = UIView.inheritedAnimationDuration
    if rotation > 0, pictureShown {
      CATransaction.setAnimationDuration(rotation)
      CATransaction.setAnimationTimingFunction(CAMediaTimingFunction(name: .easeInEaseOut))
    } else {
      CATransaction.setDisableActions(true)
    }
    if viewport.isMoving || gestures.isActive, layer.bounds.width > 0 {
      layer.position = CGPoint(x: frame.midX, y: frame.midY)
      layer.transform = CATransform3DMakeScale(frame.width / layer.bounds.width, frame.height / layer.bounds.height, 1)
      // Zooming in: sharper before the fingers lift.
      if frame.width * scale > renderedWidth * 1.3 { render(at: frame.size, scale) }
    } else {
      // At rest one drawn pixel is one of the screen.
      func aligned(_ v: CGFloat) -> CGFloat { (v * scale).rounded() / scale }
      frame = CGRect(
        x: aligned(frame.minX), y: aligned(frame.minY), width: aligned(frame.width), height: aligned(frame.height))
      layer.transform = CATransform3DIdentity
      layer.frame = frame
      render(at: frame.size, scale)
    }
    placeCursorLayer()
    CATransaction.commit()
    reportZoom()
  }

  private func render(at size: CGSize, _ scale: CGFloat) {
    renderedWidth = size.width * scale
    renderer.setDisplaySize(CGSize(width: size.width * scale, height: size.height * scale))
  }

  func resetZoom() {
    viewport.reset()
    wake()
  }

  private func reportZoom() {
    let zoom = viewport.zoom
    let now = CACurrentMediaTime()
    guard abs(zoom - reportedZoom.scale) > 0.005 else { return }
    let settled = !viewport.isMoving && !gestures.isActive
    guard settled || now - reportedZoom.at > 0.1 else { return }
    reportedZoom = (zoom, now)
    onZoomChange(["scale": zoom])
  }

  // MARK: Pointer

  func hostCursorChanged() {
    guard let state = session?.cursor.state else { return }
    cursor.set(state.shape)
    if let position = state.position, CACurrentMediaTime() - pointerMovedAt > 0.25, !gestures.isActive {
      pointer = position
      if pointerMode == .trackpad, viewport.follow(position) {
        place()
        return
      }
    }
    placeCursor()
  }

  func placeCursor() {
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    placeCursorLayer()
    CATransaction.commit()
  }

  private func placeCursorLayer() {
    let state = session?.cursor.state
    let needed = pointerMode == .trackpad || usesMouse
    let shown = needed || (state?.visible == true && state?.position != nil && !hidesPointer)
    cursor.isHidden = !pictureShown || !viewport.isReady || !shown
    guard !cursor.isHidden else { return }
    let width = session?.display?.width ?? viewport.picture.width
    cursor.place(at: viewport.location(of: pointer), scale: viewport.frame.width / width)
  }

  // MARK: Motion

  /// Runs `step` for every frame of the screen until nothing moves. It also keeps a fast screen at its full rate
  /// while pictures come, so that each is shown sooner.
  func wake() {
    guard window != nil else { return }
    if link == nil {
      let link = CADisplayLink(target: FrameTarget(self), selector: #selector(FrameTarget.step))
      link.preferredFrameRateRange = CAFrameRateRange(minimum: 80, maximum: 120, preferred: 120)
      link.add(to: .main, forMode: .common)
      self.link = link
    } else if link?.isPaused == true {
      link?.isPaused = false
    } else {
      return
    }
    steppedAt = CACurrentMediaTime()
  }

  fileprivate func step(_ link: CADisplayLink) {
    let now = CACurrentMediaTime()
    let dt = CGFloat(min(max(now - steppedAt, 0.001), 0.05))
    steppedAt = now
    if viewport.isMoving {
      viewport.step(dt)
      place()
    }
    let scrolls = stepScroll(dt)
    let drags = stepDrag(dt)
    if !viewport.isMoving, !scrolls, !drags, !renderer.isAwake(at: now) { link.isPaused = true }
  }
}

/// A display link keeps its target alive, which must not be the view.
private final class FrameTarget: NSObject {
  private weak var view: ScreenView?
  init(_ view: ScreenView) { self.view = view }

  @MainActor @objc func step(_ link: CADisplayLink) {
    if let view { view.step(link) } else { link.invalidate() }
  }
}
