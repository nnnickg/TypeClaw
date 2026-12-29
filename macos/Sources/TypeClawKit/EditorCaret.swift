import AppKit
import ApplicationServices
import Carbon
import Foundation
import TypeClawFFI

/// One bounded AX read. Rust owns word boundaries and the edit interval.
public struct EditorSample {
    public let element: AXUIElement
    public let position: Int
    public let units: [UInt16]
    public let caret: Int
    let count: Int
    let radius: Int
    fileprivate let rawUnits: [UInt16]
    fileprivate let rawCaret: Int

    init(element: AXUIElement, position: Int, units: [UInt16], caret: Int, count: Int, radius: Int) {
        self.element = element
        self.position = position
        self.count = count
        self.radius = radius
        rawUnits = units
        rawCaret = caret

        // A clipped AX range can start or end inside a surrogate pair.
        // Keep the raw units in the live proof and give Rust valid edges.
        let left = caret > 0 && position > caret && (0xDC00...0xDFFF).contains(units[0]) ? 1 : 0
        let rightCount = units.count - caret
        let right = rightCount > 0 && count - position > rightCount
            && (0xD800...0xDBFF).contains(units[units.count - 1]) ? 1 : 0
        self.units = left == 0 && right == 0 ? units : Array(units[left..<(units.count - right)])
        self.caret = caret - left
    }

    public func matches(_ other: EditorSample) -> Bool {
        CFEqual(element, other.element) && position == other.position && count == other.count
            && rawCaret == other.rawCaret && rawUnits == other.rawUnits
    }

    public func addsOneUnit(to previous: EditorSample) -> Bool {
        guard follows(previous), count == previous.count + 1, rawCaret > 0 else { return false }
        return rawUnits[..<(rawCaret - 1)]
            .elementsEqual(previous.rawUnits[..<previous.rawCaret].suffix(rawCaret - 1))
            && rawUnits[rawCaret...].elementsEqual(previous.rawUnits[previous.rawCaret...])
    }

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
        try? focusResult(pid: pid).get()
    }

    public static func focusResult(pid: pid_t) -> Result<AXUIElement, LayoutTrace.FocusFailure> {
        let result = readFocus(pid: pid)
        if case .success(let element) = result, let error = FocusLookup.securityFailure(element) {
            return .failure(error)
        }
        return result
    }

    private static func readFocus(pid: pid_t, system: Bool = false) -> Result<AXUIElement, LayoutTrace.FocusFailure> {
        guard pid > 0 else { return .failure(.invalidPID) }
        guard AXIsProcessTrusted() else { return .failure(.untrusted) }
        guard !IsSecureEventInputEnabled() else { return .failure(.secureInput) }
        if system { return FocusLookup.read(AXUIElementCreateSystemWide()) }
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.02)
        return FocusLookup.read(app)
    }

    public static func focusResult(
        pid: pid_t, recovering: Bool = false, foreground: () -> Bool, policyMatches: (AXUIElement) -> Bool,
        report: (Int32, pid_t?, LayoutTrace.FocusFailure?) -> Void
    ) -> Result<AXUIElement, LayoutTrace.FocusFailure> {
        // Recovery checks security as part of full editor validation.
        let primary = recovering ? readFocus(pid: pid) : focusResult(pid: pid)
        return FocusLookup.resolve(
            app: primary, pid: pid, recovering: recovering,
            rereadApp: { readFocus(pid: pid) }, system: { readFocus(pid: pid, system: true) },
            owner: FocusLookup.owner, same: { CFEqual($0, $1) },
            foreground: foreground,
            validate: { element in
                if let failure = FocusLookup.validateEditor(element) { return failure }
                guard policyMatches(element) else { return .policyPending }
                return nil
            }, report: report
        )
    }

    /// Background policy discovery only. The live edit path must independently
    /// validate ownership, foreground identity, focus, security and selection.
    public static func policyFocus(
        app: AXUIElement, pid: pid_t, bothMissing: () -> Void
    ) -> AXUIElement? {
        let primary = FocusLookup.read(app)
        guard case .failure(.lookup(let status)) = primary, FocusLookup.canConsultSystem(status) else {
            return try? primary.get()
        }
        guard pid > 0, AXIsProcessTrusted(), !IsSecureEventInputEnabled() else { return nil }
        let system = FocusLookup.read(AXUIElementCreateSystemWide())
        if status == AXError.noValue.rawValue, case .failure(.lookup(let systemStatus)) = system,
           systemStatus == status {
            bothMissing()
        }
        guard case .success(let candidate) = system,
              FocusLookup.owner(candidate) == pid, FocusLookup.validateEditor(candidate) == nil
        else { return nil }
        return candidate
    }

    private static func selection(_ element: AXUIElement) -> CFRange? {
        var value: CFTypeRef?
        var range = CFRange()
        guard AXUIElementCopyAttributeValue(element, kAXSelectedTextRangeAttribute as CFString, &value) == .success,
              let value, CFGetTypeID(value) == AXValueGetTypeID(),
              AXValueGetValue(value as! AXValue, .cfRange, &range), range.location >= 0 else { return nil }
        return range
    }

    public static func capturePrefix(_ element: AXUIElement, pid: pid_t, radius: Int) -> EditorSample? {
        guard FocusLookup.owner(element) == pid, FocusLookup.validateEditor(element) == nil else { return nil }
        return capture(element, radius: radius)
    }

    public static func capture(_ element: AXUIElement, radius: Int) -> EditorSample? {
        var total: CFTypeRef?
        guard let range = selection(element), range.length == 0,
              AXUIElementCopyAttributeValue(element, kAXNumberOfCharactersAttribute as CFString, &total) == .success,
              let count = total as? Int, range.location <= count else { return nil }
        let start = max(0, range.location - radius)
        let end = min(count, range.location + radius)
        let sample = end == start ? [] : units(element, start, end - start)
        guard let sample else { return nil }
        return EditorSample(element: element, position: range.location, units: sample,
                            caret: range.location - start, count: count, radius: radius)
    }

    public init?(_ sample: EditorSample, expecting text: String, trailing: Int) {
        self.sample = sample
        element = sample.element
        position = sample.position
        original = text
        end = position + trailing
        // Nonempty edits recheck the live sample immediately before selecting.
        if text.isEmpty, !matches(original, location: position) { return nil }
    }

    private static func text(_ element: AXUIElement, _ location: Int, _ length: Int) -> CFString? {
        var range = CFRange(location: location, length: length)
        var value: CFTypeRef?
        guard let parameter = AXValueCreate(.cfRange, &range),
              AXUIElementCopyParameterizedAttributeValue(element, kAXStringForRangeParameterizedAttribute as CFString,
                                                          parameter, &value) == .success,
              let value, CFGetTypeID(value) == CFStringGetTypeID() else { return nil }
        return (value as! CFString)
    }

    private static func units(_ element: AXUIElement, _ location: Int, _ length: Int) -> [UInt16]? {
        guard let text = text(element, location, length), CFStringGetLength(text) == length else { return nil }
        var units = [UInt16](repeating: 0, count: length)
        CFStringGetCharacters(text, CFRange(location: 0, length: length), &units)
        return units
    }

    private func matches(_ text: String, location: Int) -> Bool {
        guard let selection = Self.selection(element),
              selection.location == location, selection.length == 0 else { return false }
        return readWord()?.elementsEqual(text.utf16) == true
    }

    private func readWord() -> ArraySlice<UInt16>? {
        let length = original.utf16.count
        let offset = position - sample.rawCaret
        let upper = end - offset
        let lower = upper - length
        var total: CFTypeRef?
        guard lower >= 0, upper <= sample.rawUnits.count,
              AXUIElementCopyAttributeValue(element, kAXNumberOfCharactersAttribute as CFString, &total) == .success,
              total as? Int == sample.count else { return nil }
        if sample.rawUnits.isEmpty { return [] }
        guard let units = Self.units(element, offset, sample.rawUnits.count),
              units[..<lower].elementsEqual(sample.rawUnits[..<lower]),
              units[upper...].elementsEqual(sample.rawUnits[upper...]) else { return nil }
        return units[lower..<upper]
    }

    // Chromium web text areas expose the range setter without AppKit's
    // shared text system. Never select live text if this provider lacks it.
    var supportsRangeWrite: Bool? {
        var raw: CFArray?
        guard AXUIElementCopyParameterizedAttributeNames(element, &raw) == .success,
              let names = raw as? [String] else { return nil }
        let supported = names.contains("AXReplaceRangeWithText")
        if names.contains("AXSharedTextElementForIndex") { return supported }
        guard let pid = FocusLookup.owner(element),
              let app = NSRunningApplication(processIdentifier: pid) else { return nil }
        guard let url = app.bundleURL,
              AccessibilityActivation.advertisesChromium(Bundle(url: url)?.infoDictionary) else { return false }
        var role: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, kAXRoleAttribute as CFString, &role) == .success else {
            return nil
        }
        guard role as? String == kAXTextAreaRole else { return false }
        return supported ? true : nil
    }

    private func ownsFocus() -> Bool {
        guard let owner = FocusLookup.owner(element),
              NSWorkspace.shared.frontmostApplication?.processIdentifier == owner,
              let focused = Self.focused(pid: owner) else { return false }
        return CFEqual(element, focused)
    }

    private func ownsCaret() -> Bool {
        guard ownsFocus(), let current = Self.selection(element) else { return false }
        return current.length == 0 && current.location == position
    }

    func writeRange(_ text: String, validate: () -> Bool, authorize: () -> Bool, isCurrent: () -> Bool) -> Bool {
        var range = word
        guard range.length > 0, text.utf16.count == range.length,
              let value = AXValueCreate(.cfRange, &range),
              matches(original, location: position), validate(), ownsCaret(), authorize() else { return false }
        // The provider can move focus or the caret without a new input revision.
        // A key can arrive while AX is reading. Check the revision on both sides.
        guard isCurrent(), ownsCaret(), matches(original, location: position), isCurrent() else { return false }
        let parameters = ["AXReplacementRange": value, "AXReplacementText": text as CFString] as CFDictionary
        var result: CFTypeRef?
        return AXUIElementCopyParameterizedAttributeValue(element, "AXReplaceRangeWithText" as CFString,
                                                           parameters, &result) == .success && result as? Bool == true
    }

    func requestSelection(ifCurrent: () -> Bool) -> Bool {
        let length = original.utf16.count
        return length > 0 && matches(original, location: position)
            && setSelection(end - length, length, ifCurrent: ifCurrent)
    }

    func cancelSelection(ifValid: () -> Bool, ifCurrent: () -> Bool) {
        guard ifValid(), ifCurrent(), selectionState() == .confirmed, ifCurrent(), ifValid() else { return }
        Self.collapseOwnedSelection(word, selection: { Self.selection(element) }, ifCurrent: ifCurrent) {
            _ = setSelection(position, 0, ifCurrent: ifCurrent)
        }
    }

    // Even the exact same range can belong to a new click during the last AX read.
    static func collapseOwnedSelection(_ word: CFRange, selection: () -> CFRange?,
                                       ifCurrent: () -> Bool, collapse: () -> Void) {
        guard ifCurrent(), let selected = selection(),
              selected.location == word.location, selected.length == word.length,
              ifCurrent() else { return }
        collapse()
    }

    // A successful setter only acknowledges the request. Chromium may
    // continue to report the exact previous state for several milliseconds.
    private func readback(from prior: CFRange, _ before: String,
                          to expected: CFRange, _ after: String) -> EditReadback {
        Self.readback(from: prior, before, to: expected, after,
                      selection: { Self.selection(element) }, content: readWord)
    }

    static func readback(from prior: CFRange, _ before: String,
                         to expected: CFRange, _ after: String,
                         selection: () -> CFRange?, content: () -> ArraySlice<UInt16>?) -> EditReadback {
        func matches(_ range: CFRange?, _ target: CFRange) -> Bool {
            range?.location == target.location && range?.length == target.length
        }
        let range = selection()
        let wasPrior = matches(range, prior)
        let atTarget = matches(range, expected)
        guard wasPrior || atTarget, let units = content() else { return .invalid }
        let old = units.elementsEqual(before.utf16)
        let new = units.elementsEqual(after.utf16)
        // Equal text does not prove that the selection survived the AX read.
        if atTarget && new && !matches(selection(), expected) { return .invalid }
        let rechecked = !atTarget && !old && new && expected.length == 0 && matches(selection(), expected)
        switch typeclaw_edit_classify(wasPrior ? 1 : 0, atTarget ? 1 : 0, old ? 1 : 0,
                                     new ? 1 : 0, rechecked ? 1 : 0) {
        case UInt8(TC_READ_PENDING): return .pending
        case UInt8(TC_READ_CONFIRMED): return .confirmed
        default: return .invalid
        }
    }

    private var word: CFRange { CFRange(location: end - original.utf16.count, length: original.utf16.count) }
    private var caret: CFRange { CFRange(location: position, length: 0) }
    private var inserted: CFRange { CFRange(location: end, length: 0) }

    func selectionState() -> EditReadback {
        readback(from: caret, original, to: word, original)
    }

    // A direct write has no prior selection. Chromium may publish the
    // original at the same caret for several frames, even inside the word.
    func rangeInsertionState(_ text: String) -> (state: EditReadback, restore: Bool) {
        if let range = Self.selection(element), range.length == 0, range.location == position {
            guard let units = readWord(), let checked = Self.selection(element),
                  checked.length == 0, checked.location == position else { return (.invalid, false) }
            if units.elementsEqual(text.utf16) { return (.confirmed, false) }
            if units.elementsEqual(original.utf16) { return (.pending, false) }
            return (.invalid, false)
        }
        return (insertionState(text), needsRestoration)
    }

    func insertionState(_ text: String) -> EditReadback {
        let result = readback(from: word, original, to: inserted, text)
        guard result == .invalid, !needsRestoration, position == sample.count,
              position == sample.caret, position < sample.radius else { return result }
        return Self.completionState(before: sample.units, replacement: text, radius: sample.radius,
            selection: { Self.selection(element) },
            count: {
                var total: CFTypeRef?
                guard AXUIElementCopyAttributeValue(element, kAXNumberOfCharactersAttribute as CFString,
                                                    &total) == .success else { return nil }
                return total as? Int
            },
            read: { Self.text(element, 0, $0).map { $0 as String } })
    }

    // A suggestion can arrive in the same frame as the write. Observe it only.
    static func completionState(before: [UInt16], replacement: String, radius: Int,
                                selection: () -> CFRange?, count: () -> Int?,
                                read: (Int) -> String?) -> EditReadback {
        guard let range = selection(), range.location == before.count,
              range.length > 0, range.length < radius,
              let total = count(), total == before.count + range.length,
              let value = read(total), value.utf16.count == total else { return .invalid }
        let inserted = Array(replacement.utf16)
        guard typeclaw_edit_confirms_completion(before, before.count, inserted, inserted.count,
                                               Array(value.utf16), total, range.length) != 0,
              let current = selection(), current.location == range.location,
              current.length == range.length, count() == total,
              read(total)?.utf16.elementsEqual(value.utf16) == true else { return .invalid }
        return .confirmed
    }

    var needsRestoration: Bool { position != end }

    func restore(_ text: String, ifCurrent: () -> Bool) -> Bool {
        ownsFocus() && matches(text, location: end) && setSelection(position, 0, ifCurrent: ifCurrent)
    }

    func restoredState(_ text: String) -> EditReadback {
        readback(from: inserted, text, to: caret, text)
    }

    private func setSelection(_ location: Int, _ length: Int, ifCurrent: () -> Bool) -> Bool {
        var range = CFRange(location: location, length: length)
        guard let value = AXValueCreate(.cfRange, &range), ifCurrent(),
              AXUIElementSetAttributeValue(element, kAXSelectedTextRangeAttribute as CFString, value) == .success
        else { return false }
        return true
    }
}
