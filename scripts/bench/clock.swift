// Native macOS version of clock.html: a full-screen window that shows, every display refresh, the time at which that
// frame is due on the glass (CADisplayLink targetTimestamp, as Unix ms) in the barcode layout of clock.html.
// Browsers stamp the time when they start a frame, ~2-3 refreshes before it is shown; this one does not.
//
//   swiftc -O scripts/bench/clock.swift -o /tmp/clock
//   /tmp/clock [--motion] [--low] [--window WxH [--origin X,Y]]     (Esc or Ctrl+C quits)
//
// --window shows the clock in a window of W x H points (top left corner at X,Y from the screen's top left, default
// 100,100) that floats above other windows and does not take the focus (one-Mac bench: clock and viewer side by side).
//
// --low draws the barcode in the lower half (y 0.62..0.86) and the motion band at the top, for hosts where a
// system alert covers the middle of the screen.

import AppKit
import QuartzCore

let cells = 44
let (xFrom, xTo) = (0.04, 0.96)
let low = CommandLine.arguments.contains("--low")
let ruler = low ? (0.62, 0.68) : (0.30, 0.36)
let dataRow = low ? (0.68, 0.86) : (0.36, 0.54)

var timebase = mach_timebase_info_data_t()
mach_timebase_info(&timebase)

/// Unix seconds minus CACurrentMediaTime(), from the closest of several paired readings.
func wallMinusMedia() -> Double {
  var best = (gap: Double.infinity, off: 0.0)
  for _ in 0..<50 {
    let a = CACurrentMediaTime()
    var ts = timespec()
    clock_gettime(CLOCK_REALTIME, &ts)
    let b = CACurrentMediaTime()
    if b - a < best.gap { best = (b - a, Double(ts.tv_sec) + Double(ts.tv_nsec) / 1e9 - (a + b) / 2) }
  }
  return best.off
}

final class ClockView: NSView {
  var data: [CALayer] = []
  var band: CALayer?
  var frame16 = 0
  var shift = 0.0
  var offset = wallMinusMedia()
  var lastOffset = CACurrentMediaTime()
  var link: CADisplayLink?
  let motion: Bool

  init(frame: NSRect, motion: Bool) {
    self.motion = motion
    super.init(frame: frame)
    wantsLayer = true
    layer!.backgroundColor = NSColor.black.cgColor
  }

  required init?(coder: NSCoder) { fatalError() }

  override func layout() {
    super.layout()
    build()
  }

  func build() {
    guard let root = layer else { return }
    root.sublayers?.forEach { $0.removeFromSuperlayer() }
    data = []
    let (w, h) = (bounds.width, bounds.height)
    let x0 = w * xFrom
    let cw = w * (xTo - xFrom) / Double(cells)
    // AppKit's y axis points up; the layout fractions are from the top.
    func rect(_ i: Int, _ r: (Double, Double)) -> CGRect {
      let left = (x0 + Double(i) * cw).rounded()
      let right = (x0 + Double(i + 1) * cw).rounded()
      return CGRect(x: left, y: (h * (1 - r.1)).rounded(), width: right - left, height: (h * (r.1 - r.0)).rounded())
    }
    for i in 0..<cells {
      let r = CALayer()
      r.frame = rect(i, ruler)
      r.backgroundColor = (i % 2 == 0 ? NSColor.white : NSColor.black).cgColor
      root.addSublayer(r)
      let d = CALayer()
      d.frame = rect(i, dataRow)
      d.backgroundColor = NSColor.black.cgColor
      d.actions = ["backgroundColor": NSNull()]
      root.addSublayer(d)
      data.append(d)
    }
    if motion {
      let b = CALayer()
      let stripe = 48.0
      b.frame = CGRect(x: -2 * stripe, y: h * (low ? 0.62 : 0.02), width: w + 4 * stripe, height: h * 0.36)
      let img = NSImage(size: NSSize(width: 2 * stripe, height: 8))
      img.lockFocus()
      NSColor.systemOrange.setFill()
      NSRect(x: 0, y: 0, width: stripe, height: 8).fill()
      NSColor.systemBlue.setFill()
      NSRect(x: stripe, y: 0, width: stripe, height: 8).fill()
      img.unlockFocus()
      b.backgroundColor = NSColor(patternImage: img).cgColor
      b.actions = ["position": NSNull()]
      root.addSublayer(b)
      band = b
    }
  }

  func start() {
    let l = displayLink(target: self, selector: #selector(tick(_:)))
    l.preferredFrameRateRange = CAFrameRateRange(minimum: 120, maximum: 120, preferred: 120)
    l.add(to: .main, forMode: .common)
    link = l
  }

  @objc func tick(_ l: CADisplayLink) {
    if l.timestamp - lastOffset > 5 {
      offset = wallMinusMedia()
      lastOffset = l.timestamp
    }
    let ms = UInt64(((l.targetTimestamp + offset) * 1000).rounded())
    let lo = UInt32(truncatingIfNeeded: ms)
    let bytes = [(lo >> 24) & 255, (lo >> 16) & 255, (lo >> 8) & 255, lo & 255]
    let check = UInt32((bytes.reduce(0, +)) & 255) ^ 0xA5
    var bits: [Bool] = []
    for i in (0..<32).reversed() { bits.append((lo >> UInt32(i)) & 1 == 1) }
    for i in (0..<8).reversed() { bits.append((check >> UInt32(i)) & 1 == 1) }
    for i in (0..<4).reversed() { bits.append((frame16 >> i) & 1 == 1) }
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    for (i, d) in data.enumerated() where i < bits.count {
      d.backgroundColor = (bits[i] ? NSColor.white : NSColor.black).cgColor
    }
    if let b = band {
      shift = (shift + 6).truncatingRemainder(dividingBy: 96)
      b.position = CGPoint(x: b.bounds.width / 2 - 96 + shift, y: b.position.y)
    }
    CATransaction.commit()
    frame16 = (frame16 + 1) % 16
  }

  override var acceptsFirstResponder: Bool { true }
  override func keyDown(with event: NSEvent) {
    if event.keyCode == 53 { NSApp.terminate(nil) }
  }
}

final class Delegate: NSObject, NSApplicationDelegate {
  var window: NSWindow!

  func applicationDidFinishLaunching(_ n: Notification) {
    let args = CommandLine.arguments
    let screen = NSScreen.main!
    var frame = screen.frame
    if let i = args.firstIndex(of: "--window"), i + 1 < args.count {
      let wh = args[i + 1].split(separator: "x").compactMap { Double($0) }
      var at = (100.0, 100.0)
      if let j = args.firstIndex(of: "--origin"), j + 1 < args.count {
        let xy = args[j + 1].split(separator: ",").compactMap { Double($0) }
        if xy.count == 2 { at = (xy[0], xy[1]) }
      }
      if wh.count == 2 { frame = NSRect(x: frame.minX + at.0, y: frame.maxY - at.1 - wh[1], width: wh[0], height: wh[1]) }
    }
    let full = frame == screen.frame
    let view = ClockView(frame: NSRect(origin: .zero, size: frame.size), motion: args.contains("--motion"))
    if full {
      window = NSWindow(contentRect: frame, styleMask: [.borderless], backing: .buffered, defer: false)
      window.level = .mainMenu + 1
      window.contentView = view
      window.makeKeyAndOrderFront(nil)
      window.makeFirstResponder(view)
      NSApp.activate(ignoringOtherApps: true)
    } else {
      window = NSPanel(contentRect: frame, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
      window.level = .floating
      window.ignoresMouseEvents = true
      window.contentView = view
      window.orderFrontRegardless()
    }
    view.start()
  }
}

signal(SIGTERM) { _ in exit(0) }
let app = NSApplication.shared
let delegate = Delegate()
app.delegate = delegate
app.setActivationPolicy(.regular)
app.run()
