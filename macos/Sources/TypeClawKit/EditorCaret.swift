import ApplicationServices
import Carbon
import Foundation

/// One bounded AX read. Rust owns word boundaries and the edit interval.
public struct EditorSample {
    public let element: AXUIElement
    public let position: Int
    public let units: [UInt16]
    public let caret: Int
    fileprivate let count: Int

    public func follows(_ previous: EditorSample) -> Bool {
        CFEqual(element, previous.element) && position == previous.position + 1
    }
}

/// Validate a bounded range, never fetch the field's full value.
public struct EditorCaret {
    public let element: AXUIElement
    private let original: String
    private let sample: EditorSample
    private let end: Int
    private let position: Int

    public static func focused(pid: pid_t) -> AXUIElement? {
        guard pid > 0, AXIsProcessTrusted(), !IsSecureEventInputEnabled() else { return nil }
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.02)
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(app, kAXFocusedUIElementAttribute as CFString, &value) == .success,
              let value, CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
        let element = value as! AXUIElement
        AXUIElementSetMessagingTimeout(element, 0.02)
        var subrole: CFTypeRef?
        let status = AXUIElementCopyAttributeValue(element, kAXSubroleAttribute as CFString, &subrole)
        guard status == .success || status == .noValue || status == .attributeUnsupported,
              subrole as? String != kAXSecureTextFieldSubrole else { return nil }
        return element
    }

    private static func selection(_ element: AXUIElement) -> CFRange? {
        var value: CFTypeRef?
        var range = CFRange()
        guard AXUIElementCopyAttributeValue(element, kAXSelectedTextRangeAttribute as CFString, &value) == .success,
              let value, CFGetTypeID(value) == AXValueGetTypeID(),
              AXValueGetValue(value as! AXValue, .cfRange, &range), range.location >= 0 else { return nil }
        return range
    }

    public static func capture(_ element: AXUIElement, radius: Int) -> EditorSample? {
        var total: CFTypeRef?
        guard let range = selection(element), range.length == 0,
              AXUIElementCopyAttributeValue(element, kAXNumberOfCharactersAttribute as CFString, &total) == .success,
              let count = total as? Int, range.location <= count else { return nil }
        let start = max(0, range.location - radius)
        let end = min(count, range.location + radius)
        let text = end == start ? "" : string(element, start, end - start)
        guard let text, text.utf16.count == end - start else { return nil }
        return EditorSample(element: element, position: range.location, units: Array(text.utf16),
                            caret: range.location - start, count: count)
    }

    public init?(_ sample: EditorSample, expecting text: String, trailing: Int) {
        self.sample = sample
        element = sample.element
        position = sample.position
        original = text
        end = position + trailing
        guard matches(original, location: position) else { return nil }
    }

    private static func string(_ element: AXUIElement, _ location: Int, _ length: Int) -> String? {
        var range = CFRange(location: location, length: length)
        var value: CFTypeRef?
        guard let parameter = AXValueCreate(.cfRange, &range),
              AXUIElementCopyParameterizedAttributeValue(element, kAXStringForRangeParameterizedAttribute as CFString,
                                                          parameter, &value) == .success else { return nil }
        return value as? String
    }

    private func matches(_ text: String, location: Int, selected: Bool = false) -> Bool {
        let length = original.utf16.count
        let offset = position - sample.caret
        let upper = end - offset
        let lower = upper - length
        var total: CFTypeRef?
        guard lower >= 0, upper <= sample.units.count, text.utf16.count == length,
              let selection = Self.selection(element),
              selection.location == location, selection.length == (selected ? length : 0),
              AXUIElementCopyAttributeValue(element, kAXNumberOfCharactersAttribute as CFString, &total) == .success,
              total as? Int == sample.count else { return false }
        if sample.units.isEmpty { return true }
        guard let actual = Self.string(element, offset, sample.units.count) else { return false }
        let units = Array(actual.utf16)
        return units.count == sample.units.count &&
            units[..<lower].elementsEqual(sample.units[..<lower]) &&
            units[lower..<upper].elementsEqual(text.utf16) &&
            units[upper...].elementsEqual(sample.units[upper...])
    }

    func requestSelection() -> Bool {
        let length = original.utf16.count
        return length > 0 && matches(original, location: position) && setSelection(end - length, length)
    }

    // A successful setter only acknowledges the request. Chromium may
    // continue to report the exact previous state for several milliseconds.
    func selectionState() -> EditReadback {
        if matches(original, location: position) { return .pending }
        return matches(original, location: end - original.utf16.count, selected: true) ? .confirmed : .invalid
    }

    func insertionState(_ text: String) -> EditReadback {
        if matches(original, location: end - original.utf16.count, selected: true) { return .pending }
        return matches(text, location: end) ? .confirmed : .invalid
    }

    var needsRestoration: Bool { position != end }

    func restore(_ text: String) -> Bool {
        matches(text, location: end) && setSelection(position, 0)
    }

    func restoredState(_ text: String) -> EditReadback {
        if matches(text, location: end) { return .pending }
        return matches(text, location: position) ? .confirmed : .invalid
    }

    private func setSelection(_ location: Int, _ length: Int) -> Bool {
        var range = CFRange(location: location, length: length)
        guard let value = AXValueCreate(.cfRange, &range),
              AXUIElementSetAttributeValue(element, kAXSelectedTextRangeAttribute as CFString, value) == .success
        else { return false }
        return true
    }
}
