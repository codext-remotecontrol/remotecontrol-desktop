import UIKit

/// While a session is on the screen, the first swipe from an edge goes to the computer and only the second one to iOS.
/// iOS asks the root view controller for that, which belongs to React Native.
@MainActor
enum EdgeGestures {
  private static weak var screen: ScreenView?
  private static var prepared: AnyClass?

  static func claim(for view: ScreenView) {
    guard let root = view.window?.rootViewController else { return }
    screen = view
    prepare(type(of: root))
    root.setNeedsUpdateOfScreenEdgesDeferringSystemGestures()
  }

  static func release(_ view: ScreenView) {
    guard screen === view else { return }
    screen = nil
    view.window?.rootViewController?.setNeedsUpdateOfScreenEdgesDeferringSystemGestures()
  }

  private static func prepare(_ type: AnyClass) {
    guard prepared != type else { return }
    prepared = type
    let edges: @convention(block) (AnyObject) -> UInt = { _ in
      MainActor.assumeIsolated { screen == nil ? 0 : UIRectEdge.all.rawValue }
    }
    let getter = #selector(getter: UIViewController.preferredScreenEdgesDeferringSystemGestures)
    class_replaceMethod(type, getter, imp_implementationWithBlock(edges), "Q@:")
  }
}
