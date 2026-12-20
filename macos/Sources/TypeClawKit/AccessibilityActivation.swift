import ApplicationServices
import Carbon
import Foundation

/// Request the editor tree on activation. Only a later live focus read can authorize an edit.
public enum AccessibilityActivation {
    public static func prepare(_ app: AXUIElement, bundleURL: URL?) -> Bool {
        guard AXIsProcessTrusted(), !IsSecureEventInputEnabled() else { return false }
        func flag(_ name: String) -> Bool? {
            var raw: CFTypeRef?
            guard AXUIElementCopyAttributeValue(app, name as CFString, &raw) == .success else { return nil }
            return raw as? Bool
        }
        func writable(_ name: String) -> Bool {
            var value: DarwinBoolean = false
            return AXUIElementIsAttributeSettable(app, name as CFString, &value) == .success && value.boolValue
        }
        func enable(_ name: String) {
            _ = AXUIElementSetAttributeValue(app, name as CFString, kCFBooleanTrue)
        }

        // Native apps also advertise the enhanced flag. Only request Chromium's
        // delayed web tree when neither focus API exposes an element.
        guard case .failure(.lookup(AXError.noValue.rawValue)) = FocusLookup.read(app),
              let bundleURL, Bundle(url: bundleURL)?.object(forInfoDictionaryKey: "ChromiumBaseVersion") is String,
              case .failure(.lookup(AXError.noValue.rawValue)) = FocusLookup.read(AXUIElementCreateSystemWide())
        else { return false }
        let enhanced = "AXEnhancedUserInterface"
        return requestEnhanced(read: { flag(enhanced) }, writable: { writable(enhanced) },
                               enable: { enable(enhanced) })
    }

    static func requestEnhanced(read: () -> Bool?, writable: () -> Bool, enable: () -> Void) -> Bool {
        guard let active = read() else { return false }
        if active { return true }
        guard writable() else { return false }
        enable()
        // Some hosts return AXError.notImplemented even though the flag changed.
        return read() == true
    }
}
