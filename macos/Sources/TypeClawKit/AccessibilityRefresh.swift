import ApplicationServices
import Foundation

// Main-thread state. Only the snapshot read runs on the serial AX queue.
public final class AccessibilityRefresh {
    private let queue: DispatchQueue
    private var pending: DispatchWorkItem?
    public private(set) var generation: UInt64 = 0
    public var isPending: Bool { pending != nil }
    public var verifyingField: Bool { isPending && (interrupted != nil || missedLetters > 0) }
    private var interrupted: (field: AXUIElement, units: [UInt16])?
    private var missedLetters = 0
    private var source: UInt64 = 0

    public init(qos: DispatchQoS = .utility) {
        queue = DispatchQueue(label: "io.github.nnnickg.typeclaw.host-refresh", qos: qos)
    }

    public static func needsActivation(
        frontmost: pid_t, observed: pid_t?, hasContext: Bool, refreshing: Bool
    ) -> Bool {
        frontmost != observed || (!hasContext && !refreshing)
    }

    public func invalidate() {
        pending?.cancel()
        pending = nil
        generation &+= 1
        discardPrefix()
    }

    // A newly activated provider may still be exposing the window.
    // This only permits another policy read, never an edit or a focus override.
    public static func canDiscover(after failure: LayoutTrace.FocusFailure) -> Bool {
        switch failure {
        case .notEditor: return true
        case .lookup(let status): return FocusLookup.canConsultSystem(status)
        default: return false
        }
    }

    // Empty units pin a newly exposed field without reading it before
    // policy approval. Subsequent letters contribute only a count.
    public func rememberPrefix(_ units: [UInt16], field: AXUIElement, source: UInt64) {
        guard isPending, source != 0 else { return }
        self.source = source
        interrupted = (field, units)
    }

    public func missedLetter(source: UInt64) {
        guard isPending, source != 0 else { discardPrefix(); return }
        if self.source != source { discardPrefix() }
        self.source = source
        missedLetters += 1
    }

    public func discardPrefix() {
        interrupted = nil
        source = 0
        missedLetters = 0
    }

    // Keep the count through a bare Option tap, never the tap itself.
    // A shortcut's keyDown or a changed source still discards the count.
    public func modifierChanged(_ event: TapInput) {
        if !event.shiftLike && !(event.isOption && event.otherShortcutModifiers.isEmpty) {
            discardPrefix()
        }
    }

    public struct Prefix {
        fileprivate let known: [UInt16]
        fileprivate let verifiedField: Bool
        public let count: Int

        public func awaitingLetter(units: [UInt16], caret: Int) -> Bool {
            guard verifiedField, count > known.count, caret >= count - 1, caret <= units.count else { return false }
            return units[(caret - (count - 1))..<caret].starts(with: known)
        }

        @discardableResult
        public func recover(in engine: TypeClawEngine, units: [UInt16], caret: Int) -> Bool {
            guard caret >= count, caret <= units.count,
                  units[(caret - count)..<caret].starts(with: known) else { return false }
            return engine.recoverPrefix(units, caret: caret, missed: count)
        }
    }

    public func takePrefix(source: @autoclosure () -> UInt64, field: AXUIElement? = nil) -> Prefix? {
        defer { discardPrefix() }
        guard self.source != 0, self.source == source(), missedLetters > 0 || interrupted?.units.isEmpty == false else { return nil }
        if let interrupted {
            guard let field, CFEqual(field, interrupted.field) else { return nil }
            return Prefix(known: interrupted.units, verifiedField: true, count: interrupted.units.count + missedLetters)
        }
        return Prefix(known: [], verifiedField: false, count: missedLetters)
    }

    public func request<Snapshot>(
        after delay: TimeInterval,
        read: @escaping () -> Snapshot,
        apply: @escaping (Snapshot) -> Void
    ) {
        invalidate()
        let requested = generation
        // Cancel the queued read itself. A read already in progress can finish,
        // but its result belongs only to the focus that requested it.
        let work = DispatchWorkItem { [weak self] in
            let snapshot = read()
            DispatchQueue.main.async {
                guard let self, requested == self.generation else { return }
                self.pending = nil
                apply(snapshot)
            }
        }
        pending = work
        queue.asyncAfter(deadline: .now() + delay, execute: work)
    }
}
