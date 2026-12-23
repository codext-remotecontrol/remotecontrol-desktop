import CoreMedia

/// One H.264 picture, repacked from Annex B (start codes) to what VideoToolbox takes (length prefixes).
struct AccessUnit {
  /// SPS and PPS, in front of key frames.
  let parameterSets: [Data]
  let sample: CMBlockBuffer

  init?(annexB: UnsafeBufferPointer<UInt8>) {
    guard let bytes = annexB.baseAddress else { return nil }
    var sets: [Data] = []
    var slices: [Range<Int>] = []
    var length = 0
    AccessUnit.forEachNal(annexB) { nal in
      switch bytes[nal.lowerBound] & 0x1f {
      case 7, 8: sets.append(Data(bytes: bytes + nal.lowerBound, count: nal.count))
      case 6, 9: break
      default:
        slices.append(nal)
        length += 4 + nal.count
      }
    }
    guard length > 0 else { return nil }
    var block: CMBlockBuffer?
    var out: UnsafeMutablePointer<CChar>?
    guard
      CMBlockBufferCreateWithMemoryBlock(
        allocator: nil, memoryBlock: nil, blockLength: length, blockAllocator: nil, customBlockSource: nil,
        offsetToData: 0, dataLength: length, flags: kCMBlockBufferAssureMemoryNowFlag, blockBufferOut: &block) == noErr,
      let block,
      CMBlockBufferGetDataPointer(
        block, atOffset: 0, lengthAtOffsetOut: nil, totalLengthOut: nil, dataPointerOut: &out) == noErr,
      let out
    else { return nil }
    var at = UnsafeMutableRawPointer(out)
    for nal in slices {
      at.storeBytes(of: UInt32(nal.count).bigEndian, as: UInt32.self)
      memcpy(at + 4, bytes + nal.lowerBound, nal.count)
      at += 4 + nal.count
    }
    parameterSets = sets
    sample = block
  }

  private static func forEachNal(_ data: UnsafeBufferPointer<UInt8>, _ body: (Range<Int>) -> Void) {
    var start: Int?
    func finish(_ end: Int) {
      guard let start else { return }
      var end = end
      while end > start, data[end - 1] == 0 { end -= 1 }
      if end > start { body(start..<end) }
    }
    var i = 0
    while i + 2 < data.count {
      let last = data[i + 2]
      if last > 1 {
        i += 3
      } else if last == 0 {
        i += 1
      } else {
        if data[i] == 0, data[i + 1] == 0 {
          finish(i)
          start = i + 3
        }
        i += 3
      }
    }
    finish(data.count)
  }
}
