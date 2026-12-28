import UIKit
import XCTest

@MainActor
final class Tap2VLayoutTests: XCTestCase {
  func testDemoLayouts() throws {
    continueAfterFailure = false
    let app = XCUIApplication(bundleIdentifier: "app.tap2v")
    let device = XCUIDevice.shared
    let appearance = device.appearance
    defer { device.appearance = appearance }
    device.orientation = .portrait
    device.appearance = .light
    for grid in [false, true] {
      app.launchArguments = grid ? ["--demo", "--english", "--dark", "--grid"] : ["--demo"]
      app.launch()
      XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))
      XCTAssertGreaterThan(app.frame.width, 0)
      Thread.sleep(forTimeInterval: 1.5)
      let capture = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
      capture.name = grid ? "layout-grid" : "layout-list"
      capture.lifetime = .keepAlways
      add(capture)
    }
  }
}
