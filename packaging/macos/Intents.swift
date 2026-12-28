import AppIntents
import Foundation

@_silgen_name("tv_set_monitoring")
private func setMonitoring(_ enabled: Int32)

struct PauseHistory: AppIntent {
    static let title: LocalizedStringResource = "Pause clipboard monitoring"
    static let description = IntentDescription("Stop Tap2V from recording new copies.")
    static let openAppWhenRun = false

    @MainActor
    func perform() async throws -> some IntentResult {
        setMonitoring(0)
        return .result()
    }
}

struct ResumeHistory: AppIntent {
    static let title: LocalizedStringResource = "Resume clipboard monitoring"
    static let description = IntentDescription("Resume recording new copies in Tap2V.")
    static let openAppWhenRun = false

    @MainActor
    func perform() async throws -> some IntentResult {
        setMonitoring(1)
        return .result()
    }
}
