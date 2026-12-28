import Carbon
import CoreGraphics
import Foundation

/// Only the event tap produces input. The engine and all editor state stay on
/// main. Never carry a CGEvent (which may include Unicode or other payloads)
/// across the thread boundary.
public struct TapInput {
    public static let syntheticEventMarker: Int64 = 0x5459464c4f57
    public let type: CGEventType
    public let keyCode: UInt16
    public let flags: CGEventFlags
    public internal(set) var receivedAt: UInt64 = 0

    public init(type: CGEventType, keyCode: UInt16, flags: CGEventFlags) {
        self.type = type
        self.keyCode = keyCode
        self.flags = flags
    }

    public var shiftLike: Bool {
        type == .flagsChanged && [kVK_Shift, kVK_RightShift, kVK_CapsLock].contains(Int(keyCode))
    }

    public var isOption: Bool {
        type == .flagsChanged && (keyCode == kVK_Option || keyCode == kVK_RightOption)
    }

    public var otherShortcutModifiers: CGEventFlags {
        flags.intersection([.maskShift, .maskControl, .maskCommand])
    }
}

public struct StandaloneOption {
    public enum Phase: Equatable { case pressed, released, canceled }

    private var pressedKey: UInt16?
    private var chord = false

    public init() {}

    public mutating func observe(_ event: TapInput) -> Phase {
        guard event.flags.contains(.maskAlternate) else {
            defer { self = StandaloneOption() }
            return event.isOption && !chord && pressedKey == event.keyCode
                && event.otherShortcutModifiers.isEmpty ? .released : .canceled
        }
        // The aggregate Option flag stays set when one of two Option keys
        // is released. Do not interpret that edge as another standalone tap.
        guard event.isOption, event.otherShortcutModifiers.isEmpty, pressedKey == nil, !chord else {
            chord = true
            return .canceled
        }
        pressedKey = event.keyCode
        return .pressed
    }
}

public final class InputDelivery {
    private let lock = NSLock()
    private var context: UInt64 = 0
    private var received: UInt64 = 0
    private var delivered: UInt64 = 0
    private var queued = 0
    private var overflow = false
    private var expired = false

    public init() {}

    // A new key must invalidate an edit even when main is inside an AX call
    // and hasn't had a chance to process that key yet.
    public var revision: UInt64? {
        lock.withLock { received == delivered && !overflow ? received : nil }
    }

    // Check and invalidate under one lock so an intervening key cannot
    // make an interrupted prefix look complete.
    @discardableResult
    public func invalidate() -> Bool {
        lock.withLock {
            let drained = received == delivered && !overflow
            context &+= 1
            received &+= 1
            delivered = received
            queued = 0
            overflow = false
            expired = false
            return drained
        }
    }

    /// A nil input is a reset boundary. Keep the backlog bounded even when
    /// the target editor hangs. Never replay a burst after a focus change.
    public func submit(_ input: TapInput?, deliver: @escaping (TapInput?) -> Void) {
        let arrival = DispatchTime.now().uptimeNanoseconds
        lock.lock()
        if overflow {
            lock.unlock()
            return
        }
        if queued >= 32 {
            context &+= 1
            received &+= 1
            overflow = true
            queued = 0
            let epoch = context
            lock.unlock()
            DispatchQueue.main.async { [self] in
                let valid = lock.withLock {
                    guard epoch == context else { return false }
                    overflow = false
                    expired = false
                    delivered = received
                    return true
                }
                if valid { deliver(nil) }
            }
            return
        }
        if input?.shiftLike != true { received &+= 1 }
        let revision = received
        let epoch = context
        queued += 1
        lock.unlock()

        DispatchQueue.main.async { [self] in
            // Expiry ends the old token, not the focus epoch. Later keys
            // still have their own deadlines and only the tail can edit.
            let wait = DispatchTime.now().uptimeNanoseconds - arrival
            let stale = wait >= 250_000_000
            let valid = lock.withLock {
                guard epoch == context else { return false }
                queued -= 1
                delivered = revision
                defer { expired = stale }
                return !stale || !expired
            }
            guard valid else { return }
            if stale {
                deliver(nil)
            } else {
                var event = input
                event?.receivedAt = arrival
                deliver(event)
            }
            if performanceLogAll && input?.type == .keyDown {
                logPerformance(name: "input.queueWait", elapsedMs: Double(wait) / 1_000_000, thresholdMs: 0)
            }
        }
    }
}
