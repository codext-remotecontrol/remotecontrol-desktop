import UIKit

/// The on-screen keyboard types through `typing`; otherwise the view itself has the focus, so that a connected
/// keyboard works without one on the screen.
extension ScreenView {
  func setUpKeyboard() {
    typing.typed = { [weak self] in self?.type($0) }
    typing.backspaced = { [weak self] in self?.backspace($0, replacing: $1) }
    typing.lost = { [weak self] in self?.keyboardLost() }
    typing.pressesChanged = { [weak self] presses, down in
      guard let self else { return false }
      return down ? self.keys.began(presses) : self.keys.ended(presses)
    }
    NotificationCenter.default.addObserver(
      self, selector: #selector(keyboardMoved), name: UIResponder.keyboardWillChangeFrameNotification, object: nil)
  }

  // MARK: Focus

  override var canBecomeFirstResponder: Bool { inputEnabled }

  @discardableResult
  override func resignFirstResponder() -> Bool {
    let resigned = super.resignFirstResponder()
    if resigned { releaseKeys() }
    return resigned
  }

  func updateFocus() {
    guard window != nil else { return }
    if !inputEnabled {
      typing.close()
      resignFirstResponder()
    } else if wantsKeyboard {
      typing.open()
      checkKeyboard(after: 2)
    } else if typing.isFirstResponder {
      typing.close()
      becomeFirstResponder()
    } else {
      takeFreeFocus()
    }
  }

  func takeFocus() {
    guard inputEnabled else { return }
    if wantsKeyboard {
      if !typing.isFirstResponder { typing.open() }
    } else if !isFirstResponder {
      becomeFirstResponder()
    }
  }

  private func takeFreeFocus() {
    // Behind an open sheet nobody would see where the keys go; iOS gives the focus back when it closes.
    guard window?.rootViewController?.presentedViewController == nil else { return }
    if UIResponder.first == nil { becomeFirstResponder() }
  }

  private func keyboardLost() {
    releaseKeys()
    if wantsKeyboard { onKeyboardClosed() }
    DispatchQueue.main.async { [weak self] in
      if self?.window != nil { self?.takeFreeFocus() }
    }
  }

  private func releaseKeys() {
    guard keys.hasPressedKeys else { return }
    keys.reset()
    session?.releaseAll()
  }

  /// The only message that a floating keyboard sends, too. What a real keyboard leaves on the screen is a flat bar.
  @objc private func keyboardMoved(_ n: Notification) {
    let frame = n.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect ?? .zero
    keyboardFrame = frame.intersection(window?.screen.bounds ?? .zero).height > 100 ? frame : .null
    measureKeyboard()
    if keyboardFrame.isNull { checkKeyboard(after: 0.5) }
  }

  /// In a window that is smaller than the screen, a part of the keyboard or all of it lies beside the window.
  func measureKeyboard() {
    guard !keyboardFrame.isNull, let window else { return }
    let inside = window.bounds.intersection(window.convert(keyboardFrame, from: window.screen.coordinateSpace)).height
    let outside = (keyboardFrame.height - inside).rounded()
    guard outside != keyboardOutside else { return }
    keyboardOutside = outside
    onKeyboardOutside(["height": outside])
  }

  /// Without a keyboard on the screen, somebody closed it or a hardware keyboard replaced it.
  private func checkKeyboard(after seconds: TimeInterval) {
    DispatchQueue.main.asyncAfter(deadline: .now() + seconds) { [weak self] in
      guard let self, self.wantsKeyboard, self.typing.isFirstResponder, self.keyboardFrame.isNull,
        UIApplication.shared.applicationState == .active
      else { return }
      self.typing.close()
      self.becomeFirstResponder()
      self.onKeyboardClosed()
    }
  }

  // MARK: Typing

  /// Modifiers are for one key: of a whole word at once only the first letter is a shortcut.
  private func type(_ text: String) {
    guard !modifiers.isEmpty else {
      session?.text(text)
      return
    }
    session?.shortcut(String(text.prefix(1)), modifiers)
    let rest = String(text.dropFirst())
    if !rest.isEmpty { session?.text(rest) }
    modifiersUsedByKey()
  }

  private func backspace(_ count: Int, replacing: Bool) {
    let used = replacing ? [] : modifiers
    for i in 0..<count { session?.tapKey("Backspace", i == 0 ? used : []) }
    if !used.isEmpty { modifiersUsedByKey() }
  }

  private func modifiersUsedByKey() {
    typing.forget()
    onModifiersUsed()
  }

  // MARK: Hardware keyboard

  func sendKey(_ code: String, down: Bool) {
    if down { typing.forget() }
    if down, !modifiers.isEmpty, !KeyMap.modifiers.contains(code) {
      session?.tapKey(code, modifiers)
      onModifiersUsed()
    } else {
      session?.key(code, down: down)
    }
  }

  override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
    if !keys.began(presses) { super.pressesBegan(presses, with: event) }
  }

  override func pressesEnded(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
    if !keys.ended(presses) { super.pressesEnded(presses, with: event) }
  }

  override func pressesCancelled(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
    if !keys.ended(presses) { super.pressesCancelled(presses, with: event) }
  }
}

extension UIResponder {
  private static weak var found: UIResponder?

  /// Who has the keyboard focus.
  static var first: UIResponder? {
    found = nil
    UIApplication.shared.sendAction(#selector(reportAsFirst), to: nil, from: nil, for: nil)
    return found
  }

  @objc private func reportAsFirst() { UIResponder.found = self }
}
