// A standalone test host for exercising the real system share sheet.
import SwiftUI
import UIKit

@main
struct Fixture: App {
    private let text = ProcessInfo.processInfo.environment["TAP2V_SHARE_TEXT"] ?? "Probe"
    private var fixture: Any {
        if text == "fixture-image" {
            let rect = CGRect(x: 0, y: 0, width: 32, height: 16)
            let format = UIGraphicsImageRendererFormat()
            format.scale = 1
            return UIGraphicsImageRenderer(bounds: rect, format: format).image { context in
                UIColor.systemBlue.setFill()
                context.fill(rect)
                UIColor.orange.setFill()
                context.fill(rect.insetBy(dx: 4, dy: 3))
            }
        }
        if text == "fixture-pdf" {
            let url = FileManager.default.temporaryDirectory.appendingPathComponent("tap2v-share.pdf")
            let rect = CGRect(x: 0, y: 0, width: 64, height: 96)
            do {
                try UIGraphicsPDFRenderer(bounds: rect).writePDF(to: url) { context in
                    context.beginPage()
                    ("Tap2V" as NSString).draw(at: CGPoint(x: 4, y: 4), withAttributes: nil)
                }
                return url
            } catch { fatalError("Failed to create a PDF fixture") }
        }
        if text.hasPrefix("https://"), let url = URL(string: text) { return url }
        return text
    }

    private var shareSheet: UIActivityViewController {
        if text != "fixture-private" && text != "fixture-rich" {
            return UIActivityViewController(activityItems: [fixture], applicationActivities: nil)
        }
        let provider = NSItemProvider()
        let plain = text == "fixture-private" ? "tap2v-filter-me" : "Rich Tap2V"
        var values = [("public.utf8-plain-text", plain)]
        if text == "fixture-private" {
            values.append(("org.nspasteboard.ConcealedType", ""))
        } else {
            values.append(("public.html", "<strong>Rich</strong> Tap2V"))
            values.append(("public.rtf", #"{\rtf1\ansi \b Rich\b0  Tap2V}"#))
        }
        for (type, value) in values {
            provider.registerDataRepresentation(forTypeIdentifier: type, visibility: .all) { reply in
                reply(Data(value.utf8), nil)
                return nil
            }
        }
        var providers = [provider]
        if text == "fixture-private" {
            let ordinary = NSItemProvider()
            ordinary.registerDataRepresentation(forTypeIdentifier: "public.utf8-plain-text", visibility: .all) { reply in
                reply(Data("tap2v-group-ordinary".utf8), nil)
                return nil
            }
            providers.insert(ordinary, at: 0)
        }
        let configuration = UIActivityItemsConfiguration(itemProviders: providers)
        return UIActivityViewController(activityItemsConfiguration: configuration)
    }

    var body: some Scene {
        WindowGroup {
            VStack(spacing: 28) {
                Text("Tap2V test host")
                Button("Send fixture") {
                    let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
                    guard let root = scene?.keyWindow?.rootViewController else { return }
                    let sheet = shareSheet
                    sheet.popoverPresentationController?.sourceView = root.view
                    root.present(sheet, animated: true)
                }.accessibilityIdentifier("send")
                TextField("Input", text: $entry).textFieldStyle(.roundedBorder)
                    .accessibilityIdentifier("editor")
            }.padding()
        }
    }
    @State private var entry = ""
}
