import Foundation

// Main-thread state. Only the snapshot read runs on the serial AX queue.
public final class AccessibilityRefresh {
    private let queue: DispatchQueue
    private var pending: DispatchWorkItem?
    public private(set) var generation: UInt64 = 0
    public var isPending: Bool { pending != nil }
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

    // The pending field may be protected. Keep no text or key identities.
    public func missedLetter(source: UInt64) {
        guard isPending, source != 0 else { discardPrefix(); return }
        if self.source != source { discardPrefix() }
        self.source = source
        missedLetters += 1
    }

    public func discardPrefix() {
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

    public func takePrefix(source: @autoclosure () -> UInt64) -> Int {
        defer { discardPrefix() }
        return missedLetters > 0 && self.source == source() ? missedLetters : 0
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
