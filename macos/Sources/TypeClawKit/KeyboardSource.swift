import Carbon
import Foundation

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
        let extras = [kVK_ANSI_1, kVK_ANSI_2, kVK_ANSI_3, kVK_ANSI_4, kVK_ANSI_5, kVK_ANSI_6,
                      kVK_ANSI_7, kVK_ANSI_8, kVK_ANSI_9, kVK_ANSI_0, kVK_ANSI_Minus, kVK_ANSI_Equal,
                      kVK_ANSI_Slash, kVK_ISO_Section]
        let width = 34 + extras.count
        var values = [UInt32](repeating: 0, count: 4 * width)
        for code: UInt16 in 0..<128 {
            guard let index = TypeClawMacKeyCode.physicalKeyIndex(for: code).map(Int.init) ?? extras.firstIndex(of: Int(code)).map({ 34 + $0 }) else { continue }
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
