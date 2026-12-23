import UIKit

/// Sends the keys of a connected keyboard as key positions, held as long as they are held.
@MainActor
final class HardwareKeyboard {
  private enum Repeat {
    static let delay = 0.4
    static let interval = 1.0 / 30
  }

  private let send: (String, Bool) -> Void
  private var pressed: [String] = []
  private var timer: Timer?

  init(send: @escaping (String, Bool) -> Void) {
    self.send = send
  }

  var hasPressedKeys: Bool { !pressed.isEmpty }

  /// False when none of the keys is known.
  func began(_ presses: Set<UIPress>) -> Bool {
    let codes = codes(presses)
    for code in codes { down(code) }
    return !codes.isEmpty
  }

  func ended(_ presses: Set<UIPress>) -> Bool {
    let codes = codes(presses)
    for code in codes { up(code) }
    return !codes.isEmpty
  }

  /// Forgets everything without telling the computer; the caller releases all keys there.
  func reset() {
    pressed = []
    stopRepeating()
  }

  private func codes(_ presses: Set<UIPress>) -> [String] {
    presses.compactMap { $0.key.flatMap { KeyMap.code($0.keyCode) } }
  }

  private func down(_ code: String) {
    guard !pressed.contains(code) else { return }
    if code == "CapsLock" {
      send(code, true)
      send(code, false)
      return
    }
    pressed.append(code)
    send(code, true)
    if !KeyMap.modifiers.contains(code) { startRepeating(code) }
  }

  private func up(_ code: String) {
    guard let i = pressed.firstIndex(of: code) else { return }
    pressed.remove(at: i)
    if !KeyMap.modifiers.contains(code) { stopRepeating() }
    send(code, false)
    // While Cmd is down the system may swallow the release of other keys.
    if code.hasPrefix("Meta") {
      for other in pressed where !KeyMap.modifiers.contains(other) { up(other) }
    }
  }

  private func startRepeating(_ code: String) {
    stopRepeating()
    let timer = Timer(fire: Date(timeIntervalSinceNow: Repeat.delay), interval: Repeat.interval, repeats: true) {
      [weak self] _ in
      MainActor.assumeIsolated { self?.send(code, true) }
    }
    RunLoop.main.add(timer, forMode: .common)
    self.timer = timer
  }

  private func stopRepeating() {
    timer?.invalidate()
    timer = nil
  }
}
