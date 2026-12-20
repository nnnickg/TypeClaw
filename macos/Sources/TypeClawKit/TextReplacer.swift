import ApplicationServices
import Foundation
import os
import TypeClawFFI

private let typeClawSyntheticEventMarker: Int64 = 0x5459464c4f57

protocol TypeClawTextEventPosting: AnyObject {
    func postUnicode(_ text: String) -> Bool
}

enum EditReadback {
    case pending, confirmed, invalid
}

protocol VerifiedEditRange {
    func requestSelection() -> Bool
    func selectionState() -> EditReadback
    func insertionState(_ text: String) -> EditReadback
    var needsRestoration: Bool { get }
    func restore(_ text: String) -> Bool
    func restoredState(_ text: String) -> EditReadback
}

extension EditorCaret: VerifiedEditRange {}

public final class TypeClawTextReplacer {
    typealias Scheduler = (Int, DispatchWorkItem) -> Void

    private let logger = Logger(
        subsystem: "io.github.nnnickg.typeclaw.agent",
        category: "Replacement"
    )
    private let performanceLogger = Logger(
        subsystem: "io.github.nnnickg.typeclaw.agent",
        category: "Performance"
    )
    private let poster: TypeClawTextEventPosting
    private let scheduler: Scheduler
    private var pendingWorkItem: DispatchWorkItem?
    private var generation: UInt64 = 0

    public convenience init() {
        self.init(
            poster: TypeClawCGTextEventPoster(),
            scheduler: { delay, work in DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(delay), execute: work) }
        )
    }

    init(poster: TypeClawTextEventPosting, scheduler: @escaping Scheduler) {
        self.poster = poster
        self.scheduler = scheduler
    }

    public func cancelPending(reason: String) {
        guard pendingWorkItem != nil else {
            return
        }
        generation &+= 1
        pendingWorkItem?.cancel()
        pendingWorkItem = nil
        logger.debug("cancelled pending replacement reason=\(reason, privacy: .public)")
    }

    public func replaceLastToken(
        reason: String,
        caret: EditorCaret,
        with text: String,
        isStillValid: @escaping () -> Bool,
        didAbandon: @escaping () -> Void,
        didPost: @escaping () -> Void
    ) {
        replace(reason: reason, range: caret, with: text, isStillValid: isStillValid,
                didAbandon: didAbandon, didPost: didPost)
    }

    func replace(
        reason: String,
        range: VerifiedEditRange,
        with text: String,
        isStillValid: @escaping () -> Bool,
        didAbandon: @escaping () -> Void = {},
        didPost: @escaping () -> Void = {}
    ) {
        cancelPending(reason: "superseded")
        generation &+= 1
        let scheduledGeneration = generation
        let started = ProcessInfo.processInfo.systemUptime
        let deadline = started + Double(typeclaw_readback_timeout_ms()) / 1000
        enum Step { case select, selected, inserted, restored }

        func advance(_ step: Step, attempt: Int = 0) {
            guard generation == scheduledGeneration else { return }
            let readStarted = ProcessInfo.processInfo.systemUptime
            guard isStillValid(), ProcessInfo.processInfo.systemUptime < deadline else {
                abandon(reason: "stale", didAbandon: didAbandon)
                return
            }
            let state: EditReadback
            switch step {
            case .select:
                guard !text.isEmpty, range.requestSelection() else {
                    abandon(reason: "selectionFailed", didAbandon: didAbandon)
                    return
                }
                advance(.selected)
                return
            case .selected: state = range.selectionState()
            case .inserted: state = range.insertionState(text)
            case .restored: state = range.restoredState(text)
            }

            switch state {
            case .pending:
                let delay = typeclaw_readback_delay_ms(UInt32(attempt))
                guard delay > 0 else {
                    abandon(reason: "readbackTimeout", didAbandon: didAbandon)
                    return
                }
                // AX round trips count toward the interval between reads.
                let elapsed = Int((ProcessInfo.processInfo.systemUptime - readStarted) * 1000)
                enqueue(step, attempt + 1, delay: max(0, Int(delay) - elapsed))
            case .invalid:
                abandon(reason: "unverifiedRange", didAbandon: didAbandon)
            case .confirmed:
                guard generation == scheduledGeneration, isStillValid(), ProcessInfo.processInfo.systemUptime < deadline else {
                    abandon(reason: "focusChanged", didAbandon: didAbandon)
                    return
                }
                switch step {
                case .selected:
                    guard measured("replacement.postUnicode.\(reason)", { poster.postUnicode(text) }) else {
                        abandon(reason: "unicodePostFailed", didAbandon: didAbandon)
                        return
                    }
                    // A ready edit must commit before the next key cancels pending work.
                    advance(.inserted)
                case .inserted where range.needsRestoration:
                    guard range.restore(text) else {
                        abandon(reason: "restoreFailed", didAbandon: didAbandon)
                        return
                    }
                    advance(.restored)
                case .inserted, .restored:
                    pendingWorkItem = nil
                    logPerformance(name: "replacement.confirmed.\(reason)", started: started)
                    didPost()
                case .select: break
                }
            }
        }
        func enqueue(_ step: Step, _ attempt: Int, delay: Int) {
            let item = DispatchWorkItem { advance(step, attempt: attempt) }
            pendingWorkItem = item
            scheduler(delay, item)
        }
        enqueue(.select, 0, delay: 0)
    }

    private func abandon(reason: String, didAbandon: () -> Void) {
        cancelPending(reason: reason)
        didAbandon()
    }

    private func measured<T>(_ name: String, _ body: () -> T) -> T {
        let started = ProcessInfo.processInfo.systemUptime
        defer { logPerformance(name: name, started: started) }
        return body()
    }

    private func logPerformance(name: String, started: TimeInterval) {
        let elapsedMs = (ProcessInfo.processInfo.systemUptime - started) * 1000.0
        guard elapsedMs >= 0.25 else {
            return
        }
        performanceLogger.notice(
            "perf name=\(name, privacy: .public) durationMs=\(elapsedMs, privacy: .public) thresholdMs=0.25"
        )
    }
}

final class TypeClawCGTextEventPoster: TypeClawTextEventPosting {
    private let source = CGEventSource(stateID: .hidSystemState)

    init() {}

    func postUnicode(_ text: String) -> Bool {
        let units = Array(text.utf16)
        guard !units.isEmpty,
              let keyDown = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: true),
              let keyUp = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: false)
        else {
            return false
        }

        keyDown.flags = []
        keyUp.flags = []
        keyDown.setIntegerValueField(.eventSourceUserData, value: typeClawSyntheticEventMarker)
        keyUp.setIntegerValueField(.eventSourceUserData, value: typeClawSyntheticEventMarker)
        units.withUnsafeBufferPointer { buffer in
            guard let baseAddress = buffer.baseAddress else {
                return
            }
            keyDown.keyboardSetUnicodeString(
                stringLength: units.count,
                unicodeString: baseAddress
            )
            keyUp.keyboardSetUnicodeString(
                stringLength: units.count,
                unicodeString: baseAddress
            )
        }
        keyDown.post(tap: .cghidEventTap)
        keyUp.post(tap: .cghidEventTap)
        return true
    }
}
