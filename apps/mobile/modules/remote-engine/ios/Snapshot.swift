import CoreImage
import UniformTypeIdentifiers
import UIKit

/// Saves the current picture for previews and screenshots.
enum Snapshot {
  private static let context = CIContext(options: [.cacheIntermediates: false])

  static func save(_ picture: CVPixelBuffer, maxWidth: CGFloat?, png: Bool) throws -> URL {
    var image = CIImage(cvPixelBuffer: picture)
    if let maxWidth, maxWidth >= 1, image.extent.width > maxWidth {
      image = image.transformed(by: CGAffineTransform(scaleX: maxWidth / image.extent.width, y: maxWidth / image.extent.width), highQualityDownsample: true)
      image = image.cropped(to: image.extent.integral.intersection(image.extent.insetBy(dx: 0.5, dy: 0.5).integral))
    }
    let folder = try FileManager.default.url(
      for: .cachesDirectory, in: .userDomainMask, appropriateFor: nil, create: true
    ).appendingPathComponent("snapshots", isDirectory: true)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    removeOld(in: folder)
    let url = folder.appendingPathComponent(UUID().uuidString).appendingPathExtension(png ? "png" : "jpg")
    let space = CGColorSpace(name: CGColorSpace.sRGB)!
    if png {
      try context.writePNGRepresentation(of: image, to: url, format: .RGBA8, colorSpace: space)
    } else {
      let quality = CIImageRepresentationOption(rawValue: kCGImageDestinationLossyCompressionQuality as String)
      try context.writeJPEGRepresentation(of: image, to: url, colorSpace: space, options: [quality: 0.8])
    }
    return url
  }

  /// Whoever wanted to keep one has copied it by now.
  private static func removeOld(in folder: URL) {
    let files = try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: [.creationDateKey])
    for file in files ?? [] {
      let created = (try? file.resourceValues(forKeys: [.creationDateKey]))?.creationDate ?? .distantPast
      if created.timeIntervalSinceNow < -3600 { try? FileManager.default.removeItem(at: file) }
    }
  }
}
