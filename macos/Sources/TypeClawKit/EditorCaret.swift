import ApplicationServices
import Carbon
import Foundation

public enum QueuedCorrection {
    case automatic, manual, afterSpace

    public func canFinishOnSpace(_ plainSpace: Bool) -> Bool {
        self == .automatic && plainSpace
    }

    public func previousWord(_ original: String) -> String? {
        switch self {
        case .manual: return nil
        case .afterSpace: return original
        case .automatic:
            guard original.count > 1, original.last?.utf16.count == 1 else { return nil }
            return String(original.dropLast())
        }
    }
}

/// Validate a bounded range, never fetch the field's full value.
public struct EditorCaret {
    public let element: AXUIElement
    private let original: String
    public let delimiter: String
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

    // Only an explicit manual switch after deletion may inspect both sides of
    // the caret. Require a complete word within the configured UTF-16 bound.
    public static func editedWord(_ element: AXUIElement, limit: Int) -> (text: String, trailing: Int)? {
        var total: CFTypeRef?
        guard let range = selection(element), range.length == 0,
              AXUIElementCopyAttributeValue(element, kAXNumberOfCharactersAttribute as CFString, &total) == .success,
              let count = total as? Int, range.location <= count else { return nil }
        let start = max(0, range.location - limit - 1)
        let end = min(count, range.location + limit + 1)
        if end == start { return ("", 0) }
        guard let sample = string(element, start, end - start), sample.utf16.count == end - start else { return nil }
        return word(in: sample, caret: range.location - start, limit: limit)
    }

    static func word(in sample: String, caret: Int, limit: Int) -> (text: String, trailing: Int)? {
        let text = sample as NSString
        guard (0...text.length).contains(caret) else { return nil }
        let boundary = CharacterSet.whitespacesAndNewlines
        let left = text.rangeOfCharacter(from: boundary, options: .backwards, range: NSRange(location: 0, length: caret))
        let right = text.rangeOfCharacter(from: boundary, range: NSRange(location: caret, length: text.length - caret))
        let start = left.location == NSNotFound ? 0 : NSMaxRange(left)
        let end = right.location == NSNotFound ? text.length : right.location
        guard end - start <= limit else { return nil }
        return (text.substring(with: NSRange(location: start, length: end - start)), end - caret)
    }

    public init?(_ element: AXUIElement, expecting text: String, trailing: Int = 0, afterSpace: Bool = false) {
        guard let range = Self.selection(element), range.length == 0 else { return nil }
        self.element = element
        guard (0...text.utf16.count).contains(trailing) else { return nil }
        position = range.location
        // Replace the exact delimiter with the word in one edit. Otherwise the
        // next key can arrive between insertion and moving past the space.
        if afterSpace {
            guard position > 0, trailing == 0, !text.isEmpty,
                  let space = Self.verifiedSpace(Self.string(element, position - 1, 1)) else { return nil }
            delimiter = space
        } else {
            delimiter = ""
        }
        original = text + delimiter
        end = position + trailing
        guard matches(original) else { return nil }
    }

    private static func string(_ element: AXUIElement, _ location: Int, _ length: Int) -> String? {
        var range = CFRange(location: location, length: length)
        var value: CFTypeRef?
        guard let parameter = AXValueCreate(.cfRange, &range),
              AXUIElementCopyParameterizedAttributeValue(element, kAXStringForRangeParameterizedAttribute as CFString,
                                                          parameter, &value) == .success else { return nil }
        return value as? String
    }

    public func follows(_ previous: EditorCaret) -> Bool {
        CFEqual(element, previous.element) && position == previous.position + 1
    }

    public func matches(_ text: String) -> Bool {
        matches(text, location: position)
    }

    private func matches(_ text: String, location: Int, selected: Bool = false) -> Bool {
        let length = text.utf16.count
        let start = end - length
        var total: CFTypeRef?
        guard start >= 0, let selection = Self.selection(element),
              selection.location == location, selection.length == (selected ? length : 0),
              AXUIElementCopyAttributeValue(element, kAXNumberOfCharactersAttribute as CFString, &total) == .success,
              let count = total as? Int, count >= end,
              start == 0 || Self.string(element, start - 1, 1)?.first?.isWhitespace == true,
              !delimiter.isEmpty || count == end || Self.string(element, end, 1)?.first?.isWhitespace == true else { return false }
        return text.isEmpty || Self.string(element, start, length)?.utf16.elementsEqual(text.utf16) == true
    }

    static func verifiedSpace(_ boundary: String?) -> String? {
        // Chromium may expose a trailing space as a nonbreaking space.
        boundary == " " || boundary == "\u{00a0}" ? boundary : nil
    }

    func requestSelection() -> Bool {
        let length = original.utf16.count
        return length > 0 && matches(original) && setSelection(end - length, length)
    }

    // A successful setter only acknowledges the request. Chromium may
    // continue to report the exact previous state for several milliseconds.
    func selectionState() -> EditReadback {
        if matches(original) { return .pending }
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
        return matches(text) ? .confirmed : .invalid
    }

    private func setSelection(_ location: Int, _ length: Int) -> Bool {
        var range = CFRange(location: location, length: length)
        guard let value = AXValueCreate(.cfRange, &range),
              AXUIElementSetAttributeValue(element, kAXSelectedTextRangeAttribute as CFString, value) == .success
        else { return false }
        return true
    }
}
