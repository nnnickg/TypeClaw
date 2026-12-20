import Foundation

// Main-thread state. Only the snapshot read runs on the serial AX queue.
public final class AccessibilityRefresh {
    private let queue = DispatchQueue(label: "io.github.nnnickg.typeclaw.host-refresh", qos: .utility)
    private var pending: DispatchWorkItem?
    public private(set) var generation: UInt64 = 0
    public var isPending: Bool { pending != nil }

    public init() {}

    public static func needsActivation(
        frontmost: pid_t, observed: pid_t?, hasContext: Bool, refreshing: Bool
    ) -> Bool {
        frontmost != observed || (!hasContext && !refreshing)
    }

    public func invalidate() {
        pending?.cancel()
        pending = nil
        generation &+= 1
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
