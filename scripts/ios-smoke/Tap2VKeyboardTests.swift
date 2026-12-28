import XCTest

@MainActor
final class Tap2VKeyboardTests: XCTestCase {
  private let settings = XCUIApplication(bundleIdentifier: "com.apple.Preferences")
  private let probe = XCUIApplication(bundleIdentifier: "app.tap2v.probe")
  private func capture(_ name: String) {
    let frame = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
    frame.name = name
    frame.lifetime = .keepAlways
    add(frame)
  }
  private func wait(_ seconds: Double = 0.6) {
    Thread.sleep(forTimeInterval: seconds)
  }
  private func row(_ titles: [String]) -> XCUIElement {
    let query = settings.descendants(matching: .any)
      .matching(NSPredicate(format: "label IN %@", titles))
    return query.allElementsBoundByIndex.first {
      $0.exists && $0.frame.midY > 112 && $0.isHittable
    } ?? settings.cells["missing-row"]
  }
  private func visit(_ titles: [String], _ state: String, tries: Int = 4) {
    wait()
    var cell = row(titles)
    for _ in 0..<tries {
      if cell.exists && cell.isHittable { break }
      settings.swipeUp()
      wait(0.32)
      cell = row(titles)
    }
    capture(state)
    XCTAssertTrue(cell.exists && cell.isHittable, "Cannot find \(titles[0])")
    cell.tap()
  }

  private func openKeyboards() {
    continueAfterFailure = false
    // Only the optional keyboard suites on a disposable device reach here.
    settings.launchArguments = ["-AppleLanguages", "(en)", "-AppleLocale", "en_US"]
    settings.launch()
    XCTAssertTrue(settings.wait(for: .runningForeground, timeout: 12))
    for _ in 0..<5 {
      let back = settings.navigationBars.buttons.matching(
        NSPredicate(format: "label IN %@", ["Back", "返回"])
      ).firstMatch
      if !back.exists { break }
      back.tap()
      wait()
    }
    visit(["General", "通用"], "prefs")
    visit(["Keyboard", "键盘"], "general")
    visit(["Keyboards", "键盘"], "keyboard")
    wait()
    capture("current")
  }

  func testPinyin() throws {
    openKeyboards()
    let installed = settings.cells.matching(
      NSPredicate(
        format: "label CONTAINS[c] 'Pinyin' OR label CONTAINS '拼音'"
      )
    ).firstMatch
    if !installed.exists {
      visit(["Add New Keyboard", "Add New Keyboard…", "添加新键盘", "添加新键盘…"], "add-pinyin")
      wait()
      let search = settings.searchFields.firstMatch
      XCTAssertTrue(search.waitForExistence(timeout: 4))
      search.tap()
      search.typeText("Chinese")
      visit(["Chinese, Simplified", "Chinese (Simplified)", "简体中文"], "chinese", tries: 1)
      wait()
      capture("pinyin-options")
      let layout = row(["Pinyin - QWERTY", "Pinyin – QWERTY", "拼音 - 全键盘"])
      XCTAssertTrue(layout.exists)
      if !layout.isSelected {
        layout.tap()
      }
      let done = settings.buttons.matching(NSPredicate(format: "label IN %@", ["Done", "完成"]))
        .firstMatch
      XCTAssertTrue(done.waitForExistence(timeout: 4))
      done.tap()
      wait()
      capture("pinyin-enabled")
    }
    let app = XCUIApplication(bundleIdentifier: "app.tap2v")
    app.launch()
    XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))
    wait(1.1)
    func tap(_ x: CGFloat, _ y: CGFloat) {
      app.coordinate(withNormalizedOffset: .zero)
        .withOffset(CGVector(dx: x, dy: y)).tap()
      wait(0.45)
    }
    tap(app.frame.width - 28, 143)
    tap(100, 173)
    wait(0.8)
    let keyboard = app.keyboards.firstMatch
    // iOS localizes the English space key as 空格 as well. Verify the
    // candidate, never infer successful composition from the keyboard locale.
    let candidate = app.descendants(matching: .any)
      .matching(NSPredicate(format: "label == '你好'")).firstMatch
    for attempt in 0..<5 {
      capture("ime-\(attempt)")
      if keyboard.keys["n"].exists {
        for letter in "nihao" {
          keyboard.keys[String(letter)].tap()
        }
        wait(0.95)
        capture("typed-\(attempt)")
        if candidate.exists { break }
        // Discard the probe typed on a different QWERTY layout.
        let backspace = keyboard.keys.matching(
          NSPredicate(
            format: "label IN %@ OR identifier == 'delete'", ["删除", "Delete", "delete"]
          )
        ).firstMatch
        if backspace.exists {
          backspace.press(forDuration: 1.8)
        } else {
          app.coordinate(withNormalizedOffset: .zero)
            .withOffset(CGVector(dx: app.frame.width - 22, dy: app.frame.height - 146))
            .press(forDuration: 1.8)
        }
      }
      tap(31, app.frame.height - 35)
      wait(0.8)
    }
    capture("pinyin-marked")
    XCTAssertTrue(candidate.exists)
    candidate.tap()
    wait()
    capture("pinyin-committed")
    tap(app.frame.width - 52, 90)
    capture("pinyin-saved")
  }

  func testKeyboardExtension() throws {
    // Start the preinstalled editor before switching keyboard layouts. Asking
    // XCTest to install a host while Settings is updating can fail in installd.
    probe.launch()
    let field = probe.textFields["editor"]
    XCTAssertTrue(field.waitForExistence(timeout: 10))
    openKeyboards()
    if !row(["Tap2V"]).exists {
      visit(
        [
          "Add New Keyboard", "添加新键盘", "Add New Keyboard…", "Add New Keyboard...", "添加新键盘…",
          "添加新键盘...",
        ], "add")
      let search = settings.searchFields.firstMatch
      XCTAssertTrue(search.waitForExistence(timeout: 5))
      // The floating search bar can overlap the last row even when XCTest
      // marks it hittable. Bring its centre clear of the bar before tapping.
      for attempt in 0..<8 {
        wait(0.6)
        let option = row(["Tap2V"])
        if !option.exists {
          settings.swipeUp()
          continue
        }
        if option.frame.maxY >= search.frame.minY - 8 {
          settings.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.7))
            .press(forDuration: 0.2, thenDragTo: settings.coordinate(
              withNormalizedOffset: CGVector(dx: 0.5, dy: 0.48)))
          continue
        }
        capture("catalog-\(attempt)")
        option.tap()
        if search.waitForNonExistence(timeout: 4) { break }
      }
      // The catalogue and the installed list both contain a cell named
      // Tap2V. Only accept the row after the catalogue has closed.
      XCTAssertFalse(search.exists, "The keyboard catalogue did not close")
    }
    wait()
    capture("enabled")
    XCTAssertTrue(row(["Tap2V"]).exists)
    let app = XCUIApplication(bundleIdentifier: "app.tap2v")
    app.terminate()
    probe.activate()
    XCTAssertTrue(field.waitForExistence(timeout: 10))
    field.tap()
    wait(1.3)
    capture("initial")
    let insert = probe.staticTexts["tap2v-test-ia-193"]
    for attempt in 1...4 {
      if insert.exists && insert.isHittable { break }
      probe.coordinate(withNormalizedOffset: .zero)
        .withOffset(CGVector(dx: 31, dy: probe.frame.height - 35)).tap()
      wait(1.2)
      capture("keyboard-\(attempt)")
    }
    XCTAssertTrue(insert.exists && insert.isHittable)
    probe.buttons["tap2v-key-refreshRows"].tap()
    XCTAssertTrue(insert.waitForExistence(timeout: 3))
    insert.tap()
    wait()
    capture("inserted")
    XCTAssertEqual(field.value as? String, "tap2v-test-ia-193")
    probe.buttons["tap2v-key-backspace"].tap()
    wait()
    XCTAssertEqual(field.value as? String, "tap2v-test-ia-19")
    probe.staticTexts["Tap2V-share-confirm-测试"].tap()
    wait()
    capture("insertedUnicode")
    XCTAssertEqual(field.value as? String, "tap2v-test-ia-19Tap2V-share-confirm-测试")
    // Return to the system keyboard for subsequent software input tests.
    probe.coordinate(withNormalizedOffset: .zero)
      .withOffset(CGVector(dx: 31, dy: probe.frame.height - 35)).tap()
    wait()
  }
}
