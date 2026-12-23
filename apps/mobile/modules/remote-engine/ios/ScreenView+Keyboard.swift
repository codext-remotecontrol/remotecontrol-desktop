import UIKit

/// The on-screen keyboard types through `typing`; otherwise the view itself has the focus, so that a connected
/// keyboard works without one on the screen.
extension ScreenView {
  func setUpKeyboard() {
    typing.typed = { [weak self] in self?.type($0) }
    typing.backspaced = { [weak self] in self?.backspace($0) }
    typing.lost = { [weak self] in self?.keyboardLost() }
    typing.pressesChanged = { [weak self] presses, down in
      guard let self else { return false }
      return down ? self.keys.began(presses) : self.keys.ended(presses)
    }
    let center = NotificationCenter.default
    center.addObserver(
      self, selector: #selector(keyboardShown), name: UIResponder.keyboardWillShowNotification, object: nil)
    center.addObserver(
      self, selector: #selector(keyboardHidden), name: UIResponder.keyboardDidHideNotification, object: nil)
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

  @objc private func keyboardShown(_: Notification) {
    keyboardVisible = true
  }

  @objc private func keyboardHidden(_ n: Notification) {
    keyboardVisible = false
    // A floating keyboard reports an empty frame; it is still there.
    let frame = n.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect ?? .zero
    if frame.height > 0 { checkKeyboard(after: 0.3) }
  }

  /// Without a keyboard on the screen, somebody closed it or a hardware keyboard replaced it.
  private func checkKeyboard(after seconds: TimeInterval) {
    DispatchQueue.main.asyncAfter(deadline: .now() + seconds) { [weak self] in
      guard let self, self.wantsKeyboard, self.typing.isFirstResponder, !self.keyboardVisible,
        UIApplication.shared.applicationState == .active
      else { return }
      self.typing.close()
      self.becomeFirstResponder()
      self.onKeyboardClosed()
    }
  }

  // MARK: Typing

  private func type(_ text: String) {
    if modifiers.isEmpty {
      session?.text(text)
    } else {
      session?.shortcut(text, modifiers)
      modifiersUsedByKey()
    }
  }

  private func backspace(_ count: Int) {
    for _ in 0..<count { session?.tapKey("Backspace", modifiers) }
    if !modifiers.isEmpty { modifiersUsedByKey() }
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
