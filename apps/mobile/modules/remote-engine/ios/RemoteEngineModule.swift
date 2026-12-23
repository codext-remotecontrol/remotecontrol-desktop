import ExpoModulesCore

public class RemoteEngineModule: Module {
  struct StartOptions: Record {
    @Field var deviceName: String = ""
    @Field var appVersion: String = ""
  }

  struct ClipboardOptions: Record {
    @Field var paste: Bool = false
  }

  struct SnapshotOptions: Record {
    @Field var maxWidth: Double?
    @Field var format: String = "jpeg"
  }

  /// Reading the clipboard can wait for the person's answer.
  private let clipboard = DispatchQueue(label: "remotecontrol.clipboard", qos: .userInitiated)

  public func definition() -> ModuleDefinition {
    Name("RemoteEngine")

    Events("onSessionEvent")

    Constant("privateDir") { () -> String? in
      Engine.privateFolder?.absoluteString.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
    }

    OnDestroy {
      for session in Sessions.all { Sessions.disconnect(session.id) }
    }

    OnAppEntersBackground {
      for session in Sessions.all { session.suspend() }
    }

    OnAppEntersForeground {
      for session in Sessions.all { session.resume() }
    }

    Function("initialize") { (options: StartOptions) -> Bool in
      Metal.warmUp()
      DispatchQueue.global(qos: .utility).async { Snapshot.removeAll() }
      return Engine.start(deviceName: options.deviceName, appVersion: options.appVersion)
    }

    Function("fingerprint") { Engine.fingerprint() }

    Function("hostFingerprint") { (id: String) -> String? in Engine.hostFingerprint(id) }

    Function("forgetHost") { (id: String) in Engine.forgetHost(id) }

    AsyncFunction("presence") { (ids: [String], relay: String?) async throws -> [String: Any] in
      let answer = await Engine.presence(ids, relay: relay)
      guard let devices = answer["devices"] as? [String: Any] else { throw failure(answer) }
      return devices
    }

    AsyncFunction("checkRelay") { (url: String) async -> [String: Any] in
      var answer = await Engine.checkRelay(url).filter { !($0.value is NSNull) }
      answer["latencyMs"] = answer.removeValue(forKey: "latency_ms")
      if answer["ok"] == nil { answer["ok"] = false }
      return answer
    }

    AsyncFunction("wake") { (_: [String]) -> Int in
      // Needs com.apple.developer.networking.multicast, which Apple grants on request only.
      throw Exception(
        name: "UnsupportedException", description: "iOS does not let apps send wake-on-LAN broadcasts",
        code: "ERR_UNSUPPORTED")
    }

    Function("connect") { [weak self] (options: [String: Any]) -> String in
      // Undefined and null mean the engine's default.
      var options = options.filter { !($0.value is NSNull) }
      if let dir = options["downloadsDir"] as? String { options["downloadsDir"] = filePath(dir) }
      let session = Sessions.connect(options) { id, event in
        self?.sendEvent("onSessionEvent", ["session": id, "event": event])
      }
      guard let session else {
        throw Exception(
          name: "ConnectException", description: "The engine is not initialized or the options are invalid",
          code: "ERR_CONNECT")
      }
      return session
    }

    Function("disconnect") { (id: String) in Sessions.disconnect(id) }

    Function("command") { (id: String, command: [String: Any]) in
      var command = command.filter { !($0.value is NSNull) }
      if let paths = command["paths"] as? [String] { command["paths"] = paths.map(filePath) }
      if let dir = command["dir"] as? String { command["dir"] = filePath(dir) }
      if let dir = command["saveDir"] as? String { command["saveDir"] = filePath(dir) }
      guard let session = Sessions[id] else { return }
      if !session.command(command) {
        throw Exception(
          name: "CommandException", description: "Unknown command \(command["t"] ?? "")", code: "ERR_COMMAND")
      }
    }

    Function("retryWithPassword") { (id: String, password: String) in Sessions[id]?.retry(password: password) }

    Function("acceptHostKey") { (id: String) in Sessions[id]?.acceptHostKey() }

    Function("offeredFingerprint") { (id: String) -> String? in Sessions[id]?.offeredFingerprint() }

    Function("text") { (id: String, text: String) in
      Sessions[id]?.text(text)
      forgetTyping(id)
    }

    Function("tapKey") { (id: String, modifiers: Int, code: String) in
      Sessions[id]?.tapKey(code, Modifiers(rawValue: UInt32(modifiers)))
      forgetTyping(id)
    }

    Function("keyDown") { (id: String, code: String) in
      Sessions[id]?.key(code, down: true)
      forgetTyping(id)
    }

    Function("keyUp") { (id: String, code: String) in Sessions[id]?.key(code, down: false) }

    AsyncFunction("sendClipboard") { (id: String, options: ClipboardOptions) -> String in
      guard let session = Sessions[id] else { return "empty" }
      return try Clipboard.send(to: session, paste: options.paste)
    }.runOnQueue(clipboard)

    AsyncFunction("snapshot") { (id: String, options: SnapshotOptions) -> String? in
      guard let picture = Sessions[id]?.video.latest else { return nil }
      return try Snapshot.save(picture, maxWidth: options.maxWidth.map { CGFloat($0) }, png: options.format == "png")
        .absoluteString
    }.runOnQueue(.global(qos: .userInitiated))

    View(ScreenView.self) {
      Events(
        "onFirstFrame", "onModifiersUsed", "onKeyboardClosed", "onKeyboardOutside", "onZoomChange", "onToggleControls", "onInteraction")

      Prop("session") { (view: ScreenView, id: String) in view.sessionId = id }
      Prop("pointerMode") { (view: ScreenView, mode: String) in view.pointerMode = PointerMode(rawValue: mode) ?? .touch }
      Prop("keyboard") { (view: ScreenView, shown: Bool) in view.wantsKeyboard = shown }
      Prop("inputEnabled") { (view: ScreenView, on: Bool?) in view.inputEnabled = on ?? true }
      Prop("modifiers") { (view: ScreenView, bits: Int) in view.modifiers = Modifiers(rawValue: UInt32(bits)) }
      Prop("naturalScrolling") { (view: ScreenView, on: Bool) in view.naturalScrolling = on }
      Prop("pointerSpeed") { (view: ScreenView, speed: Double) in view.pointerSpeed = CGFloat(speed).clamped(0.5, 3) }
      Prop("scrollSpeed") { (view: ScreenView, speed: Double) in view.scrollSpeed = CGFloat(speed).clamped(0.5, 3) }
      Prop("haptics") { (view: ScreenView, on: Bool) in view.haptics = on }
      Prop("obscured") { (view: ScreenView, o: ScreenView.Obscured) in
        view.obscured = UIEdgeInsets(top: o.top, left: o.left, bottom: o.bottom, right: o.right)
      }

      AsyncFunction("resetZoom") { (view: ScreenView) in view.resetZoom() }
    }
  }
}

/// Keys from the key bar move the caret, so the keyboard's context is void.
private func forgetTyping(_ id: String) {
  guard let session = Sessions[id] else { return }
  DispatchQueue.main.async { session.screen?.typing.forget() }
}

private func failure(_ answer: [String: Any]) -> Exception {
  Exception(
    name: "EngineException", description: answer["error"] as? String ?? "The engine did not answer", code: "ERR_ENGINE")
}
