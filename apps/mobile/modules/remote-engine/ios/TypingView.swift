import UIKit

/// The invisible text field behind the on-screen keyboard. It keeps what was just typed, because swipe typing,
/// dictation and languages with composition need the context, and sends the computer what changed: only text the
/// keyboard has committed, replacements as backspaces and new text.
final class TypingView: UITextView, UITextViewDelegate {
  var typed: (String) -> Void = { _ in }
  /// `replacing`: the keyboard takes something back that it types differently right after.
  var backspaced: (Int, _ replacing: Bool) -> Void = { _, _ in }
  /// The keyboard went to someone else without `close`.
  var lost: () -> Void = {}
  var pressesChanged: (Set<UIPress>, _ down: Bool) -> Bool = { _, _ in false }

  /// What the computer has of `text`.
  private var sent = TypingView.padding
  private var closing = false
  private static let context = 300
  /// In front of the typed text there is always something to delete, else the backspace key stops repeating. Line
  /// breaks, so that for the keyboard the text starts there.
  private static let padding = String(repeating: "\n", count: 100)

  init() {
    super.init(frame: CGRect(x: 0, y: 0, width: 1, height: 1), textContainer: nil)
    text = Self.padding
    delegate = self
    alpha = 0.011
    backgroundColor = .clear
    textColor = .clear
    tintColor = .clear
    isUserInteractionEnabled = false
    isScrollEnabled = false
    isAccessibilityElement = false
    autocorrectionType = .no
    autocapitalizationType = .none
    spellCheckingType = .no
    smartQuotesType = .no
    smartDashesType = .no
    smartInsertDeleteType = .no
    if #available(iOS 17, *) { inlinePredictionType = .no }
    if #available(iOS 18, *) { writingToolsBehavior = .none }
    keyboardAppearance = .dark
    inputAssistantItem.leadingBarButtonGroups = []
    inputAssistantItem.trailingBarButtonGroups = []
  }

  @available(*, unavailable)
  required init?(coder: NSCoder) { fatalError() }

  func open() {
    forget()
    becomeFirstResponder()
  }

  func close() {
    closing = true
    resignFirstResponder()
    closing = false
  }

  /// The computer's caret went elsewhere, so what was typed before is no context any more.
  func forget() {
    guard sent != Self.padding || markedTextRange != nil else { return }
    sent = Self.padding
    text = Self.padding
  }

  // MARK: Text

  func textViewDidChange(_: UITextView) {
    var committed = text ?? ""
    if let marked = markedTextRange {
      committed =
        (textRange(from: beginningOfDocument, to: marked.start).flatMap(text(in:)) ?? "")
        + (textRange(from: marked.end, to: endOfDocument).flatMap(text(in:)) ?? "")
    }
    guard committed != sent else { return }
    let common = zip(committed, sent).prefix { $0 == $1 }.count
    let removed = sent.count - common
    let added = String(committed.dropFirst(common))
    sent = committed
    if removed > 0 { backspaced(removed, !added.isEmpty) }
    if !added.isEmpty { typed(added) }
    let refill = added.contains(where: \.isNewline) || sent.count > Self.context || sent.count < 20
    if markedTextRange == nil, refill { forget() }
  }

  /// The keyboard's space bar can move the caret, which the computer would not see. Selections are the keyboard's own:
  /// it deletes words that way.
  func textViewDidChangeSelection(_: UITextView) {
    guard markedTextRange == nil, let selected = selectedTextRange, selected.isEmpty, selected.end != endOfDocument
    else { return }
    selectedTextRange = textRange(from: endOfDocument, to: endOfDocument)
  }

  // MARK: Focus and keys

  @discardableResult
  override func resignFirstResponder() -> Bool {
    let was = isFirstResponder
    let resigned = super.resignFirstResponder()
    if was, resigned, !closing { lost() }
    return resigned
  }

  override var editingInteractionConfiguration: UIEditingInteractionConfiguration { .none }

  override func canPerformAction(_: Selector, withSender _: Any?) -> Bool { false }

  override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
    if !pressesChanged(presses, true) { super.pressesBegan(presses, with: event) }
  }

  override func pressesEnded(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
    if !pressesChanged(presses, false) { super.pressesEnded(presses, with: event) }
  }

  override func pressesCancelled(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
    if !pressesChanged(presses, false) { super.pressesCancelled(presses, with: event) }
  }
}
