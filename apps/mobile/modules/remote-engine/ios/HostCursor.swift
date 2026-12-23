import ImageIO
import UIKit
import os

struct CursorShape {
  let id: UInt64
  let image: CGImage
  let hotSpot: CGPoint
}

/// The computer's pointer: where it is and what it looks like. Written on engine threads, read on the main thread.
final class HostCursor {
  struct State {
    var position: CGPoint?
    var visible = true
    var shape: CursorShape?
  }

  private static let maxSize = 1024

  /// Called on the main thread, at most once per run loop turn.
  var changed: (@MainActor () -> Void)?

  private struct Guarded {
    var state = State()
    var shapes: [UInt64: CursorShape] = [:]
    var notified = false
  }

  private let guarded = OSAllocatedUnfairLock(uncheckedState: Guarded())

  var state: State { guarded.withLockUnchecked { $0.state } }

  func moved(to position: CGPoint, visible: Bool) {
    guard position.x.isFinite, position.y.isFinite else { return }
    let position = CGPoint(x: position.x.clamped(0, 1), y: position.y.clamped(0, 1))
    update {
      $0.state.position = position
      $0.state.visible = visible
    }
  }

  func add(id: UInt64, hotSpot: CGPoint, png: Data) {
    let options = [kCGImageSourceShouldCacheImmediately: true] as CFDictionary
    guard let source = CGImageSourceCreateWithData(png as CFData, nil),
      let image = CGImageSourceCreateImageAtIndex(source, 0, options),
      max(image.width, image.height) <= Self.maxSize
    else { return }
    let shape = CursorShape(id: id, image: image, hotSpot: hotSpot)
    update {
      $0.shapes[id] = shape
      $0.state.shape = shape
    }
  }

  func select(_ id: UInt64) {
    update { $0.state.shape = $0.shapes[id] ?? $0.state.shape }
  }

  private func update(_ change: (inout Guarded) -> Void) {
    let notify = guarded.withLockUnchecked { g in
      change(&g)
      defer { g.notified = true }
      return !g.notified
    }
    guard notify else { return }
    DispatchQueue.main.async { [weak self] in
      guard let self else { return }
      self.guarded.withLockUnchecked { $0.notified = false }
      self.changed?()
    }
  }
}
