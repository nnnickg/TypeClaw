import ApplicationServices
import Foundation
import os
import TypeClawFFI

private let performanceLogger = Logger(
    subsystem: "io.github.nnnickg.typeclaw.agent",
    category: "Performance"
)
let performanceLogAll = ProcessInfo.processInfo.environment["TYPECLAW_PERF_LOG_ALL"] == "1"

public func logPerformance(name: String, started: TimeInterval, thresholdMs: Double = 0.25) {
    let elapsedMs = (ProcessInfo.processInfo.systemUptime - started) * 1000.0
    logPerformance(name: name, elapsedMs: elapsedMs, thresholdMs: thresholdMs)
}

func logPerformance(name: String, elapsedMs: Double, thresholdMs: Double) {
    guard performanceLogAll || elapsedMs >= thresholdMs else {
        return
    }
    performanceLogger.notice(
        "perf name=\(name, privacy: .public) durationMs=\(elapsedMs, privacy: .public) thresholdMs=\(thresholdMs, privacy: .public)"
    )
}

protocol TypeClawTextEventPosting: AnyObject {
    func postUnicode(_ text: String, ifCurrent: () -> Bool) -> Bool
}

enum EditReadback {
    case pending, confirmed, invalid

    var signal: UInt8 {
        switch self {
        case .pending: return UInt8(TC_READ_PENDING)
        case .confirmed: return UInt8(TC_READ_CONFIRMED)
        case .invalid: return UInt8(TC_READ_INVALID)
        }
    }
}

// The scheduled closure owns the flow. Cancellation releases it even if
// the queued work never runs. Rust never stores an AX handle or user text.
private final class EditFlow {
    let raw: OpaquePointer
    init?(direct: Bool) {
        guard let handle = direct ? typeclaw_edit_begin_range() : typeclaw_edit_begin() else { return nil }
        raw = handle
    }
    deinit { typeclaw_edit_free(raw) }
}

protocol VerifiedEditRange {
    func requestSelection(ifCurrent: () -> Bool) -> Bool
    func cancelSelection(ifValid: () -> Bool, ifCurrent: () -> Bool)
    func selectionState() -> EditReadback
    func insertionState(_ text: String) -> EditReadback
    var needsRestoration: Bool { get }
    func restore(_ text: String, ifCurrent: () -> Bool) -> Bool
    func restoredState(_ text: String) -> EditReadback
}

extension EditorCaret: VerifiedEditRange {}

public final class TypeClawTextReplacer {
    typealias Scheduler = (Int, DispatchWorkItem) -> Void

    private let logger = Logger(
        subsystem: "io.github.nnnickg.typeclaw.agent",
        category: "Replacement"
    )
    private let traceEnabled = ProcessInfo.processInfo.environment["TYPECLAW_STAGE_LOG"]?.isEmpty == false
    private let poster: TypeClawTextEventPosting
    private let scheduler: Scheduler
    private var pendingWorkItem: DispatchWorkItem?
    private var undoSelection: ((() -> Bool) -> Void)?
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

    public func cancelPending(reason _: String) {
        // A synchronous provider can reenter us before it returns its first
        // selection result, when there is no scheduled work to cancel yet.
        guard pendingWorkItem != nil || undoSelection != nil else {
            generation &+= 1
            return
        }
        invalidate("stale_request")
    }

    public func replaceLastToken(
        reason: String,
        caret: EditorCaret,
        with text: String,
        isCurrent: @escaping () -> Bool,
        isStillValid: @escaping () -> Bool,
        authorizeWrite: @escaping () -> Bool,
        didAbandon: @escaping () -> Void,
        didPost: @escaping () -> Void
    ) {
        replace(reason: reason, range: caret, with: text, isCurrent: isCurrent, isStillValid: isStillValid,
                authorizeWrite: authorizeWrite, didAbandon: didAbandon, didPost: didPost)
    }

    func replace(
        reason: String,
        range: VerifiedEditRange,
        with text: String,
        isCurrent: @escaping () -> Bool = { true },
        isStillValid: @escaping () -> Bool,
        authorizeWrite: @escaping () -> Bool = { true },
        didAbandon: @escaping () -> Void = {},
        didPost: @escaping () -> Void = {}
    ) {
        cancelPending(reason: "superseded")
        generation &+= 1
        let scheduledGeneration = generation
        let started = ProcessInfo.processInfo.systemUptime
        let caret = range as? EditorCaret
        let direct: Bool
        if let caret {
            guard let supported = caret.supportsRangeWrite else {
                abandon(reason: "unknown_provider", didAbandon: didAbandon)
                return
            }
            direct = supported
        } else {
            direct = false
        }
        guard !text.isEmpty, let flow = EditFlow(direct: direct) else {
            abandon(reason: "unverified_range", didAbandon: didAbandon)
            return
        }

        func current() -> Bool {
            generation == scheduledGeneration && isCurrent()
        }

        func advance() {
            while generation == scheduledGeneration {
                guard current(), isStillValid(), current() else {
                    if generation == scheduledGeneration {
                        abandon(reason: "stale_request", didAbandon: didAbandon)
                    }
                    return
                }
                let readStarted = ProcessInfo.processInfo.systemUptime
                let observed: EditReadback
                var restore = range.needsRestoration
                switch typeclaw_edit_take(flow.raw) {
                case UInt8(TC_EDIT_SELECT):
                    guard range.requestSelection(ifCurrent: current) else {
                        guard generation == scheduledGeneration else { return }
                        abandon(reason: "selection_failed", didAbandon: didAbandon)
                        return
                    }
                    guard generation == scheduledGeneration else { return }
                    undoSelection = { stillCancelling in
                        guard isCurrent() else { return }
                        range.cancelSelection(ifValid: isStillValid, ifCurrent: { stillCancelling() && isCurrent() })
                    }
                    continue
                case UInt8(TC_EDIT_CHECK_SELECTION):
                    observed = range.selectionState()
                case UInt8(TC_EDIT_WRITE):
                    if direct, let caret {
                        guard caret.writeRange(text, validate: { current() && isStillValid() && current() },
                                               authorize: { current() && authorizeWrite() }, isCurrent: current) else {
                            guard generation == scheduledGeneration else { return }
                            abandon(reason: "edit_failed", didAbandon: didAbandon)
                            return
                        }
                        continue
                    }
                    // Once posted, even a delayed readback must not move the caret.
                    let undo = undoSelection
                    undoSelection = nil
                    guard measured("replacement.postUnicode", {
                        poster.postUnicode(text, ifCurrent: { current() && authorizeWrite() })
                    }) else {
                        guard generation == scheduledGeneration else { return }
                        undoSelection = undo
                        abandon(reason: "edit_failed", didAbandon: didAbandon)
                        return
                    }
                    continue
                case UInt8(TC_EDIT_CHECK_WRITE):
                    if direct, let caret {
                        (observed, restore) = caret.rangeInsertionState(text)
                    } else {
                        observed = range.insertionState(text)
                    }
                case UInt8(TC_EDIT_RESTORE):
                    guard range.restore(text, ifCurrent: current) else {
                        guard generation == scheduledGeneration else { return }
                        abandon(reason: "restore_failed", didAbandon: didAbandon)
                        return
                    }
                    continue
                case UInt8(TC_EDIT_CHECK_RESTORE):
                    observed = range.restoredState(text)
                case UInt8(TC_EDIT_VERIFIED):
                    pendingWorkItem = nil
                    if traceEnabled {
                        logger.debug("transaction=edit_verified")
                    }
                    logPerformance(name: "replacement.confirmed", started: started)
                    didPost()
                    return
                default:
                    let code = typeclaw_edit_status(flow.raw).map { String(cString: $0) }
                    abandon(reason: code ?? "unverified_range", didAbandon: didAbandon)
                    return
                }
                guard generation == scheduledGeneration else { return }
                let elapsed = UInt32((ProcessInfo.processInfo.systemUptime - readStarted) * 1000)
                let delay = typeclaw_edit_observe(flow.raw, observed.signal, restore ? 1 : 0, elapsed)
                if delay >= 0 {
                    enqueue(Int(delay))
                    return
                }
            }
        }

        func enqueue(_ delay: Int) {
            let item = DispatchWorkItem { advance() }
            pendingWorkItem = item
            scheduler(delay, item)
        }
        // The agent already deferred and verified this request off the key
        // callback. Do not yield between consuming its token and selecting.
        advance()
    }

    private func abandon(reason: String, didAbandon: () -> Void) {
        let cancellation = generation &+ 1
        invalidate(reason)
        if generation == cancellation { didAbandon() }
    }

    private func invalidate(_ reason: String) {
        if traceEnabled {
            logger.debug("transaction=\(reason, privacy: .public)")
        }
        let undo = undoSelection
        undoSelection = nil
        pendingWorkItem?.cancel()
        pendingWorkItem = nil
        generation &+= 1
        let cancellation = generation
        undo? { generation == cancellation }
    }

    private func measured<T>(_ name: String, _ body: () -> T) -> T {
        let started = ProcessInfo.processInfo.systemUptime
        defer { logPerformance(name: name, started: started) }
        return body()
    }
}

final class TypeClawCGTextEventPoster: TypeClawTextEventPosting {
    private let source = CGEventSource(stateID: .hidSystemState)

    init() {}

    func postUnicode(_ text: String, ifCurrent: () -> Bool) -> Bool {
        let units = Array(text.utf16)
        guard !units.isEmpty,
              let keyDown = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: true),
              let keyUp = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: false)
        else {
            return false
        }

        keyDown.flags = []
        keyUp.flags = []
        keyDown.setIntegerValueField(.eventSourceUserData, value: TapInput.syntheticEventMarker)
        keyUp.setIntegerValueField(.eventSourceUserData, value: TapInput.syntheticEventMarker)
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
        guard ifCurrent() else { return false }
        keyDown.post(tap: .cghidEventTap)
        keyUp.post(tap: .cghidEventTap)
        return true
    }
}
