import UIKit

@MainActor
protocol PointingDeviceDelegate: AnyObject {
  func hovered(at p: CGPoint)
  func hoverEnded()
  func mouse(at p: CGPoint, buttons: UIEvent.ButtonMask)
  func wheelTurned(by d: CGVector)
  func wheelReleased(velocity: CGVector)
}

/// Hands every raw touch on: fingers and Pencil to `gestures`, mouse and trackpad to `devices`. It is a recognizer,
/// not `touchesBegan` of the view, so that it wins against swipe-back and scroll views around the screen.
final class InputReader: UIGestureRecognizer {
  let gestures: TouchGestures
  weak var devices: PointingDeviceDelegate?
  private var active = Set<UITouch>()

  init(gestures: TouchGestures) {
    self.gestures = gestures
    super.init(target: nil, action: nil)
    cancelsTouchesInView = false
    delaysTouchesEnded = false
  }

  override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
    active.formUnion(touches)
    if state == .possible { state = .began }
    mouse(touches, event, up: false)
    gestures.began(fingers(touches), at: event.timestamp)
  }

  override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent) {
    if state == .began || state == .changed { state = .changed }
    mouse(touches, event, up: false)
    gestures.moved(fingers(touches), at: event.timestamp)
  }

  override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent) {
    mouse(touches, event, up: true)
    gestures.ended(fingers(touches).map(\.id), at: event.timestamp)
    lift(touches, .ended)
  }

  override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent) {
    mouse(touches, event, up: true)
    if touches.contains(where: { $0.type != .indirectPointer }) { gestures.cancel() }
    lift(touches, .cancelled)
  }

  private func lift(_ touches: Set<UITouch>, _ end: State) {
    active.subtract(touches)
    if active.isEmpty { state = end }
  }

  override func reset() {
    active = []
    gestures.cancel()
  }

  private func fingers(_ touches: Set<UITouch>) -> [TouchGestures.Touch] {
    touches.filter { $0.type != .indirectPointer }.map {
      TouchGestures.Touch(id: ObjectIdentifier($0).hashValue, location: $0.preciseLocation(in: view))
    }
  }

  private func mouse(_ touches: Set<UITouch>, _ event: UIEvent, up: Bool) {
    guard let touch = touches.first(where: { $0.type == .indirectPointer }) else { return }
    devices?.mouse(at: touch.location(in: view), buttons: up ? [] : event.buttonMask)
  }
}

/// Hover, wheels and the pinch of a hardware trackpad; clicks come through `InputReader`.
@MainActor
final class PointingDevices: NSObject, UIGestureRecognizerDelegate {
  weak var delegate: PointingDeviceDelegate?
  private weak var view: UIView?
  private let zoom: (CGPoint, CGFloat, UIGestureRecognizer.State) -> Void

  init(view: UIView, zoom: @escaping (CGPoint, CGFloat, UIGestureRecognizer.State) -> Void) {
    self.view = view
    self.zoom = zoom
    super.init()
    let hover = UIHoverGestureRecognizer(target: self, action: #selector(hover))
    let trackpad = UIPanGestureRecognizer(target: self, action: #selector(trackpad))
    trackpad.allowedScrollTypesMask = .continuous
    let wheel = UIPanGestureRecognizer(target: self, action: #selector(wheel))
    wheel.allowedScrollTypesMask = .discrete
    for pan in [trackpad, wheel] { pan.allowedTouchTypes = [] }
    let pinch = UIPinchGestureRecognizer(target: self, action: #selector(pinch))
    pinch.allowedTouchTypes = []
    for r in [hover, trackpad, wheel, pinch] {
      r.cancelsTouchesInView = false
      r.delegate = self
      view.addGestureRecognizer(r)
    }
  }

  func gestureRecognizer(
    _: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer
  ) -> Bool {
    other.view === view
  }

  @objc private func hover(_ r: UIHoverGestureRecognizer) {
    switch r.state {
    case .began, .changed: delegate?.hovered(at: r.location(in: view))
    default: delegate?.hoverEnded()
    }
  }

  @objc private func trackpad(_ r: UIPanGestureRecognizer) {
    scroll(r)
    if r.state == .ended {
      let v = r.velocity(in: view)
      delegate?.wheelReleased(velocity: CGVector(dx: v.x, dy: v.y))
    }
  }

  @objc private func wheel(_ r: UIPanGestureRecognizer) {
    scroll(r)
  }

  private func scroll(_ r: UIPanGestureRecognizer) {
    guard r.state == .began || r.state == .changed || r.state == .ended else { return }
    let t = r.translation(in: view)
    r.setTranslation(.zero, in: view)
    if t != .zero { delegate?.wheelTurned(by: CGVector(dx: t.x, dy: t.y)) }
  }

  @objc private func pinch(_ r: UIPinchGestureRecognizer) {
    zoom(r.location(in: view), r.scale, r.state)
    r.scale = 1
  }
}
