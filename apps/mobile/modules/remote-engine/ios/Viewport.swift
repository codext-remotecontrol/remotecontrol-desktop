import CoreGraphics
import Foundation

/// Where the picture is on the screen: fitted into the free area, zoomed around the fingers, moved with momentum and
/// rubber bands. Pure geometry; the view draws `current`. The app has the same rules in src/session/layout.ts.
struct Viewport {
  /// The picture's top left corner in the view and how many points one of its pixels takes.
  struct Placement: Equatable {
    var x: CGFloat = 0
    var y: CGFloat = 0
    var scale: CGFloat = 0
  }

  static let maxZoom: CGFloat = 8

  private(set) var picture = CGSize.zero
  private(set) var area = CGRect.zero
  /// Portrait: the picture sits at the top, so the room below it is one trackpad.
  private(set) var sitsOnTop = false
  private(set) var current = Placement()
  private(set) var isMoving = false

  private enum Motion {
    case none
    case spring
    case glide
  }

  /// The size of a whole picture that only counts as zoomed because the keyboard took its room.
  private var wholeAt: CGFloat?
  /// Where a gesture would put the picture without rubber bands, and the point it scales around.
  private var held: Placement?
  private var anchor: CGPoint?
  private var target = Placement()
  private var velocity = Placement()
  private var motion = Motion.none { didSet { isMoving = motion != .none } }

  var isReady: Bool { picture.width > 0 && area.width > 0 && area.height > 0 }
  var fit: CGFloat { isReady ? min(area.width / picture.width, area.height / picture.height) : 0 }
  /// 1 = the whole picture.
  var zoom: CGFloat { isReady ? target.scale / fit : 1 }
  var isZoomed: Bool { zoom > 1.01 }

  var frame: CGRect { rect(current) }
  /// The frame once everything has settled.
  var settledFrame: CGRect { rect(target) }

  private func rect(_ p: Placement) -> CGRect {
    CGRect(x: p.x, y: p.y, width: picture.width * p.scale, height: picture.height * p.scale)
  }

  /// A point of the view as 0...1 of the picture; outside of it, the nearest edge.
  func normalized(_ p: CGPoint) -> CGPoint {
    let f = frame
    guard f.width > 0, f.height > 0 else { return CGPoint(x: 0.5, y: 0.5) }
    return CGPoint(x: ((p.x - f.minX) / f.width).clamped(0, 1), y: ((p.y - f.minY) / f.height).clamped(0, 1))
  }

  func location(of p: CGPoint) -> CGPoint {
    let f = frame
    return CGPoint(x: f.minX + p.x * f.width, y: f.minY + p.y * f.height)
  }

  // MARK: Layout

  mutating func setPicture(_ size: CGSize) {
    guard size != picture, size.width > 0, size.height > 0 else { return }
    let sameShape = picture.height > 0 && abs(size.width / size.height - picture.width / picture.height) < 0.01
    let relative = sameShape ? center(of: target) : nil
    let zoom = sameShape ? self.zoom : 1
    let staysWhole = sameShape && target.scale == wholeAt
    picture = size
    guard isReady else { return }
    settle(placement(center: relative ?? CGPoint(x: 0.5, y: 0.5), scale: fit * zoom), animated: false)
    wholeAt = staysWhole ? target.scale : nil
  }

  /// Keeps what is in the middle there, and a zoomed picture at its size; with `keepsSize` any picture. The point
  /// `visible` (0...1 of the picture) stays on the screen.
  mutating func setArea(_ new: CGRect, sitsOnTop: Bool, keepsSize: Bool, visible: CGPoint, animated: Bool) {
    guard new != area || sitsOnTop != self.sitsOnTop else { return }
    let wasReady = isReady
    let center = wasReady ? center(of: target) : CGPoint(x: 0.5, y: 0.5)
    let whole = !isZoomed || target.scale == wholeAt
    let turnsUpright = sitsOnTop && !self.sitsOnTop
    let scale = whole && (turnsUpright || !(isZoomed || keepsSize)) ? 0 : target.scale
    wholeAt = whole && scale > 0 ? scale : nil
    area = new
    self.sitsOnTop = sitsOnTop
    guard isReady else { return }
    held = nil
    var to = placement(center: center, scale: scale)
    if scale > 0 { to = revealing(visible, in: to) }
    settle(to, animated: animated && wasReady)
  }

  private func center(of p: Placement) -> CGPoint {
    let r = rect(p)
    guard r.width > 0, r.height > 0 else { return CGPoint(x: 0.5, y: 0.5) }
    return CGPoint(x: (area.midX - r.minX) / r.width, y: (area.midY - r.minY) / r.height)
  }

  private func placement(center: CGPoint, scale: CGFloat) -> Placement {
    let s = scale.clamped(fit, fit * Self.maxZoom)
    return inBounds(
      Placement(
        x: area.midX - center.x * picture.width * s, y: area.midY - center.y * picture.height * s, scale: s))
  }

  /// No empty space beside a picture that is larger than the area; a smaller one is centred, or on top.
  private func inBounds(_ p: Placement) -> Placement {
    let low = CGPoint(x: area.maxX - picture.width * p.scale, y: area.maxY - picture.height * p.scale)
    // An empty range clamps to its middle.
    return Placement(
      x: p.x.clamped(low.x, area.minX),
      y: sitsOnTop && low.y > area.minY ? area.minY : p.y.clamped(low.y, area.minY), scale: p.scale)
  }

  /// The nearest placement to rest at, with the point `anchor` standing still while the scale changes.
  private func clamped(_ p: Placement) -> Placement {
    let scale = p.scale.clamped(fit, fit * Self.maxZoom)
    return inBounds(scale == p.scale ? p : scaled(p, to: scale, around: anchor ?? CGPoint(x: area.midX, y: area.midY)))
  }

  private func scaled(_ p: Placement, to scale: CGFloat, around a: CGPoint) -> Placement {
    let f = scale / p.scale
    return Placement(x: a.x - (a.x - p.x) * f, y: a.y - (a.y - p.y) * f, scale: scale)
  }

  private func revealing(_ point: CGPoint, in p: Placement) -> Placement {
    let margin = CGSize(width: min(80, area.width / 4), height: min(80, area.height / 4))
    let safe = area.insetBy(dx: margin.width, dy: margin.height)
    let r = rect(p)
    let at = CGPoint(x: r.minX + point.x * r.width, y: r.minY + point.y * r.height)
    var p = p
    p.x += at.x.clamped(safe.minX, safe.maxX) - at.x
    p.y += at.y.clamped(safe.minY, safe.maxY) - at.y
    return clamped(p)
  }

  // MARK: Gestures

  /// Moves a zoomed picture so that a point near the edge is well inside again. True when it moved.
  mutating func follow(_ point: CGPoint) -> Bool {
    guard isReady, isZoomed, held == nil else { return false }
    let to = revealing(point, in: motion == .none ? current : target)
    guard to != target else { return false }
    settle(to, animated: motion == .spring)
    return true
  }

  mutating func pan(by d: CGVector) {
    guard isReady else { return }
    var p = held ?? current
    p.x += d.dx
    p.y += d.dy
    hold(p)
  }

  /// Moves a resting picture within its bounds. False when there is no more to see that way.
  mutating func shift(by d: CGVector) -> Bool {
    guard isReady, held == nil else { return false }
    var p = current
    p.x += d.dx
    p.y += d.dy
    p = inBounds(p)
    guard p != current else { return false }
    settle(p, animated: false)
    return true
  }

  /// Scales by `factor` around `from`, which moves to `to`.
  mutating func pinch(from: CGPoint, to: CGPoint, factor: CGFloat) {
    guard isReady else { return }
    let p = held ?? current
    var next = scaled(p, to: (p.scale * factor).clamped(fit * 0.5, fit * Self.maxZoom * 1.6), around: from)
    next.x += to.x - from.x
    next.y += to.y - from.y
    anchor = to
    hold(next)
  }

  private mutating func hold(_ p: Placement) {
    held = p
    motion = .none
    let scale = Self.band(p.scale, fit, fit * Self.maxZoom)
    let shown = scale == p.scale ? p : scaled(p, to: scale, around: anchor ?? CGPoint(x: area.midX, y: area.midY))
    let edge = inBounds(shown)
    current = edge
    if picture.width * scale > area.width { current.x += Self.rubber(shown.x - edge.x, area.width) }
    if picture.height * scale > area.height { current.y += Self.rubber(shown.y - edge.y, area.height) }
    target = clamped(current)
  }

  /// The fingers are gone: glides on, and springs back from beyond an edge.
  mutating func release(velocity v: CGVector = .zero) {
    guard isReady, held != nil else { return }
    held = nil
    target = clamped(current)
    anchor = nil
    velocity = Placement(
      x: picture.width * current.scale > area.width ? v.dx : 0,
      y: picture.height * current.scale > area.height ? v.dy : 0)
    if target.scale != current.scale {
      velocity = Placement()
      motion = .spring
    } else if target != current || hypot(velocity.x, velocity.y) > 60 {
      motion = .glide
    }
  }

  /// Holds a moving picture where it is. True when it was gliding visibly.
  mutating func stop() -> Bool {
    guard motion == .glide else { return false }
    motion = .none
    target = current
    return hypot(velocity.x, velocity.y) > 120
  }

  mutating func reset() {
    guard isReady else { return }
    held = nil
    settle(placement(center: CGPoint(x: 0.5, y: 0.5), scale: fit), animated: true)
  }

  // MARK: Motion

  private mutating func settle(_ to: Placement, animated: Bool) {
    target = to
    if animated, to != current {
      if motion == .none { velocity = Placement() }
      motion = .spring
    } else {
      current = to
      motion = .none
    }
  }

  mutating func step(_ dt: CGFloat) {
    switch motion {
    case .none: break
    case .spring:
      let x = Self.spring(&current.x, &velocity.x, target.x, dt, rest: 0.1)
      let y = Self.spring(&current.y, &velocity.y, target.y, dt, rest: 0.1)
      let scale = Self.spring(&current.scale, &velocity.scale, target.scale, dt, rest: 0.1 / max(picture.width, 1))
      if x && y && scale { motion = .none }
    case .glide:
      let edge = inBounds(current)
      let x = Self.glide(&current.x, &velocity.x, edge.x, dt)
      let y = Self.glide(&current.y, &velocity.y, edge.y, dt)
      target = inBounds(current)
      if x && y { motion = .none }
    }
  }

  /// Slows down like a scroll view; beyond the edge a spring takes over.
  private static func glide(_ x: inout CGFloat, _ v: inout CGFloat, _ edge: CGFloat, _ dt: CGFloat) -> Bool {
    if x != edge { return spring(&x, &v, edge, dt, rest: 0.1) }
    let decay = pow(0.998, dt * 1000)
    x += v * (decay - 1) / (1000 * log(0.998))
    v *= decay
    return abs(v) < 8
  }

  /// One step of a critically damped spring that covers 97 % of the way in a quarter of a second, like the keyboard.
  /// True when it is at rest.
  private static func spring(
    _ x: inout CGFloat, _ v: inout CGFloat, _ target: CGFloat, _ dt: CGFloat, rest: CGFloat
  ) -> Bool {
    let w: CGFloat = 22
    let d = x - target
    let c = v + w * d
    let e = exp(-w * dt)
    x = target + (d + c * dt) * e
    v = (v - w * c * dt) * e
    guard abs(x - target) < rest, abs(v) < rest * 60 else { return false }
    x = target
    v = 0
    return true
  }

  private static func rubber(_ over: CGFloat, _ size: CGFloat) -> CGFloat {
    guard over != 0, size > 0 else { return 0 }
    return (over < 0 ? -1 : 1) * (1 - 1 / (abs(over) * 0.55 / size + 1)) * size
  }

  /// A scale beyond its limits moves on with growing resistance.
  private static func band(_ s: CGFloat, _ low: CGFloat, _ high: CGFloat) -> CGFloat {
    if s < low { return low * pow(s / low, 0.35) }
    if s > high { return high * pow(s / high, 0.35) }
    return s
  }
}

extension CGFloat {
  func clamped(_ low: CGFloat, _ high: CGFloat) -> CGFloat {
    low <= high ? Swift.min(Swift.max(self, low), high) : (low + high) / 2
  }
}
