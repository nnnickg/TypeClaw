import Carbon
import Foundation

/// Cancelling an edit cannot withdraw a selection already sent to TIS.
public final class InputSourceRequest {
    public enum Resolution { case wait, confirm, rebind, reject }

    public let revision: UInt64
    public let started: TimeInterval
    public let generation: UInt64
    private let original: UInt64
    private let destination: UInt64

    public init(revision: UInt64, started: TimeInterval, generation: UInt64,
                original: UInt64, destination: UInt64) {
        self.revision = revision
        self.started = started
        self.generation = generation
        self.original = original
        self.destination = destination
    }

    public static func bindingCurrent(_ request: InputSourceRequest?, unchanged: () -> Bool,
                                      reconcile: () -> Void) -> Bool {
        if unchanged() { return true }
        guard request != nil else { return false }
        reconcile()
        return unchanged()
    }

    public func resolve(_ observed: UInt64, now: TimeInterval, generation: UInt64) -> Resolution {
        guard now - started < 0.25, observed != 0 else { return .reject }
        if observed == destination {
            return generation == self.generation ? .confirm : .rebind
        }
        return observed == original ? .wait : .reject
    }
}

public enum KeyboardSource {
    public static func id(_ source: TISInputSource) -> String? {
        guard let value = TISGetInputSourceProperty(source, kTISPropertyInputSourceID) else { return nil }
        return Unmanaged<CFString>.fromOpaque(value).takeUnretainedValue() as String
    }

    public static func available(includeDisabled: Bool = false) -> [TISInputSource] {
        let list = TISCreateInputSourceList(nil, includeDisabled)?.takeRetainedValue() as? [TISInputSource] ?? []
        return list.filter {
            guard let value = TISGetInputSourceProperty($0, kTISPropertyInputSourceIsSelectCapable) else { return false }
            return CFBooleanGetValue(Unmanaged<CFBoolean>.fromOpaque(value).takeUnretainedValue())
        }
    }

    public static func map(_ source: TISInputSource) -> [UInt32]? {
        guard let property = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData) else { return nil }
        let data = Unmanaged<CFData>.fromOpaque(property).takeUnretainedValue()
        guard let bytes = CFDataGetBytePtr(data) else { return nil }
        let layout = UnsafeRawPointer(bytes).assumingMemoryBound(to: UCKeyboardLayout.self)
        let keyboard = UInt32(LMGetKbdType())
        let width = TypeClawMacKeyCode.width
        var values = [UInt32](repeating: 0, count: 4 * width)
        for code: UInt16 in 0..<128 {
            guard let index = TypeClawMacKeyCode.position(for: code).map(Int.init) else { continue }
            for (row, flags) in [0, shiftKey, alphaLock, shiftKey | alphaLock].enumerated() {
                // Each probe owns a fresh state. Never complete a user's pending accent.
                var dead: UInt32 = 0
                var count = 0
                var units = [UniChar](repeating: 0, count: 4)
                let status = UCKeyTranslate(layout, code, UInt16(kUCKeyActionDown), UInt32(flags >> 8),
                    keyboard, 0, &dead, units.count, &count, &units)
                if status == noErr, dead == 0, count == 1 {
                    values[width * row + index] = UInt32(units[0])
                }
            }
        }
        return values
    }
}
