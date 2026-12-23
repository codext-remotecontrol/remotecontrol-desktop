import CoreVideo
import UIKit
import os
internal import RcMobile

enum MouseButton: Int32, CaseIterable {
  case left = 0, right, middle, back, forward
}

struct Modifiers: OptionSet {
  let rawValue: UInt32
  static let control = Modifiers(rawValue: 1)
  static let alt = Modifiers(rawValue: 2)
  static let shift = Modifiers(rawValue: 4)
  static let meta = Modifiers(rawValue: 8)

  var codes: [String] {
    [(Modifiers.control, "ControlLeft"), (.alt, "AltLeft"), (.shift, "ShiftLeft"), (.meta, "MetaLeft")]
      .filter { contains($0.0) }.map(\.1)
  }
}

/// One connection to a computer. It decodes and plays whether or not a `ScreenView` shows it.
final class Session {
  let id: String
  let video = VideoDecoder()
  let cursor = HostCursor()
  /// The shared display, in its own pixels; the stream may be smaller.
  private(set) var display: (width: CGFloat, scale: CGFloat)? {
    get { displayBox.withLock { $0 } }
    set { displayBox.withLock { $0 = newValue } }
  }

  @MainActor weak var screen: ScreenView?

  private let sound = SoundPlayer()
  private let onEvent: (String, [String: Any]) -> Void
  private let engine = OSAllocatedUnfairLock<Handle?>(uncheckedState: nil)
  private let displayBox = OSAllocatedUnfairLock<(width: CGFloat, scale: CGFloat)?>(initialState: nil)

  /// Owns the engine's session. Whoever uses it holds a reference, so it can't be freed under a running call.
  private final class Handle {
    let raw: OpaquePointer
    init(_ raw: OpaquePointer) { self.raw = raw }
    deinit { rc_session_free(raw) }
  }

  private init(id: String, onEvent: @escaping (String, [String: Any]) -> Void) {
    self.id = id
    self.onEvent = onEvent
  }

  static func connect(id: String, options: [String: Any], onEvent: @escaping (String, [String: Any]) -> Void) -> Session? {
    let session = Session(id: id, onEvent: onEvent)
    session.video.requestKeyframe = { [weak session] in session?.command(["t": "keyframe"]) }
    session.cursor.changed = { [weak session] in session?.screen?.hostCursorChanged() }
    // The engine keeps the session until `released`.
    let ctx = Unmanaged.passRetained(session)
    guard let raw = rc_session_connect(JSON.string(options), callbacks(ctx.toOpaque())) else {
      ctx.release()
      return nil
    }
    session.engine.withLockUnchecked { $0 = Handle(raw) }
    return session
  }

  func disconnect() {
    let last = engine.withLockUnchecked { handle in
      defer { handle = nil }
      return handle
    }
    guard last != nil else { return }
    video.stop()
    sound.stop()
  }

  private func use<R>(_ body: (OpaquePointer) -> R) -> R? {
    guard let handle = engine.withLockUnchecked({ $0 }) else { return nil }
    return withExtendedLifetime(handle) { body(handle.raw) }
  }

  // MARK: Input

  func move(_ p: CGPoint) {
    use { rc_session_move($0, Float(p.x), Float(p.y)) }
  }

  func button(_ button: MouseButton, down: Bool) {
    use { rc_session_button($0, button.rawValue, down) }
  }

  func wheel(_ d: CGVector) {
    use { rc_session_wheel($0, Float(d.dx), Float(d.dy)) }
  }

  func key(_ code: String, down: Bool) {
    use { rc_session_key($0, code, down) }
  }

  func tapKey(_ code: String, _ modifiers: Modifiers = []) {
    use { rc_session_tap_key($0, modifiers.rawValue, code) }
  }

  func text(_ text: String) {
    use { rc_session_text($0, text) }
  }

  func shortcut(_ text: String, _ modifiers: Modifiers) {
    use { rc_session_shortcut($0, modifiers.rawValue, text) }
  }

  func releaseAll() {
    use { rc_session_release_all($0) }
  }

  // MARK: Commands

  @discardableResult
  func command(_ command: [String: Any]) -> Bool {
    if command["t"] as? String == "audio", let on = command["enabled"] as? Bool {
      if on { sound.allow(.switchedOff) } else { sound.block(.switchedOff) }
    }
    return use { rc_session_command($0, JSON.string(command)) } ?? false
  }

  func retry(password: String) {
    use { rc_session_retry($0, password) }
  }

  func acceptHostKey() {
    use { rc_session_accept_host_key($0) }
  }

  func offeredFingerprint() -> String? {
    use { Engine.take(rc_session_offered_fingerprint($0)) } ?? nil
  }

  /// These can wait a few seconds for the computer. False when nothing was sent.
  func clipboard(text: String, paste: Bool) -> Bool {
    use { rc_session_clipboard_text($0, text, paste) } ?? false
  }

  func clipboard(png: Data, paste: Bool) -> Bool {
    use { s in
      png.withUnsafeBytes { rc_session_clipboard_image(s, $0.bindMemory(to: UInt8.self).baseAddress, $0.count, paste) }
    } ?? false
  }

  // MARK: App lifecycle

  func suspend() {
    releaseAll()
    video.suspend()
    sound.block(.background)
  }

  func resume() {
    video.resume()
    sound.allow(.background)
    command(["t": "keyframe"])
  }

  // MARK: Callbacks, on engine threads

  private func event(_ json: UnsafePointer<CChar>?) {
    let event = JSON.object(json)
    switch event["type"] as? String {
    case "host":
      let active = event["activeDisplay"] as? Int
      let displays = event["displays"] as? [[String: Any]] ?? []
      if let d = displays.first(where: { $0["id"] as? Int == active }) ?? displays.first,
        let width = d["width"] as? Double, width > 0
      {
        display = (width, max(d["scale"] as? Double ?? 1, 0.5))
      }
    case "status" where event["status"] as? String == "closed":
      sound.stop()
    default: break
    }
    onEvent(id, event)
  }

  private static func callbacks(_ ctx: UnsafeMutableRawPointer) -> RcCallbacks {
    func session(_ ctx: UnsafeMutableRawPointer?) -> Session {
      Unmanaged<Session>.fromOpaque(ctx!).takeUnretainedValue()
    }
    return RcCallbacks(
      ctx: ctx,
      event: { ctx, json in session(ctx).event(json) },
      cursor: { ctx, x, y, visible in session(ctx).cursor.moved(to: CGPoint(x: CGFloat(x), y: CGFloat(y)), visible: visible) },
      cursor_shape: { ctx, id, x, y, png, len in
        guard let png else { return }
        session(ctx).cursor.add(id: id, hotSpot: CGPoint(x: Int(x), y: Int(y)), png: Data(bytes: png, count: len))
      },
      cursor_ref: { ctx, id in session(ctx).cursor.select(id) },
      video: { ctx, data, len, key, _, _ in
        guard let data else { return }
        session(ctx).video.push(UnsafeBufferPointer(start: data, count: len), key: key)
      },
      audio: { ctx, pcm, samples in
        guard let pcm else { return }
        session(ctx).sound.push(UnsafeBufferPointer(start: pcm, count: samples))
      },
      clipboard_text: { _, text in
        guard let text else { return }
        Clipboard.write(text: String(cString: text))
      },
      clipboard_image: { _, png, len in
        guard let png else { return }
        Clipboard.write(png: Data(bytes: png, count: len))
      },
      released: { ctx in Unmanaged<Session>.fromOpaque(ctx!).release() }
    )
  }
}

/// The live sessions by the handles JavaScript knows them by.
enum Sessions {
  private static let table = OSAllocatedUnfairLock<(last: Int, live: [String: Session])>(uncheckedState: (0, [:]))

  static func connect(_ options: [String: Any], onEvent: @escaping (String, [String: Any]) -> Void) -> String? {
    let id = table.withLockUnchecked { t in
      t.last += 1
      return "s\(t.last)"
    }
    guard let session = Session.connect(id: id, options: options, onEvent: onEvent) else { return nil }
    table.withLockUnchecked { $0.live[id] = session }
    return id
  }

  static func disconnect(_ id: String) {
    table.withLockUnchecked { $0.live.removeValue(forKey: id) }?.disconnect()
  }

  static subscript(id: String) -> Session? {
    table.withLockUnchecked { $0.live[id] }
  }

  static var all: [Session] {
    table.withLockUnchecked { Array($0.live.values) }
  }
}
