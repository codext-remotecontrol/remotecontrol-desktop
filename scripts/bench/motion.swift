// A small window in the bottom right corner whose content changes on every display refresh, so screen capture
// delivers a frame per refresh for the loopback bench (crates/rc-engine/examples/loopback.rs). It does not take the
// focus and lets clicks through.
//
//   swiftc -O scripts/bench/motion.swift -o /tmp/motion && /tmp/motion [WxH]      (Ctrl+C or SIGTERM quits)

import AppKit
import QuartzCore

final class MotionView: NSView {
  var link: CADisplayLink?
  var n = 0
  let bar = CALayer()

  override init(frame: NSRect) {
    super.init(frame: frame)
    wantsLayer = true
    layer!.backgroundColor = NSColor.black.cgColor
    bar.backgroundColor = NSColor.white.cgColor
    layer!.addSublayer(bar)
  }

  required init?(coder: NSCoder) { fatalError() }

  func start() {
    link = displayLink(target: self, selector: #selector(tick))
    link?.add(to: .main, forMode: .common)
  }

  @objc func tick() {
    n += 1
    let w = bounds.width / 16
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    bar.frame = NSRect(x: CGFloat(n % 16) * w, y: 0, width: w, height: bounds.height)
    layer!.backgroundColor = NSColor(white: CGFloat(n % 7) / 14, alpha: 1).cgColor
    CATransaction.commit()
  }
}

final class Delegate: NSObject, NSApplicationDelegate {
  var window: NSWindow!

  func applicationDidFinishLaunching(_ n: Notification) {
    let wh = (CommandLine.arguments.dropFirst().first ?? "240x160").split(separator: "x").compactMap { Double($0) }
    let size = wh.count == 2 ? NSSize(width: wh[0], height: wh[1]) : NSSize(width: 240, height: 160)
    let screen = NSScreen.main!.visibleFrame
    let frame = NSRect(x: screen.maxX - size.width - 20, y: screen.minY + 20, width: size.width, height: size.height)
    window = NSPanel(contentRect: frame, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
    window.level = .floating
    window.ignoresMouseEvents = true
    let view = MotionView(frame: NSRect(origin: .zero, size: size))
    window.contentView = view
    window.orderFrontRegardless()
    view.start()
  }
}

signal(SIGTERM) { _ in exit(0) }
signal(SIGINT) { _ in exit(0) }
let app = NSApplication.shared
let delegate = Delegate()
app.delegate = delegate
app.setActivationPolicy(.accessory)
app.run()
