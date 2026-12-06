// Reads the barcode of scripts/bench/clock.html from this Mac's screen (wherever a remote desktop viewer shows it)
// with ScreenCaptureKit and prints one CSV line per captured frame:
//
//   glass_ms,host_ms,counter
//
// glass_ms: when the frame was on this Mac's display (SCStreamFrameInfo.displayTime), Unix ms with fraction.
// host_ms: the low 32 bits of the host's Date.now() the barcode carries. counter: its frame counter.
//
//   swiftc -O scripts/bench/glass.swift -o /tmp/glass
//   /tmp/glass --seconds 30 [--rect x,y,w,h (points)] [--fps 240] > samples.csv
//
// Needs the Screen Recording permission for the terminal that runs it.

import CoreMedia
import CoreVideo
import Foundation
import ScreenCaptureKit

setvbuf(stdout, nil, _IOLBF, 0)

struct Args {
  var seconds = 30.0
  var rect: CGRect? = nil
  var fps = 240
}

func parseArgs() -> Args {
  var a = Args()
  var it = CommandLine.arguments.dropFirst().makeIterator()
  while let k = it.next() {
    switch k {
    case "--seconds": a.seconds = Double(it.next() ?? "") ?? a.seconds
    case "--fps": a.fps = Int(it.next() ?? "") ?? a.fps
    case "--rect":
      let v = (it.next() ?? "").split(separator: ",").compactMap { Double($0) }
      if v.count == 4 { a.rect = CGRect(x: v[0], y: v[1], width: v[2], height: v[3]) }
    default:
      FileHandle.standardError.write("unknown argument \(k)\n".data(using: .utf8)!)
      exit(2)
    }
  }
  return a
}

var timebase = mach_timebase_info_data_t()
mach_timebase_info(&timebase)
func machNs(_ t: UInt64) -> Double { Double(t) * Double(timebase.numer) / Double(timebase.denom) }

/// Unix ns minus mach ns, from the closest of several paired readings.
func wallMinusMach() -> Double {
  var best = (gap: Double.infinity, off: 0.0)
  for _ in 0..<50 {
    let a = mach_absolute_time()
    var ts = timespec()
    clock_gettime(CLOCK_REALTIME, &ts)
    let b = mach_absolute_time()
    let gap = machNs(b) - machNs(a)
    let wall = Double(ts.tv_sec) * 1e9 + Double(ts.tv_nsec)
    if gap < best.gap { best = (gap, wall - (machNs(a) + machNs(b)) / 2) }
  }
  return best.off
}

/// Column grid and rows of the barcode inside a frame.
struct Grid {
  var x0: Double
  var cw: Double
  var rulerTop: Int
  var rulerBottom: Int
  var white: Double
  var black: Double
  var dataY: Int { rulerBottom + Int(1.5 * Double(rulerBottom - rulerTop + 1)) }
}

struct Frame {
  let base: UnsafePointer<UInt8>
  let width: Int
  let height: Int
  let stride: Int

  func luma(_ x: Int, _ y: Int) -> Double {
    let p = base + y * stride + x * 4
    return 0.114 * Double(p[0]) + 0.587 * Double(p[1]) + 0.299 * Double(p[2])
  }

  func boxMean(cx: Double, cy: Int, hw: Int, hh: Int) -> Double {
    var sum = 0.0
    var n = 0
    let x = Int(cx.rounded())
    for yy in max(0, cy - hh)...min(height - 1, cy + hh) {
      for xx in max(0, x - hw)...min(width - 1, x + hw) {
        sum += luma(xx, yy)
        n += 1
      }
    }
    return n > 0 ? sum / Double(n) : 0
  }

  /// The ruler in row `y`: 22 white runs of equal width with equal gaps.
  func ruler(row y: Int) -> (x0: Double, cw: Double)? {
    var runs: [(Int, Int)] = []
    var start = -1
    for x in 0..<width {
      let on = luma(x, y) > 128
      if on && start < 0 { start = x }
      if !on && start >= 0 { runs.append((start, x)); start = -1 }
    }
    if start >= 0 { runs.append((start, width)) }
    guard runs.count >= 22 else { return nil }
    for i in 0...(runs.count - 22) {
      let seq = runs[i..<(i + 22)]
      let first = seq.first!.0
      let last = seq.last!.1
      let cw = Double(last - first) / 43.0
      guard cw >= 4 else { continue }
      var ok = true
      for (k, r) in seq.enumerated() {
        let expect = Double(first) + Double(2 * k) * cw
        if abs(Double(r.0) - expect) > max(2, cw * 0.25) || abs(Double(r.1 - r.0) - cw) > max(2, cw * 0.3) {
          ok = false
          break
        }
      }
      if ok { return (Double(first), cw) }
    }
    return nil
  }

  func findGrid() -> Grid? {
    var rows: [(Int, Double, Double)] = []
    for y in 0..<height {
      if let r = ruler(row: y) { rows.append((y, r.x0, r.cw)) }
    }
    guard let mid = rows.sorted(by: { $0.0 < $1.0 }).dropFirst(rows.count / 2).first else { return nil }
    let band = rows.filter { abs($0.1 - mid.1) < 2 && abs($0.2 - mid.2) < 1 }.map { $0.0 }
    guard let top = band.min(), let bottom = band.max(), bottom - top >= 2 else { return nil }
    let y = (top + bottom) / 2
    var white = 0.0
    var black = 0.0
    for i in 0..<43 {
      let v = boxMean(cx: mid.1 + (Double(i) + 0.5) * mid.2, cy: y, hw: max(1, Int(mid.2 / 4)), hh: 0)
      if i % 2 == 0 { white += v / 22 } else { black += v / 21 }
    }
    let g = Grid(x0: mid.1, cw: mid.2, rulerTop: top, rulerBottom: bottom, white: white, black: black)
    return g.dataY < height ? g : nil
  }

  /// (timestamp, counter), or nil when a cell is ambiguous or the check fails.
  func decode(_ g: Grid) -> (UInt32, Int)? {
    let mid = (g.white + g.black) / 2
    let margin = (g.white - g.black) * 0.2
    guard g.white - g.black > 60 else { return nil }
    let hh = max(0, (g.rulerBottom - g.rulerTop + 1) / 2)
    var bits: [Int] = []
    for i in 0..<44 {
      let v = boxMean(cx: g.x0 + (Double(i) + 0.5) * g.cw, cy: g.dataY, hw: max(1, Int(g.cw / 4)), hh: hh)
      if abs(v - mid) < margin { return nil }
      bits.append(v > mid ? 1 : 0)
    }
    var ts: UInt32 = 0
    for i in 0..<32 { ts = ts << 1 | UInt32(bits[i]) }
    var check = 0
    for i in 32..<40 { check = check << 1 | bits[i] }
    var counter = 0
    for i in 40..<44 { counter = counter << 1 | bits[i] }
    let sum = Int((ts >> 24) & 255) + Int((ts >> 16) & 255) + Int((ts >> 8) & 255) + Int(ts & 255)
    guard (sum & 255) ^ 0xA5 == check else { return nil }
    return (ts, counter)
  }
}

final class Grabber: NSObject, SCStreamOutput {
  var grid: Grid?
  var gridMisses = 0
  var frames = 0
  var decoded = 0
  var offset = wallMinusMach()
  let lock = NSLock()

  func stream(_ stream: SCStream, didOutputSampleBuffer sb: CMSampleBuffer, of type: SCStreamOutputType) {
    guard type == .screen,
      let atts = CMSampleBufferGetSampleAttachmentsArray(sb, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]],
      let info = atts.first,
      let raw = info[.status] as? Int, SCFrameStatus(rawValue: raw) == .complete,
      let pb = CMSampleBufferGetImageBuffer(sb)
    else { return }
    let display = (info[.displayTime] as? UInt64) ?? mach_absolute_time()
    CVPixelBufferLockBaseAddress(pb, .readOnly)
    defer { CVPixelBufferUnlockBaseAddress(pb, .readOnly) }
    guard let base = CVPixelBufferGetBaseAddress(pb) else { return }
    let f = Frame(
      base: base.assumingMemoryBound(to: UInt8.self), width: CVPixelBufferGetWidth(pb),
      height: CVPixelBufferGetHeight(pb), stride: CVPixelBufferGetBytesPerRow(pb))
    lock.lock()
    defer { lock.unlock() }
    frames += 1
    if grid == nil || gridMisses > 60 {
      grid = f.findGrid()
      gridMisses = 0
      if let g = grid {
        FileHandle.standardError.write(
          "barcode at x=\(Int(g.x0)) cell=\(String(format: "%.1f", g.cw)) ruler y=\(g.rulerTop)-\(g.rulerBottom)\n"
            .data(using: .utf8)!)
      }
    }
    guard let g = grid else { return }
    guard let (ts, counter) = f.decode(g) else {
      gridMisses += 1
      return
    }
    gridMisses = 0
    decoded += 1
    let glassMs = (machNs(display) + offset) / 1e6
    print(String(format: "%.3f,%u,%d", glassMs, ts, counter))
  }
}

let args = parseArgs()
let sem = DispatchSemaphore(value: 0)
var failure: String?
let grabber = Grabber()
var stream: SCStream?

SCShareableContent.getWithCompletionHandler { content, error in
  defer { sem.signal() }
  guard let content, let display = content.displays.first(where: { $0.displayID == CGMainDisplayID() }) else {
    failure = "no shareable content: \(error?.localizedDescription ?? "?") (Screen Recording permission?)"
    return
  }
  let filter = SCContentFilter(display: display, excludingWindows: [])
  let cfg = SCStreamConfiguration()
  let rect = args.rect ?? CGRect(x: 0, y: 0, width: display.width, height: display.height)
  cfg.sourceRect = rect
  cfg.width = Int(rect.width)
  cfg.height = Int(rect.height)
  cfg.minimumFrameInterval = CMTime(value: 1, timescale: CMTimeScale(args.fps))
  cfg.queueDepth = 8
  cfg.showsCursor = false
  cfg.pixelFormat = kCVPixelFormatType_32BGRA
  let s = SCStream(filter: filter, configuration: cfg, delegate: nil)
  do {
    try s.addStreamOutput(grabber, type: .screen, sampleHandlerQueue: DispatchQueue(label: "glass"))
  } catch {
    failure = "addStreamOutput: \(error)"
    return
  }
  stream = s
}
sem.wait()
if let failure {
  FileHandle.standardError.write("\(failure)\n".data(using: .utf8)!)
  exit(1)
}
stream!.startCapture { error in
  if let error {
    FileHandle.standardError.write("startCapture: \(error)\n".data(using: .utf8)!)
    exit(1)
  }
}
Thread.sleep(forTimeInterval: args.seconds)
stream!.stopCapture { _ in sem.signal() }
_ = sem.wait(timeout: .now() + 3)
grabber.lock.lock()
FileHandle.standardError.write("frames=\(grabber.frames) decoded=\(grabber.decoded)\n".data(using: .utf8)!)
grabber.lock.unlock()
