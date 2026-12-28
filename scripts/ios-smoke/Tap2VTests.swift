import UIKit
import XCTest

// All fixtures and test data stay on the dedicated simulator. No simctl pbcopy.
final class Tap2VTests: XCTestCase {
    private let app = XCUIApplication(bundleIdentifier: "app.tap2v")

    override func setUpWithError() throws {
        continueAfterFailure = false
        XCUIDevice.shared.orientation = .portrait
    }

    private func capture(_ name: String) {
        let frame = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        frame.name = name
        frame.lifetime = .keepAlways
        add(frame)
    }

    private func tap(_ x: CGFloat, _ y: CGFloat) {
        app.coordinate(withNormalizedOffset: .zero)
            .withOffset(CGVector(dx: x, dy: y)).tap()
        Thread.sleep(forTimeInterval: 0.45)
    }

    @MainActor
    func testCreateTextFromSoftwareKeyboard() throws {
        app.launch()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))
        Thread.sleep(forTimeInterval: 1.0)
        capture("home")
        XCTAssertFalse(app.keyboards.firstMatch.exists, "Opening history must not raise the keyboard")
        // iPhone 17 portrait. Buttons are canvas elements in the GPUI Metal view.
        let right = app.frame.width
        tap(right - 28, 143)
        tap(100, 173)
        capture("edit")
        let keyboard = app.keyboards.firstMatch
        XCTAssertTrue(keyboard.waitForExistence(timeout: 5))
        app.typeText("tap2v-test-ia-999")
        capture("draft")
        tap(56, 426)
        capture("find")
        app.typeText("999")
        tap(75, 245)
        app.typeText("193")
        capture("replacement")
        tap(244, 297)
        tap(right - 52, 90)
        capture("entry")
        tap(30, 90)
        XCTAssertTrue(keyboard.waitForNonExistence(timeout: 5))
        capture("unsaved")
        tap(30, 90)
        XCTAssertTrue(keyboard.waitForExistence(timeout: 5))
        tap(right - 52, 90)
        capture("saved")
        XCTAssertEqual(app.state, .runningForeground)
    }

    @MainActor
    func testWrappedDraft() throws {
        app.launch()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))
        Thread.sleep(forTimeInterval: 1.0)
        tap(app.frame.width - 28, 143)
        tap(100, 173)
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 5))
        app.typeText(String(repeating: "1234567890", count: 12))
        Thread.sleep(forTimeInterval: 0.55)
        capture("soft-wrap")
        let image = try XCTUnwrap(XCUIScreen.main.screenshot().image.cgImage)
        let scale = CGFloat(image.width) / app.frame.width
        // Inspect a strip below the first line, away from the caret and border.
        let box = CGRect(x: 32, y: 168, width: 170, height: 46)
        let strip = try XCTUnwrap(image.cropping(to: box.applying(CGAffineTransform(scaleX: scale, y: scale))))
        var gray = [UInt8](repeating: 0, count: strip.width * strip.height)
        try gray.withUnsafeMutableBytes { bytes in
            let ctx = try XCTUnwrap(CGContext(data: bytes.baseAddress, width: strip.width,
                height: strip.height, bitsPerComponent: 8, bytesPerRow: strip.width,
                space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue))
            ctx.draw(strip, in: CGRect(x: 0, y: 0, width: strip.width, height: strip.height))
        }
        let background = Int(gray.sorted()[gray.count / 2])
        XCTAssertGreaterThan(gray.filter { abs(Int($0) - background) > 75 }.count, gray.count / 50)
        tap(30, 90)
    }

    @MainActor
    func testSearchUsesKeyboardOnTap() {
        app.launch()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))
        Thread.sleep(forTimeInterval: 1.0)
        tap(96, 91)
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 5))
        app.typeText("tap2v")
        capture("search")
    }

    private func sharing(_ save: Bool, fixture: String? = nil) {
        let probe = XCUIApplication()
        probe.launchEnvironment["TAP2V_SHARE_TEXT"] =
            fixture
            ?? (save ? "Tap2V-share-confirm-测试" : "Tap2V-share-cancel-测试")
        probe.launch()
        let button = probe.buttons["send"]
        XCTAssertTrue(button.waitForExistence(timeout: 10))
        button.tap()
        let sheet = probe.descendants(matching: .any)
        let tap2v = sheet.matching(NSPredicate(format: "label == 'Tap2V'")).firstMatch
        if !tap2v.waitForExistence(timeout: 4) {
            capture("share-activities")
            let more = sheet.matching(NSPredicate(format: "label IN %@", ["More", "更多"])).firstMatch
            XCTAssertTrue(more.waitForExistence(timeout: 4))
            more.tap()
        }
        XCTAssertTrue(tap2v.waitForExistence(timeout: 6))
        tap2v.tap()
        let accept = probe.buttons["tap2v-share-save"]
        XCTAssertTrue(accept.waitForExistence(timeout: 8))
        capture("extension")
        if save {
            accept.tap()
            let error = sheet.matching(
                NSPredicate(
                    format: "label BEGINSWITH %@ OR label BEGINSWITH %@",
                    "无法保存", "Check the format")
            ).firstMatch
            if fixture == "fixture-private" {
                XCTAssertTrue(error.waitForExistence(timeout: 4), "Private type must block the entire provider")
                capture("protected")
                probe.buttons["tap2v-share-cancel"].tap()
            } else if error.waitForExistence(timeout: 1.5) {
                capture("save-error")
                probe.buttons["tap2v-share-cancel"].tap()
                XCTFail("The extension reported a save error")
                return
            }
        } else {
            probe.buttons["tap2v-share-cancel"].tap()
        }
        XCTAssertTrue(accept.waitForNonExistence(timeout: 8))
        capture(save ? "accepted" : "cancelled")
        app.activate()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))
    }

    @MainActor func testShareCancel() { sharing(false) }
    @MainActor func testShareConfirm() { sharing(true) }
    @MainActor func testSharePrivate() { sharing(true, fixture: "fixture-private") }
    @MainActor func testShareRich() { sharing(true, fixture: "fixture-rich") }
    @MainActor func testShareURL() { sharing(true, fixture: "https://example.org/tap2v-share") }
    @MainActor func testShareImage() { sharing(true, fixture: "fixture-image") }
    @MainActor func testSharePDF() { sharing(true, fixture: "fixture-pdf") }
}
