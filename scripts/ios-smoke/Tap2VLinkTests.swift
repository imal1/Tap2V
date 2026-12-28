import UIKit
import XCTest

@MainActor
final class Tap2VLinkTests: XCTestCase {
  // The runner replaces both placeholders in target/ with validated
  // identifiers from this simulator's synthetic test items.
  private let recent = "__TAP2V_NEWEST__"
  private let older = "__TAP2V_OLDER__"

  func testLiveAppearance() throws {
    continueAfterFailure = false
    let app = XCUIApplication(bundleIdentifier: "app.tap2v")
    let device = XCUIDevice.shared
    let initial = device.appearance
    defer { device.appearance = initial }
    device.orientation = .portrait
    app.launchArguments = ["--demo"]
    app.launch()
    XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))
    Thread.sleep(forTimeInterval: 1)
    // Query geometry once, before the simulator restarts the appearance services.
    let width = app.frame.width
    XCTAssertGreaterThan(width, 0)
    for dark in [true, false] {
      device.appearance = dark ? .dark : .light
      Thread.sleep(forTimeInterval: 1.2)
      let screen = XCUIScreen.main.screenshot()
      let attachment = XCTAttachment(screenshot: screen)
      attachment.name = dark ? "theme-dark" : "theme-light"
      attachment.lifetime = .keepAlways
      add(attachment)
      let image = try XCTUnwrap(screen.image.cgImage)
      let scale = CGFloat(image.width) / width
      // The clock should contrast with the surrounding bar. Sample the
      // empty part of the search field independently of the system bar.
      func tones(_ rect: CGRect) throws -> [UInt8] {
        let crop = try XCTUnwrap(
          image.cropping(
            to: rect.applying(
              CGAffineTransform(scaleX: scale, y: scale))))
        var gray = [UInt8](repeating: 0, count: crop.width * crop.height)
        try gray.withUnsafeMutableBytes { bytes in
          let ctx = try XCTUnwrap(
            CGContext(
              data: bytes.baseAddress,
              width: crop.width, height: crop.height, bitsPerComponent: 8,
              bytesPerRow: crop.width, space: CGColorSpaceCreateDeviceGray(),
              bitmapInfo: CGImageAlphaInfo.none.rawValue))
          ctx.draw(crop, in: CGRect(x: 0, y: 0, width: crop.width, height: crop.height))
        }
        return gray.sorted()
      }
      let clock = try tones(CGRect(x: 24, y: 15, width: 94, height: 34))
      let field = try tones(CGRect(x: 240, y: 80, width: 40, height: 14))
      for sample in [clock, field] {
        let background = sample[sample.count / 2]
        XCTAssertTrue(dark ? background < 95 : background > 205)
      }
      XCTAssertTrue(dark ? clock[clock.count * 99 / 100] > 200 : clock[clock.count / 100] < 70)
      XCTAssertEqual(app.state, .runningForeground)
    }
  }

  func testOpenItem() throws {
    continueAfterFailure = false
    let app = XCUIApplication(bundleIdentifier: "app.tap2v")
    XCUIDevice.shared.orientation = .portrait
    for (name, id) in [("older", older), ("newest", recent)] {
      let url = try XCTUnwrap(URL(string: "tap2v://item/" + id))
      app.terminate()
      app.open(url)
      XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))
      Thread.sleep(forTimeInterval: 1.25)
      let screenshot = XCUIScreen.main.screenshot()
      let attachment = XCTAttachment(screenshot: screenshot)
      attachment.name = "link-" + name
      attachment.lifetime = .keepAlways
      add(attachment)
      let frame = app.frame
      let image = try XCTUnwrap(screenshot.image.cgImage)
      // GPUI list rows are drawn on a single Metal surface. Sample the
      // blank right inset in each row and check the selection tint
      // moves with the requested ID. No tap or clipboard write.
      func selected(_ index: Int) throws -> Bool {
        let scale = CGFloat(image.width) / frame.width
        let rect = CGRect(
          x: ((frame.width - 50) * scale).rounded(),
          y: ((206 + CGFloat(index) * 62) * scale).rounded(), width: 1, height: 1)
        let crop = try XCTUnwrap(image.cropping(to: rect))
        var rgba = [UInt8](repeating: 0, count: 4)
        try rgba.withUnsafeMutableBytes { bytes in
          let ctx = try XCTUnwrap(
            CGContext(
              data: bytes.baseAddress, width: 1, height: 1,
              bitsPerComponent: 8, bytesPerRow: 4, space: CGColorSpaceCreateDeviceRGB(),
              bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
          ctx.draw(crop, in: CGRect(x: 0, y: 0, width: 1, height: 1))
        }
        return Int(rgba[2]) > Int(rgba[0]) + 12
      }
      let highlighted = try (0..<6).filter { try selected($0) }
      XCTAssertEqual(highlighted, name == "older" ? [5] : [0])
    }
  }
}
