import CoreGraphics
import Foundation

/// Which gestures there are; see the table in docs/MOBILE.md.
enum PointerMode: String {
  case touch
  case trackpad
}

@MainActor
protocol TouchGesturesDelegate: AnyObject {
  /// A finger landed on an untouched screen. True when it stopped something that moved, so it is no tap.
  func touchesBegan() -> Bool
  func touchesEnded()
  func tapped(at p: CGPoint)
  func secondaryTapped(at p: CGPoint)
  func threeFingersTapped()
  /// The finger rested long enough: lifting it is a right click, moving it a drag.
  func longPressed()
  func moveBegan(at p: CGPoint)
  func moved(to p: CGPoint, by d: CGVector, seconds: TimeInterval)
  /// Without a velocity the move was cut short, by another finger or the system.
  func moveEnded(velocity: CGVector?)
  /// The move turned out to be a sloppy tap; `tapped` follows.
  func moveUndone()
  func dragBegan(at p: CGPoint)
  func dragged(to p: CGPoint, by d: CGVector, seconds: TimeInterval)
  func dragEnded()
  func scrollBegan(at p: CGPoint)
  func scrolled(by d: CGVector)
  func scrollEnded(velocity: CGVector)
  func pinched(from: CGPoint, to: CGPoint, factor: CGFloat)
  func pinchEnded()
}

/// Tells taps, drags, scrolls and pinches apart from raw touches. Clicks go out the moment the finger lifts; there is
/// no waiting for a possible second tap.
@MainActor
final class TouchGestures {
  struct Touch {
    let id: Int
    var location: CGPoint
  }

  private enum Feel {
    static let longPress = 0.45
    /// A second tap this soon starts a drag in trackpad mode.
    static let tapAgain = 0.3
    static let tapAndHold = 0.25
    /// A finger moves at least this far before it counts as moving.
    static let touchSlop: CGFloat = 10
    static let trackpadSlop: CGFloat = 5
    static let dragSlop: CGFloat = 6
    /// Quick, short moves are taps by a hasty finger.
    static let sloppyTap = (seconds: 0.16, distance: CGFloat(16))
    /// Longer is a finger that rests on the trackpad.
    static let trackpadTap = 0.35
    static let twoFingerTap = 0.4
    static let scrollSlop: CGFloat = 6
    static let pinchSlop: CGFloat = 12
    static let threeFingerTap = 0.6
    static let multiTapSlop: CGFloat = 20
  }

  private enum State {
    case idle
    /// One finger that may still become anything.
    case down
    /// One finger after a long press.
    case held
    case moving
    case dragging
    /// Two fingers that may still tap, scroll or pinch.
    case two
    case scrolling
    case pinching
    case three
    /// Whatever the remaining fingers do is ignored until all are up.
    case over
  }

  private struct Finger {
    let id: Int
    let start: CGPoint
    var at: CGPoint
    var travel: CGFloat { hypot(at.x - start.x, at.y - start.y) }
  }

  weak var delegate: TouchGesturesDelegate?
  var mode = PointerMode.touch

  private var state = State.idle
  private var fingers: [Finger] = []
  private var startedAt: TimeInterval = 0
  private var movedAt: TimeInterval = 0
  private var canTap = true
  /// The previous tap ended just before this touch.
  private var afterTap = false
  private var lastTapAt: TimeInterval = -1
  private var track = VelocityTracker()
  private var centroid = CGPoint.zero
  private var spread: CGFloat = 0
  private var timer: Timer?

  var isActive: Bool { state != .idle }

  // MARK: Touches

  func began(_ touches: [Touch], at time: TimeInterval) {
    for t in touches {
      fingers.append(Finger(id: t.id, start: t.location, at: t.location))
      fingerLanded(at: time)
    }
  }

  private func fingerLanded(at time: TimeInterval) {
    switch (state, fingers.count) {
    case (.idle, _):
      startedAt = time
      movedAt = time
      canTap = delegate?.touchesBegan() != true
      afterTap = mode == .trackpad && canTap && time - lastTapAt < Feel.tapAgain
      state = .down
      if mode == .touch {
        wake(after: Feel.longPress)
      } else if afterTap {
        wake(after: Feel.tapAndHold)
      }
    case (.down, 2), (.held, 2), (.moving, 2):
      if state == .moving { delegate?.moveEnded(velocity: nil) }
      if state != .down || time - startedAt > Feel.twoFingerTap { canTap = false }
      startTwo()
    case (.two, 3):
      state = .three
    case (.three, _):
      state = .over
    default: break
    }
  }

  func moved(_ touches: [Touch], at time: TimeInterval) {
    for t in touches {
      if let i = fingers.firstIndex(where: { $0.id == t.id }) { fingers[i].at = t.location }
    }
    let seconds = time - movedAt
    movedAt = time
    switch state {
    case .down:
      let f = fingers[0]
      guard f.travel > (mode == .touch ? Feel.touchSlop : Feel.trackpadSlop) else { return }
      centroid = f.at
      track.start(f.at, at: time)
      if afterTap {
        startDrag(at: f.start)
      } else {
        cancelTimer()
        state = .moving
        delegate?.moveBegan(at: f.at)
      }
    case .held:
      let f = fingers[0]
      guard f.travel > Feel.dragSlop else { return }
      centroid = f.start
      startDrag(at: f.start)
      moveOn(time, seconds)
    case .moving, .dragging:
      moveOn(time, seconds)
    case .two:
      decide(at: time)
    case .scrolling:
      let new = middle()
      track.add(new, at: time)
      delegate?.scrolled(by: CGVector(dx: new.x - centroid.x, dy: new.y - centroid.y))
      centroid = new
    case .pinching:
      let (new, distance) = (middle(), max(gap(), 1))
      delegate?.pinched(from: centroid, to: new, factor: distance / spread)
      (centroid, spread) = (new, distance)
    case .three:
      if fingers.contains(where: { $0.travel > Feel.multiTapSlop }) { state = .over }
    case .idle, .over: break
    }
  }

  private func moveOn(_ time: TimeInterval, _ seconds: TimeInterval) {
    let at = fingers[0].at
    let d = CGVector(dx: at.x - centroid.x, dy: at.y - centroid.y)
    guard d.dx != 0 || d.dy != 0 else { return }
    centroid = at
    track.add(at, at: time)
    if state == .dragging {
      delegate?.dragged(to: at, by: d, seconds: seconds)
    } else {
      delegate?.moved(to: at, by: d, seconds: seconds)
    }
  }

  func ended(_ ids: [Int], at time: TimeInterval) {
    for id in ids where fingers.contains(where: { $0.id == id }) { fingerLifted(id, at: time) }
    if fingers.isEmpty, state != .idle { finish() }
  }

  private func fingerLifted(_ id: Int, at time: TimeInterval) {
    let index = fingers.firstIndex { $0.id == id }!
    let f = fingers[index]
    let held = time - startedAt
    switch state {
    case .down:
      cancelTimer()
      if canTap, mode == .touch || held < Feel.trackpadTap { tap(at: f.start, time) }
    case .held:
      delegate?.secondaryTapped(at: f.start)
    case .moving:
      if canTap, held < Feel.sloppyTap.seconds, f.travel < Feel.sloppyTap.distance {
        delegate?.moveUndone()
        tap(at: f.start, time)
      } else {
        delegate?.moveEnded(velocity: track.velocity(at: time))
      }
    case .dragging where index == 0:
      delegate?.dragEnded()
      state = .over
    case .two:
      if canTap, held < Feel.twoFingerTap { delegate?.secondaryTapped(at: middle(start: true)) }
      state = .over
    case .scrolling where index < 2:
      delegate?.scrollEnded(velocity: track.velocity(at: time))
      state = .over
    case .pinching where index < 2:
      delegate?.pinchEnded()
      state = .over
    case .three:
      if canTap, held < Feel.threeFingerTap { delegate?.threeFingersTapped() }
      state = .over
    default: break
    }
    fingers.remove(at: index)
  }

  func cancel() {
    guard state != .idle else { return }
    switch state {
    case .moving: delegate?.moveEnded(velocity: nil)
    case .dragging: delegate?.dragEnded()
    case .scrolling: delegate?.scrollEnded(velocity: .zero)
    case .pinching: delegate?.pinchEnded()
    default: break
    }
    fingers = []
    finish()
  }

  private func finish() {
    cancelTimer()
    state = .idle
    delegate?.touchesEnded()
  }

  // MARK: Decisions

  private func tap(at p: CGPoint, _ time: TimeInterval) {
    lastTapAt = time
    delegate?.tapped(at: p)
  }

  private func startDrag(at p: CGPoint) {
    cancelTimer()
    state = .dragging
    delegate?.dragBegan(at: p)
  }

  private func startTwo() {
    cancelTimer()
    state = .two
    fingers = fingers.map { Finger(id: $0.id, start: $0.at, at: $0.at) }
    centroid = middle()
    spread = max(gap(), 1)
  }

  /// Fingers that keep their distance scroll, fingers that change it pinch. One that rests while the other moves away
  /// pinches too.
  private func decide(at time: TimeInterval) {
    let (new, distance) = (middle(), max(gap(), 1))
    let moved = hypot(new.x - centroid.x, new.y - centroid.y)
    let opened = abs(distance - spread)
    if opened > Feel.pinchSlop, opened > moved {
      state = .pinching
      // From here on, so the picture doesn't jump by the distance it took to decide.
      (centroid, spread) = (new, distance)
    } else if moved > Feel.scrollSlop, opened <= moved {
      state = .scrolling
      delegate?.scrollBegan(at: centroid)
      centroid = new
      track.start(new, at: time)
    }
  }

  private func middle(start: Bool = false) -> CGPoint {
    let (a, b) = start ? (fingers[0].start, fingers[1].start) : (fingers[0].at, fingers[1].at)
    return CGPoint(x: (a.x + b.x) / 2, y: (a.y + b.y) / 2)
  }

  private func gap() -> CGFloat {
    hypot(fingers[0].at.x - fingers[1].at.x, fingers[0].at.y - fingers[1].at.y)
  }

  private func wake(after seconds: TimeInterval) {
    cancelTimer()
    let timer = Timer(timeInterval: seconds, repeats: false) { [weak self] _ in
      MainActor.assumeIsolated { self?.heldStill() }
    }
    RunLoop.main.add(timer, forMode: .common)
    self.timer = timer
  }

  private func cancelTimer() {
    timer?.invalidate()
    timer = nil
  }

  private func heldStill() {
    guard state == .down else { return }
    if mode == .touch {
      guard canTap else { return }
      state = .held
      delegate?.longPressed()
    } else if afterTap {
      centroid = fingers[0].at
      startDrag(at: fingers[0].start)
    }
  }
}

/// The speed of the last tenth of a second, in points per second.
struct VelocityTracker {
  private var samples: [(at: TimeInterval, p: CGPoint)] = []

  mutating func start(_ p: CGPoint, at time: TimeInterval) {
    samples = [(time, p)]
  }

  mutating func add(_ p: CGPoint, at time: TimeInterval) {
    samples.append((time, p))
    samples.removeAll { time - $0.at > 0.1 }
  }

  func velocity(at time: TimeInterval) -> CGVector {
    guard let first = samples.first, let last = samples.last, time - last.at < 0.05, last.at - first.at > 0.004 else {
      return .zero
    }
    let t = last.at - first.at
    return CGVector(dx: (last.p.x - first.p.x) / t, dy: (last.p.y - first.p.y) / t)
  }
}
