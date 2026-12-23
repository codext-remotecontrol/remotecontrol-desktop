import CoreVideo
import Metal
import QuartzCore
import os

/// Draws decoded pictures into a `CAMetalLayer` on its own queue. If pictures come faster than the screen shows them
/// it skips to the newest, so nothing queues up.
final class PictureRenderer {
  let layer = CAMetalLayer()
  /// On the main thread, after the first picture and after each one of another size: its size in pixels.
  var drawn: (@MainActor (CGSize) -> Void)?
  /// On the main thread, when pictures start to come after a pause.
  var woke: (@MainActor () -> Void)?

  private struct Pending {
    var picture: CVPixelBuffer?
    var scheduled = false
    var active = true
    var size = CGSize.zero
    var reported = CGSize.zero
    var drawnAt: CFTimeInterval = 0
    var awake = false
  }

  private let pending = OSAllocatedUnfairLock(uncheckedState: Pending())
  private let queue = DispatchQueue(label: "remotecontrol.draw", qos: .userInteractive)
  private var cache: CVMetalTextureCache?

  init() {
    layer.device = Metal.device
    layer.pixelFormat = .bgra8Unorm
    layer.colorspace = CGColorSpace(name: CGColorSpace.sRGB)
    layer.isOpaque = true
    layer.framebufferOnly = true
    // One picture on screen, one on its way: a third would only add a frame of delay.
    layer.maximumDrawableCount = 2
    if let device = Metal.device { CVMetalTextureCacheCreate(nil, nil, device, nil, &cache) }
  }

  func show(_ picture: CVPixelBuffer) {
    pending.withLockUnchecked { $0.picture = picture }
    schedule()
  }

  /// The size the picture has on the screen, in pixels. It is drawn at that size, but never larger than it is, so
  /// small screens get a properly filtered picture and the compositor shows it 1:1.
  func setDisplaySize(_ size: CGSize) {
    let changed = pending.withLockUnchecked { p in
      defer { p.size = size }
      return p.size != size
    }
    if changed { schedule() }
  }

  func suspend() {
    pending.withLockUnchecked { $0.active = false }
    queue.sync {}
  }

  func resume() {
    pending.withLockUnchecked { $0.active = true }
    schedule()
  }

  private func schedule() {
    let start = pending.withLockUnchecked { p in
      guard p.active, p.picture != nil, !p.scheduled else { return false }
      p.scheduled = true
      return true
    }
    if start { queue.async { [weak self] in self?.draw() } }
  }

  private func draw() {
    autoreleasepool {
      let (first, size) = pending.withLockUnchecked { ($0.picture, $0.size) }
      if let first { fitDrawable(to: first, shown: size) }
      // Waits while both drawables are in use, so the picture is picked only after it.
      let drawable = first == nil ? nil : layer.nextDrawable()
      let picture = pending.withLockUnchecked { p in
        p.scheduled = false
        return p.active ? p.picture : nil
      }
      guard let drawable, let picture else { return }
      render(picture, to: drawable)
    }
  }

  private func fitDrawable(to picture: CVPixelBuffer, shown: CGSize) {
    let full = picture.size
    let size =
      shown.width < 1
      ? full
      : CGSize(width: min(full.width, shown.width.rounded()), height: min(full.height, shown.height.rounded()))
    if layer.drawableSize != size { layer.drawableSize = size }
  }

  private func render(_ picture: CVPixelBuffer, to drawable: CAMetalDrawable) {
    guard let luma = texture(picture, plane: 0, .r8Unorm), let chroma = texture(picture, plane: 1, .rg8Unorm),
      let pipeline = Metal.pipeline, let commands = Metal.queue?.makeCommandBuffer()
    else { return }
    let target = drawable.texture
    let pass = MTLRenderPassDescriptor()
    pass.colorAttachments[0].texture = target
    pass.colorAttachments[0].loadAction = .dontCare
    pass.colorAttachments[0].storeAction = .store
    guard let encoder = commands.makeRenderCommandEncoder(descriptor: pass) else { return }
    let size = picture.size
    let shrink = max(size.width / CGFloat(target.width), size.height / CGFloat(target.height))
    var settings = PictureSettings(
      pixel: SIMD2(1 / Float(target.width), 1 / Float(target.height)),
      taps: Int32(min(4, max(1, shrink.rounded(.up)))),
      bt709: picture.usesBt709 ? 1 : 0)
    encoder.setRenderPipelineState(pipeline)
    encoder.setFragmentTexture(CVMetalTextureGetTexture(luma), index: 0)
    encoder.setFragmentTexture(CVMetalTextureGetTexture(chroma), index: 1)
    encoder.setFragmentBytes(&settings, length: MemoryLayout<PictureSettings>.stride, index: 0)
    encoder.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3)
    encoder.endEncoding()
    commands.addCompletedHandler { [weak self] _ in
      // The GPU reads the picture until here.
      withExtendedLifetime((picture, luma, chroma)) {}
      self?.report(size)
    }
    commands.present(drawable)
    commands.commit()
  }

  private func texture(_ picture: CVPixelBuffer, plane: Int, _ format: MTLPixelFormat) -> CVMetalTexture? {
    guard let cache else { return nil }
    var texture: CVMetalTexture?
    CVMetalTextureCacheCreateTextureFromImage(
      nil, cache, picture, nil, format, CVPixelBufferGetWidthOfPlane(picture, plane),
      CVPixelBufferGetHeightOfPlane(picture, plane), plane, &texture)
    return texture
  }

  /// False when no picture came for a while; `woke` tells about the next one.
  func isAwake(at now: CFTimeInterval) -> Bool {
    pending.withLockUnchecked { p in
      if now - p.drawnAt > 1 { p.awake = false }
      return p.awake
    }
  }

  private func report(_ size: CGSize) {
    let (new, wake) = pending.withLockUnchecked { p in
      defer { (p.reported, p.awake, p.drawnAt) = (size, true, CACurrentMediaTime()) }
      return (p.reported != size, !p.awake)
    }
    guard new || wake else { return }
    DispatchQueue.main.async { [weak self] in
      if new { self?.drawn?(size) }
      if wake { self?.woke?() }
    }
  }
}

extension CVPixelBuffer {
  var size: CGSize { CGSize(width: CVPixelBufferGetWidth(self), height: CVPixelBufferGetHeight(self)) }

  fileprivate var usesBt709: Bool {
    let matrix = CVBufferCopyAttachment(self, kCVImageBufferYCbCrMatrixKey, nil) as? String
    return matrix == kCVImageBufferYCbCrMatrix_ITU_R_709_2 as String
  }
}

private struct PictureSettings {
  var pixel: SIMD2<Float>
  var taps: Int32
  var bt709: Int32
}

/// Shared by all pictures. Compiled from source, because static pods can't ship a Metal library.
enum Metal {
  static let device = MTLCreateSystemDefaultDevice()
  static let queue = device?.makeCommandQueue()

  static let pipeline: MTLRenderPipelineState? = {
    guard let device, let library = try? device.makeLibrary(source: source, options: nil) else { return nil }
    let d = MTLRenderPipelineDescriptor()
    d.vertexFunction = library.makeFunction(name: "corner")
    d.fragmentFunction = library.makeFunction(name: "picture")
    d.colorAttachments[0].pixelFormat = .bgra8Unorm
    return try? device.makeRenderPipelineState(descriptor: d)
  }()

  /// Takes a few milliseconds, so not in front of the first picture.
  static func warmUp() {
    DispatchQueue.global(qos: .userInitiated).async { _ = (pipeline, queue) }
  }

  private static let source = """
    #include <metal_stdlib>
    using namespace metal;

    struct Corner { float4 position [[position]]; float2 uv; };
    struct Settings { float2 pixel; int taps; int bt709; };

    vertex Corner corner(uint i [[vertex_id]]) {
      float2 p = float2((i << 1) & 2, i & 2);
      return { float4(p.x * 2 - 1, 1 - p.y * 2, 0, 1), p };
    }

    // Averages the area under each output pixel: one bilinear read covers at most two source pixels per axis.
    fragment float4 picture(Corner in [[stage_in]], texture2d<float> luma [[texture(0)]],
                            texture2d<float> chroma [[texture(1)]], constant Settings &s [[buffer(0)]]) {
      constexpr sampler linear(filter::linear, address::clamp_to_edge);
      float3 ycc = 0;
      for (int y = 0; y < s.taps; y++) {
        for (int x = 0; x < s.taps; x++) {
          float2 uv = in.uv + ((float2(x, y) + 0.5) / s.taps - 0.5) * s.pixel;
          ycc += float3(luma.sample(linear, uv).r, chroma.sample(linear, uv).rg);
        }
      }
      ycc = ycc / (s.taps * s.taps) - float3(16.0, 128.0, 128.0) / 255.0;
      float2 r = s.bt709 ? float2(0, 1.7927) : float2(0, 1.5960);
      float2 g = s.bt709 ? float2(-0.2132, -0.5329) : float2(-0.3918, -0.8130);
      float2 b = s.bt709 ? float2(2.1124, 0) : float2(2.0172, 0);
      float3 rgb = 1.1644 * ycc.x + float3(dot(r, ycc.yz), dot(g, ycc.yz), dot(b, ycc.yz));
      return float4(saturate(rgb), 1);
    }
    """
}
