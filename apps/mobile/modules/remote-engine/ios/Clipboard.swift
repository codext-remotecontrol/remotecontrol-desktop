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
  static func send(to session: Session, paste: Bool) -> String {
    let board = UIPasteboard.general
    if board.hasStrings, let text = board.string, !text.isEmpty {
      session.clipboard(text: text, paste: paste)
      return "text"
    }
    if board.hasImages, let png = png(from: board) {
      session.clipboard(png: png, paste: paste)
      return "image"
    }
    return "empty"
  }

  private static func png(from board: UIPasteboard) -> Data? {
    if let png = board.data(forPasteboardType: "public.png") { return png }
    guard let image = board.image else { return nil }
    if image.imageOrientation == .up { return image.pngData() }
    let format = UIGraphicsImageRendererFormat()
    format.scale = image.scale
    return UIGraphicsImageRenderer(size: image.size, format: format).pngData { _ in image.draw(at: .zero) }
  }
}
