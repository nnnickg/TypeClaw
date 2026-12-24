import Carbon
import CoreGraphics
import Foundation

/// Only the event tap produces input. The engine and all editor state stay on
/// main. Never carry a CGEvent (which may include Unicode or other payloads)
/// across the thread boundary.
public struct TapInput {
    public let type: CGEventType
    public let keyCode: UInt16
    public let flags: CGEventFlags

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

public final class InputDelivery {
    private let lock = NSLock()
    private var context: UInt64 = 0
    private var received: UInt64 = 0
    private var delivered: UInt64 = 0
    private var queued = 0
    private var overflow = false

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
            lock.unlock()
            DispatchQueue.main.async { [self] in
                lock.withLock {
                    overflow = false
                    delivered = received
                }
                deliver(nil)
            }
            return
        }
        if input?.shiftLike != true { received &+= 1 }
        let revision = received
        let epoch = context
        queued += 1
        lock.unlock()

        DispatchQueue.main.async { [self] in
            let valid = lock.withLock {
                queued -= 1
                guard epoch == context else { return false }
                delivered = revision
                return true
            }
            guard valid else { return }
            if DispatchTime.now().uptimeNanoseconds - arrival >= 250_000_000 {
                invalidate()
                deliver(nil)
            } else {
                deliver(input)
            }
        }
    }
}
