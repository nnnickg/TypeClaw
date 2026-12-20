import ApplicationServices
import Carbon
import Foundation

/// A system-wide result is usable only while two independent reads name
/// the same focused editor. No window, ancestor or remembered field is a substitute.
enum FocusLookup {
    typealias Failure = LayoutTrace.FocusFailure

    static func resolve<Element>(
        app: Result<Element, Failure>, pid: pid_t, recovering: Bool = false,
        system: () -> Result<Element, Failure>,
        owner: (Element) -> pid_t?, same: (Element, Element) -> Bool,
        foreground: () -> Bool, validate: (Element) -> Failure?,
        report: (pid_t?, Failure?) -> Void
    ) -> Result<Element, Failure> {
        if recovering, case .success(let field) = app {
            guard foreground() else { return .failure(.frontmostChanged) }
            guard owner(field) == pid else { return .failure(.wrongOwner) }
            if let failure = validate(field) { return .failure(failure) }
            return app
        }
        guard case .failure(.lookup(let status)) = app,
              status == AXError.noValue.rawValue else { return app }
        var candidatePID: pid_t?
        func reject(_ failure: Failure) -> Result<Element, Failure> {
            report(candidatePID, failure)
            return .failure(failure)
        }

        guard foreground() else { return reject(.frontmostChanged) }
        let candidate: Element
        switch system() {
        case .failure(let error): return reject(error)
        case .success(let element): candidate = element
        }
        candidatePID = owner(candidate)
        guard candidatePID == pid else { return reject(.wrongOwner) }
        if let failure = validate(candidate) { return reject(failure) }

        switch system() {
        case .failure(let error): return reject(error)
        case .success(let current):
            guard same(candidate, current), owner(current) == pid else { return reject(.focusChanged) }
        }
        guard foreground() else { return reject(.frontmostChanged) }
        report(candidatePID, nil)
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

    static func validateEditor(_ element: AXUIElement) -> Failure? {
        if let failure = securityFailure(element) { return failure }
        func attribute(_ name: String) -> CFTypeRef? {
            var raw: CFTypeRef?
            guard AXUIElementCopyAttributeValue(element, name as CFString, &raw) == .success else { return nil }
            return raw
        }
        guard let role = attribute(kAXRoleAttribute) as? String,
              role == kAXTextAreaRole || role == kAXTextFieldRole else { return .notEditor }
        guard attribute(kAXEnabledAttribute) as? Bool == true else { return .disabledEditor }
        guard attribute(kAXFocusedAttribute) as? Bool == true else { return .notFocused }
        var settable: DarwinBoolean = false
        guard AXUIElementIsAttributeSettable(element, kAXSelectedTextRangeAttribute as CFString, &settable) == .success,
              settable.boolValue else { return .noEditableRange }
        return nil
    }
}
