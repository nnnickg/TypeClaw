import ApplicationServices
import Carbon
import Foundation

/// Recovered focus is usable only while two independent reads name
/// the same focused editor. No window, ancestor or remembered field is a substitute.
enum FocusLookup {
    typealias Failure = LayoutTrace.FocusFailure

    // Only a failed focus lookup can use the independent system read.
    // A failed security, ownership or field check must remain a rejection.
    static func canConsultSystem(_ status: Int32) -> Bool {
        status == AXError.noValue.rawValue || status == AXError.cannotComplete.rawValue
    }

    static func resolve<Element>(
        app: Result<Element, Failure>, pid: pid_t, recovering: Bool = false,
        rereadApp: () -> Result<Element, Failure>, system: () -> Result<Element, Failure>,
        owner: (Element) -> pid_t?, same: (Element, Element) -> Bool,
        foreground: () -> Bool, validate: (Element) -> Failure?,
        report: (Int32, pid_t?, Failure?) -> Void
    ) -> Result<Element, Failure> {
        let appError: Int32?
        switch app {
        case .success where recovering: appError = nil
        case .failure(.lookup(let status)) where canConsultSystem(status): appError = status
        default: return app
        }
        let useSystem = appError != nil
        var candidatePID: pid_t?
        func reject(_ failure: Failure) -> Result<Element, Failure> {
            if let appError { report(appError, candidatePID, failure) }
            return .failure(failure)
        }

        guard foreground() else { return reject(.frontmostChanged) }
        let candidate: Element
        switch useSystem ? system() : app {
        case .failure(let error): return reject(error)
        case .success(let element): candidate = element
        }
        candidatePID = owner(candidate)
        guard candidatePID == pid else { return reject(.wrongOwner) }
        if let failure = validate(candidate) { return reject(failure) }

        var confirmation = useSystem ? system() : rereadApp()
        // A busy second app lookup can still be confirmed independently.
        // Never substitute a new candidate or retry a rejected field.
        if !useSystem, case .failure(.lookup(AXError.cannotComplete.rawValue)) = confirmation {
            confirmation = system()
        }
        switch confirmation {
        case .failure(let error): return reject(error)
        case .success(let current):
            guard same(candidate, current), owner(current) == pid else { return reject(.focusChanged) }
        }
        guard foreground() else { return reject(.frontmostChanged) }
        if let appError { report(appError, candidatePID, nil) }
        return .success(candidate)
    }

    static func read(_ root: AXUIElement) -> Result<AXUIElement, Failure> {
        var raw: CFTypeRef?
        let status = AXUIElementCopyAttributeValue(root, kAXFocusedUIElementAttribute as CFString, &raw)
        guard status == .success else { return .failure(.lookup(status.rawValue)) }
        guard let raw, CFGetTypeID(raw) == AXUIElementGetTypeID() else { return .failure(.invalidElement) }
        return .success(raw as! AXUIElement)
    }

    static func owner(_ element: AXUIElement) -> pid_t? {
        var pid: pid_t = 0
        return AXUIElementGetPid(element, &pid) == .success && pid > 0 ? pid : nil
    }

    static func securityFailure(_ element: AXUIElement) -> Failure? {
        AXUIElementSetMessagingTimeout(element, 0.02)
        var subrole: CFTypeRef?
        let status = AXUIElementCopyAttributeValue(element, kAXSubroleAttribute as CFString, &subrole)
        guard status == .success || status == .noValue || status == .attributeUnsupported else {
            return .subrole(status.rawValue)
        }
        if status == .success && !(subrole is String) { return .invalidElement }
        return subrole as? String == kAXSecureTextFieldSubrole ? .secureField : nil
    }

    static func acceptsEnabledState(_ status: AXError, value: CFTypeRef?,
                                    canReplaceSelection: @autoclosure () -> Bool) -> Bool {
        // Some native editors omit AXEnabled. A selectable range alone can be read-only.
        if status == .attributeUnsupported && value == nil { return canReplaceSelection() }
        guard status == .success, let value, CFGetTypeID(value) == CFBooleanGetTypeID() else { return false }
        return value as? Bool == true
    }

    static func validateEditor(_ element: AXUIElement) -> Failure? {
        if let failure = securityFailure(element) { return failure }
        func attribute(_ name: String) -> CFTypeRef? {
            var raw: CFTypeRef?
            guard AXUIElementCopyAttributeValue(element, name as CFString, &raw) == .success else { return nil }
            return raw
        }
        guard let role = attribute(kAXRoleAttribute) as? String,
              role == kAXTextAreaRole || role == kAXTextFieldRole else { return .notEditor }
        func writable(_ name: String) -> Bool {
            var settable: DarwinBoolean = false
            return AXUIElementIsAttributeSettable(element, name as CFString, &settable) == .success
                && settable.boolValue
        }
        var enabled: CFTypeRef?
        let status = AXUIElementCopyAttributeValue(element, kAXEnabledAttribute as CFString, &enabled)
        // A busy provider has not answered AXEnabled. Reject this read,
        // but allow fresh discovery. An explicit false stays disabled.
        if status == .cannotComplete { return .lookup(status.rawValue) }
        guard acceptsEnabledState(status, value: enabled, canReplaceSelection: writable(kAXSelectedTextAttribute))
        else { return .disabledEditor }
        guard attribute(kAXFocusedAttribute) as? Bool == true else { return .notFocused }
        guard writable(kAXSelectedTextRangeAttribute) else { return .noEditableRange }
        return nil
    }
}
