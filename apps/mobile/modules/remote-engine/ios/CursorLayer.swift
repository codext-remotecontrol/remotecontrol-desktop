import UIKit

/// The computer's pointer, drawn by the phone so that it moves with the finger.
final class CursorLayer: CALayer {
  /// Smaller is hard to find on a phone, larger covers what it points at.
  private static let heights: ClosedRange<CGFloat> = 16...64
  private var shape = CursorLayer.arrow

  override init() {
    super.init()
    contentsGravity = .resize
    zPosition = 1
    show(CursorLayer.arrow)
  }

  override init(layer: Any) { super.init(layer: layer) }

  @available(*, unavailable)
  required init?(coder: NSCoder) { fatalError() }

  func set(_ shape: CursorShape?) {
    let shape = shape ?? CursorLayer.arrow
    if shape.id != self.shape.id { show(shape) }
  }

  private func show(_ shape: CursorShape) {
    self.shape = shape
    contents = shape.image
    let (w, h) = (CGFloat(shape.image.width), CGFloat(shape.image.height))
    anchorPoint = CGPoint(x: shape.hotSpot.x / w, y: shape.hotSpot.y / h)
  }

  /// `scale`: points per pixel of the shared display.
  func place(at p: CGPoint, scale: CGFloat) {
    // Core Animation throws on anything else.
    guard p.x.isFinite, p.y.isFinite, scale.isFinite else { return }
    let (w, h) = (CGFloat(shape.image.width), CGFloat(shape.image.height))
    let height = (h * scale).clamped(Self.heights.lowerBound, Self.heights.upperBound)
    bounds.size = CGSize(width: w * height / h, height: height)
    position = p
  }

  /// Until the computer has sent its pointer, or when it has none.
  private static let arrow: CursorShape = {
    let path = UIBezierPath()
    path.move(to: CGPoint(x: 1, y: 1))
    for (x, y) in [(1, 17), (4.8, 13.4), (7.4, 19.4), (10, 18.3), (7.5, 12.4), (12.6, 12.4)] {
      path.addLine(to: CGPoint(x: x, y: y))
    }
    path.close()
    path.lineWidth = 1.4
    path.lineJoinStyle = .round
    let format = UIGraphicsImageRendererFormat()
    format.scale = 3
    let image = UIGraphicsImageRenderer(size: CGSize(width: 14, height: 21), format: format).image { _ in
      UIColor.black.setFill()
      UIColor.white.setStroke()
      path.fill()
      path.stroke()
    }
    return CursorShape(id: 0, image: image.cgImage!, hotSpot: CGPoint(x: 3, y: 3))
  }()
}
