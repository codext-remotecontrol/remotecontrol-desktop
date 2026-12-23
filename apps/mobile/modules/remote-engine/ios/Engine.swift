import Foundation
internal import RcMobile

/// The engine's process-wide functions.
enum Engine {
  /// Not visible in the Files app, unlike Documents.
  static let privateFolder = try? FileManager.default.url(
    for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)

  static func start(deviceName: String, appVersion: String) -> Bool {
    guard var dir = privateFolder?.appendingPathComponent("RemoteControl", isDirectory: true) else { return false }
    try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    // The identity key belongs to this phone: a restored backup must not make two phones the same one.
    var values = URLResourceValues()
    values.isExcludedFromBackup = true
    try? dir.setResourceValues(values)
    return rc_init(JSON.string(["dataDir": dir.path, "deviceName": deviceName, "appVersion": appVersion]))
  }

  static func fingerprint() -> String {
    take(rc_fingerprint()) ?? ""
  }

  static func hostFingerprint(_ id: String) -> String? {
    take(rc_host_fingerprint(id))
  }

  static func forgetHost(_ id: String) {
    rc_forget_host(id)
  }

  static func presence(_ ids: [String], relay: String?) async -> [String: Any] {
    await reply { ctx, done in rc_presence(relay, JSON.string(ids), ctx, done) }
  }

  static func checkRelay(_ url: String) async -> [String: Any] {
    await reply { ctx, done in rc_check_relay(url, ctx, done) }
  }

  static func take(_ s: UnsafeMutablePointer<CChar>?) -> String? {
    guard let s else { return nil }
    defer { rc_string_free(s) }
    return String(cString: s)
  }

  private final class Reply {
    let done: ([String: Any]) -> Void
    init(_ done: @escaping ([String: Any]) -> Void) { self.done = done }
  }

  private static func reply(
    _ call: (UnsafeMutableRawPointer, @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<CChar>?) -> Void) -> Void
  ) async -> [String: Any] {
    await withCheckedContinuation { continuation in
      let ctx = Unmanaged.passRetained(Reply { continuation.resume(returning: $0) }).toOpaque()
      call(ctx) { ctx, json in
        guard let ctx else { return }
        Unmanaged<Reply>.fromOpaque(ctx).takeRetainedValue().done(JSON.object(json))
      }
    }
  }
}

enum JSON {
  static func string(_ value: Any) -> String {
    guard let data = try? JSONSerialization.data(withJSONObject: value) else { return "null" }
    return String(decoding: data, as: UTF8.self)
  }

  static func object(_ json: UnsafePointer<CChar>?) -> [String: Any] {
    guard let json else { return [:] }
    let data = Data(bytesNoCopy: UnsafeMutableRawPointer(mutating: json), count: strlen(json), deallocator: .none)
    return (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] ?? [:]
  }
}

/// JavaScript hands over file:// URIs, the engine wants paths.
func filePath(_ uri: String) -> String {
  guard uri.hasPrefix("file:") else { return uri }
  return URL(string: uri)?.path ?? String(uri.dropFirst("file://".count)).removingPercentEncoding ?? uri
}
