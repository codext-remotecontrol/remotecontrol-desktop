import ExpoModulesCore
import UIKit
import UniformTypeIdentifiers

enum Clipboard {
  static func write(text: String) {
    write(text, .utf8PlainText)
  }

  static func write(png: Data) {
    write(png, .png)
  }

  /// What a computer copied must not travel on to the person's other devices.
  private static func write(_ content: Any, _ type: UTType) {
    DispatchQueue.main.async {
      UIPasteboard.general.setItems([[type.identifier: content]], options: [.localOnly: true])
    }
  }

  /// Sends the phone's clipboard. Reading may show the system's paste prompt and wait for the answer, so this must
  /// not run on the main thread.
  static func send(to session: Session, paste: Bool) throws -> String {
    let board = UIPasteboard.general
    if board.hasStrings, let text = board.string, !text.isEmpty {
      if session.clipboard(text: text, paste: paste) { return "text" }
    } else if board.hasImages, let png = png(from: board) {
      if session.clipboard(png: png, paste: paste) { return "image" }
    } else {
      return "empty"
    }
    throw Exception(
      name: "ClipboardException", description: "The computer did not take the clipboard", code: "ERR_CLIPBOARD")
  }

  /// Larger pictures, such as photos from the camera, would be over the engine's limit.
  private static let maxSide: CGFloat = 3000

  private static func png(from board: UIPasteboard) -> Data? {
    guard let image = board.image else { return nil }
    let pixels = CGSize(width: image.size.width * image.scale, height: image.size.height * image.scale)
    let shrink = min(1, maxSide / max(pixels.width, pixels.height))
    if shrink == 1, image.imageOrientation == .up {
      return board.data(forPasteboardType: UTType.png.identifier) ?? image.pngData()
    }
    let format = UIGraphicsImageRendererFormat()
    format.scale = 1
    format.preferredRange = .standard
    let size = CGSize(width: (pixels.width * shrink).rounded(), height: (pixels.height * shrink).rounded())
    return UIGraphicsImageRenderer(size: size, format: format).pngData { _ in
      image.draw(in: CGRect(origin: .zero, size: size))
    }
  }
}
