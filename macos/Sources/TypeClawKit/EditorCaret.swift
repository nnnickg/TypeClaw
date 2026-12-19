import ApplicationServices
import Carbon
import Foundation

/// Validate a bounded range, never fetch the field's full value.
public struct EditorCaret {
    public let element: AXUIElement
    private let end: Int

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

    public init?(_ element: AXUIElement, expecting text: String) {
        guard let range = Self.selection(element), range.length == 0 else { return nil }
        self.element = element
        end = range.location
        guard matches(text) else { return nil }
    }

    private func string(_ location: Int, _ length: Int) -> String? {
        var range = CFRange(location: location, length: length)
        var value: CFTypeRef?
        guard let parameter = AXValueCreate(.cfRange, &range),
              AXUIElementCopyParameterizedAttributeValue(element, kAXStringForRangeParameterizedAttribute as CFString,
                                                          parameter, &value) == .success else { return nil }
        return value as? String
    }

    public func matches(_ text: String, selected: Bool = false) -> Bool {
        let length = text.utf16.count
        let start = end - length
        var total: CFTypeRef?
        guard start >= 0, let selection = Self.selection(element),
              selection.location == (selected ? start : end), selection.length == (selected ? length : 0),
              AXUIElementCopyAttributeValue(element, kAXNumberOfCharactersAttribute as CFString, &total) == .success,
              let count = total as? Int, count >= end,
              start == 0 || string(start - 1, 1)?.first?.isWhitespace == true,
              count == end || string(end, 1)?.first?.isWhitespace == true else { return false }
        return text.isEmpty || string(start, length)?.utf16.elementsEqual(text.utf16) == true
    }

    public func select(_ text: String) -> Bool {
        guard !text.isEmpty, matches(text) else { return false }
        var range = CFRange(location: end - text.utf16.count, length: text.utf16.count)
        guard let value = AXValueCreate(.cfRange, &range),
              AXUIElementSetAttributeValue(element, kAXSelectedTextRangeAttribute as CFString, value) == .success
        else { return false }
        return matches(text, selected: true)
    }
}
