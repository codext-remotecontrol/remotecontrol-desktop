import CoreVideo
import QuartzCore
import VideoToolbox
import os

/// Decodes a session's H.264 in hardware and hands out every picture at once. After an error it drops frames until
/// the key frame it asked for.
final class VideoDecoder {
  var requestKeyframe: () -> Void = {}

  /// The newest picture, and who draws it. The sink runs on VideoToolbox's thread.
  private struct Output {
    var latest: CVPixelBuffer?
    var sink: ((CVPixelBuffer) -> Void)?
    var backlog = 0
    var generation = 0
  }

  private let output = OSAllocatedUnfairLock(uncheckedState: Output())
  private let queue = DispatchQueue(label: "remotecontrol.decode", qos: .userInteractive)

  // Only on `queue`.
  private var decoder: VTDecompressionSession?
  private var format: CMVideoFormatDescription?
  private var parameterSets: [Data] = []
  private var needsKey = true
  private var active = true
  private var askedAt: CFTimeInterval = 0
  private var askAgain: DispatchWorkItem?

  /// More than this waiting means the decoder stalled; catching up from a key frame is faster.
  private static let maxBacklog = 30

  var latest: CVPixelBuffer? { output.withLockUnchecked { $0.latest } }

  /// The sink gets the current picture right away.
  func setSink(_ sink: ((CVPixelBuffer) -> Void)?) {
    let latest = output.withLockUnchecked { o in
      o.sink = sink
      return o.latest
    }
    if let latest { sink?(latest) }
  }

  func push(_ annexB: UnsafeBufferPointer<UInt8>, key: Bool) {
    guard let unit = AccessUnit(annexB: annexB) else { return queue.async { [self] in fail() } }
    let backlog = output.withLockUnchecked { o in
      o.backlog += 1
      return o.backlog
    }
    queue.async { [self] in
      output.withLockUnchecked { $0.backlog -= 1 }
      if backlog > Self.maxBacklog { needsKey = true }
      decode(unit, key: key)
    }
  }

  func suspend() {
    queue.sync {
      active = false
      tearDown()
    }
  }

  func resume() {
    queue.async { [self] in active = true }
  }

  func stop() {
    queue.async { [self] in
      active = false
      tearDown()
    }
  }

  private func decode(_ unit: AccessUnit, key: Bool) {
    guard active else { return }
    if needsKey {
      guard key else { return askForKeyframe() }
      needsKey = false
    }
    if !unit.parameterSets.isEmpty, unit.parameterSets != parameterSets { setFormat(unit.parameterSets) }
    guard let format, let decoder = decoder ?? makeDecoder(format) else { return fail() }

    var sample: CMSampleBuffer?
    var size = CMBlockBufferGetDataLength(unit.sample)
    guard
      CMSampleBufferCreateReady(
        allocator: nil, dataBuffer: unit.sample, formatDescription: format, sampleCount: 1, sampleTimingEntryCount: 0,
        sampleTimingArray: nil, sampleSizeEntryCount: 1, sampleSizeArray: &size, sampleBufferOut: &sample) == noErr,
      let sample
    else { return fail() }
    let generation = output.withLockUnchecked { $0.generation }
    let status = VTDecompressionSessionDecodeFrame(
      decoder, sampleBuffer: sample, flags: ._EnableAsynchronousDecompression, infoFlagsOut: nil
    ) { [weak self] status, _, image, _, _ in
      guard let self else { return }
      if status == noErr, let image {
        self.deliver(image, generation)
      } else {
        self.queue.async { self.failed(generation) }
      }
    }
    if status != noErr { failed(generation) }
  }

  private func deliver(_ image: CVPixelBuffer, _ generation: Int) {
    // Hosts tag the stream BT.709, but encode screen contents, which are sRGB.
    CVBufferSetAttachment(
      image, kCVImageBufferTransferFunctionKey, kCVImageBufferTransferFunction_sRGB, .shouldPropagate)
    let sink = output.withLockUnchecked { o -> ((CVPixelBuffer) -> Void)? in
      guard o.generation == generation else { return nil }
      o.latest = image
      return o.sink
    }
    sink?(image)
  }

  private func setFormat(_ sets: [Data]) {
    parameterSets = sets
    format = nil
    let stable = sets.map { $0 as NSData }
    withExtendedLifetime(stable) {
      _ = CMVideoFormatDescriptionCreateFromH264ParameterSets(
        allocator: nil, parameterSetCount: stable.count,
        parameterSetPointers: stable.map { $0.bytes.assumingMemoryBound(to: UInt8.self) },
        parameterSetSizes: stable.map(\.length), nalUnitHeaderLength: 4, formatDescriptionOut: &format)
    }
    if let decoder, let format, VTDecompressionSessionCanAcceptFormatDescription(decoder, formatDescription: format) {
      return
    }
    closeDecoder()
  }

  private func makeDecoder(_ format: CMVideoFormatDescription) -> VTDecompressionSession? {
    let attributes: [CFString: Any] = [
      kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
      kCVPixelBufferMetalCompatibilityKey: true,
      kCVPixelBufferIOSurfacePropertiesKey: [:] as CFDictionary,
    ]
    VTDecompressionSessionCreate(
      allocator: nil, formatDescription: format, decoderSpecification: nil,
      imageBufferAttributes: attributes as CFDictionary, outputCallback: nil, decompressionSessionOut: &decoder)
    if let decoder {
      VTSessionSetProperty(decoder, key: kVTDecompressionPropertyKey_RealTime, value: kCFBooleanTrue)
    }
    return decoder
  }

  /// Errors arrive late; one that belongs to an already replaced decoder doesn't count.
  private func failed(_ generation: Int) {
    if output.withLockUnchecked({ $0.generation == generation }) { fail() }
  }

  private func fail() {
    guard active else { return }
    tearDown()
    askForKeyframe()
  }

  private func tearDown() {
    needsKey = true
    parameterSets = []
    format = nil
    closeDecoder()
  }

  private func closeDecoder() {
    output.withLockUnchecked { $0.generation += 1 }
    if let decoder { VTDecompressionSessionInvalidate(decoder) }
    decoder = nil
  }

  /// Not too often, but again until one has worked: a still screen sends nothing else that could ask.
  private func askForKeyframe() {
    let wait = askedAt + 0.5 - CACurrentMediaTime()
    if wait <= 0 {
      askedAt = CACurrentMediaTime()
      requestKeyframe()
    }
    askAgain?.cancel()
    let again = DispatchWorkItem { [weak self] in
      if let self, self.needsKey, self.active { self.askForKeyframe() }
    }
    askAgain = again
    queue.asyncAfter(deadline: .now() + (wait > 0 ? wait : 2), execute: again)
  }
}
