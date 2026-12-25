import AVFoundation
import os

/// Plays a session's sound (48 kHz stereo) with a small buffer. It holds the audio session only while sound comes in.
final class SoundPlayer {
  private let ring = SoundRing()
  private let queue = DispatchQueue(label: "remotecontrol.sound", qos: .userInitiated)

  // Only on `queue`.
  private var engine: AVAudioEngine?
  private var observers: [NSObjectProtocol] = []
  private var idleTimer: DispatchSourceTimer?

  private static let idleSeconds = 2.0

  /// Interleaved stereo, from an engine thread.
  func push(_ pcm: UnsafeBufferPointer<Float>) {
    if ring.write(pcm) { queue.async { [weak self] in self?.start() } }
  }

  /// Why nothing may play, although packets still come in.
  struct Block: OptionSet {
    let rawValue: Int
    static let switchedOff = Block(rawValue: 1)
    static let background = Block(rawValue: 2)
  }

  func block(_ reason: Block) {
    ring.blocked { $0.insert(reason) }
    stop()
  }

  func allow(_ reason: Block) {
    ring.blocked { $0.remove(reason) }
  }

  func stop() {
    queue.async { [self] in tearDown() }
  }

  private func start() {
    guard engine == nil, ring.isOpen else { return }
    let session = AVAudioSession.sharedInstance()
    let engine = AVAudioEngine()
    guard
      let format = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 48_000, channels: 2, interleaved: false)
    else { return }
    let ring = ring
    let source = AVAudioSourceNode(format: format) { silence, _, frames, buffers in
      silence.pointee = ObjCBool(!ring.read(Int(frames), into: UnsafeMutableAudioBufferListPointer(buffers)))
      return noErr
    }
    do {
      try session.setCategory(.playback, options: .mixWithOthers)
      try? session.setPreferredIOBufferDuration(0.005)
      try session.setActive(true)
      engine.attach(source)
      engine.connect(source, to: engine.mainMixerNode, format: format)
      try engine.start()
    } catch {
      // A phone call has the sound; the next packets try again.
      ring.close(for: 0.5)
      return
    }
    self.engine = engine
    observe(engine)
    let timer = DispatchSource.makeTimerSource(queue: queue)
    timer.schedule(deadline: .now() + Self.idleSeconds, repeating: Self.idleSeconds)
    timer.setEventHandler { [weak self] in
      if let self, self.ring.idleFor > Self.idleSeconds { self.tearDown() }
    }
    timer.resume()
    idleTimer = timer
  }

  private func observe(_ engine: AVAudioEngine) {
    let center = NotificationCenter.default
    // Another output with another sample rate: the engine has stopped itself.
    let restart: (Notification) -> Void = { [weak self] _ in
      self?.queue.async { self?.tearDown(releaseSession: false) }
    }
    observers = [
      center.addObserver(forName: .AVAudioEngineConfigurationChange, object: engine, queue: nil, using: restart),
      center.addObserver(
        forName: AVAudioSession.mediaServicesWereResetNotification, object: nil, queue: nil, using: restart),
      center.addObserver(forName: AVAudioSession.interruptionNotification, object: nil, queue: nil, using: restart),
    ]
  }

  /// Sound that still comes in starts it again.
  private func tearDown(releaseSession: Bool = true) {
    idleTimer?.cancel()
    idleTimer = nil
    observers.forEach(NotificationCenter.default.removeObserver)
    observers = []
    let running = engine != nil
    engine?.stop()
    engine = nil
    // Packets still on their way must not start it again after `stop`.
    ring.close(for: releaseSession ? 0.5 : 0)
    if running, releaseSession {
      // Fails while another session still plays, and then it should.
      try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }
  }
}

/// Between the engine's thread and the audio thread. The lock is only held to copy a few milliseconds of samples.
private final class SoundRing: @unchecked Sendable {
  private static let capacity = 48_000
  /// Frames to collect before playing starts.
  private static let target = 48 * 60
  /// More than this is cut to half. Up to here a pause in the network leaves the buffer as long as the pause was, so the
  /// next one is not heard.
  private static let limit = 48 * 300
  /// What was not needed for so many frames is only delay.
  private static let remembered = 48_000 * 20

  private struct State {
    var start = 0
    var count = 0
    var playing = false
    var lowest = 0
    var played = 0
    var open = false
    var opening = false
    var blocked: SoundPlayer.Block = []
    var wroteAt = DispatchTime.now()
    var openAgainAt = DispatchTime(uptimeNanoseconds: 0)
  }

  private let lock = OSAllocatedUnfairLock(initialState: State())
  private let samples = UnsafeMutablePointer<Float>.allocate(capacity: SoundRing.capacity * 2)

  deinit { samples.deallocate() }

  var isOpen: Bool { lock.withLock { $0.open } }

  var idleFor: Double {
    lock.withLock { Double(DispatchTime.now().uptimeNanoseconds - $0.wroteAt.uptimeNanoseconds) / 1e9 }
  }

  /// True when somebody has to start playing.
  func write(_ pcm: UnsafeBufferPointer<Float>) -> Bool {
    let frames = min(pcm.count / 2, Self.capacity)
    guard frames > 0, let from = pcm.baseAddress else { return false }
    return lock.withLockUnchecked { s in
      guard s.blocked.isEmpty else { return false }
      let now = DispatchTime.now()
      s.wroteAt = now
      if s.count + frames > Self.limit {
        Self.skip(min(s.count, s.count + frames - Self.limit / 2), &s)
      }
      let at = (s.start + s.count) % Self.capacity
      let first = min(frames, Self.capacity - at)
      (samples + at * 2).update(from: from, count: first * 2)
      samples.update(from: from + first * 2, count: (frames - first) * 2)
      s.count += frames
      guard !s.open, now >= s.openAgainAt else { return false }
      s.open = true
      s.opening = true
      return true
    }
  }

  /// Fills the buffers, with silence where there is no sound. False when it is all silence.
  func read(_ frames: Int, into buffers: UnsafeMutableAudioBufferListPointer) -> Bool {
    guard buffers.count == 2, let left = buffers[0].mData?.assumingMemoryBound(to: Float.self),
      let right = buffers[1].mData?.assumingMemoryBound(to: Float.self)
    else { return false }
    let got = lock.withLockUnchecked { s -> Int in
      if !s.playing {
        s.playing = s.count >= Self.target
        if s.playing, s.opening {
          // What piled up while the output opened is only delay.
          Self.skip(s.count - Self.target, &s)
          s.opening = false
        }
        s.lowest = s.count
        s.played = 0
      }
      guard s.playing else { return 0 }
      Self.catchUp(&s)
      let n = min(frames, s.count)
      for i in 0..<n {
        let at = (s.start + i) % Self.capacity * 2
        left[i] = samples[at]
        right[i] = samples[at + 1]
      }
      Self.skip(n, &s)
      if n < frames { s.playing = false }
      return n
    }
    if got < frames {
      (left + got).update(repeating: 0, count: frames - got)
      (right + got).update(repeating: 0, count: frames - got)
    }
    return got > 0
  }

  private static func skip(_ frames: Int, _ s: inout State) {
    s.start = (s.start + frames) % capacity
    s.count -= frames
    s.played += frames
    s.lowest = min(s.lowest, s.count)
  }

  private static func catchUp(_ s: inout State) {
    guard s.played >= remembered else { return }
    if s.lowest > target { skip(s.lowest - target / 3, &s) }
    s.lowest = s.count
    s.played = 0
  }

  func blocked(_ change: (inout SoundPlayer.Block) -> Void) {
    lock.withLockUnchecked { change(&$0.blocked) }
  }

  /// The next sound opens it again, but not before `seconds` are over.
  func close(for seconds: Double) {
    lock.withLock {
      $0.openAgainAt = .now() + seconds
      $0.open = false
      $0.playing = false
      $0.count = 0
    }
  }
}
