import CoreImage
import UniformTypeIdentifiers
import UIKit

/// Saves the current picture for previews and screenshots.
enum Snapshot {
  private static let context = CIContext(options: [.cacheIntermediates: false])

  private static let timestamp: DateFormatter = {
    let formatter = DateFormatter()
    formatter.locale = Locale(identifier: "en_US_POSIX")
    formatter.dateFormat = "yyyy-MM-dd HH.mm.ss"
    return formatter
  }()

  static func save(_ picture: CVPixelBuffer, maxWidth: CGFloat?, png: Bool) throws -> URL {
    var image = CIImage(cvPixelBuffer: picture)
    if let maxWidth, maxWidth >= 1, image.extent.width > maxWidth {
      image = image.transformed(by: CGAffineTransform(scaleX: maxWidth / image.extent.width, y: maxWidth / image.extent.width), highQualityDownsample: true)
      image = image.cropped(to: image.extent.integral.intersection(image.extent.insetBy(dx: 0.5, dy: 0.5).integral))
    }
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    // Whoever wanted to keep one has copied it by then.
    removeFiles(olderThan: 3600)
    // People see the name of a screenshot when they share it; the engine names recordings the same way.
    let name = png ? "RemoteControl - \(timestamp.string(from: Date()))" : UUID().uuidString
    let url = folder.appendingPathComponent(name).appendingPathExtension(png ? "png" : "jpg")
    let space = CGColorSpace(name: CGColorSpace.sRGB)!
    if png {
      try context.writePNGRepresentation(of: image, to: url, format: .RGBA8, colorSpace: space)
    } else {
      let quality = CIImageRepresentationOption(rawValue: kCGImageDestinationLossyCompressionQuality as String)
      try context.writeJPEGRepresentation(of: image, to: url, colorSpace: space, options: [quality: 0.8])
    }
    return url
  }

  /// Those of earlier runs.
  static func removeAll() {
    removeFiles(olderThan: 0)
  }

  private static var folder: URL {
    FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
      .appendingPathComponent("snapshots", isDirectory: true)
  }

  private static func removeFiles(olderThan seconds: TimeInterval) {
    let files = try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: [.creationDateKey])
    for file in files ?? [] {
      let created = (try? file.resourceValues(forKeys: [.creationDateKey]))?.creationDate ?? .distantPast
      if created.timeIntervalSinceNow <= -seconds { try? FileManager.default.removeItem(at: file) }
    }
  }
}
