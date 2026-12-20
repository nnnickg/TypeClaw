import ApplicationServices
import Carbon
import Foundation

/// Each foreground activation gets one attempt per flag. Waiting for a provider
/// to publish focus is read-only and never blocks the event tap.
public final class AccessibilityActivation {
    private let worker = AccessibilityRefresh()
    public private(set) var requiresVerifiedFocus = false

    public init() {}

    public func recordLookup<Element>(_ result: Result<Element, LayoutTrace.FocusFailure>) {
        // The event tap and activation probe can observe different stages of
        // the same startup. Neither a timeout nor a late tree grants trust.
        switch result {
        case .failure(.lookup(AXError.noValue.rawValue)), .failure(.lookup(AXError.cannotComplete.rawValue)):
            requiresVerifiedFocus = true
        default: break
        }
    }

    public func stopProbing() { worker.invalidate() }

    public func reset() {
        stopProbing()
        requiresVerifiedFocus = false
    }

    public func start(pid: pid_t, bundleURL: URL?, active: @escaping () -> Bool,
                      refresh: @escaping () -> Void) {
        guard pid > 0 else { return }
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.02)
        run(probe: { step in
            func allowed() -> Bool {
                active() && AXIsProcessTrusted() && !IsSecureEventInputEnabled()
            }
            guard allowed() else { return .stop }
            return Self.probe(step, focus: {
                FocusLookup.read($0 ? AXUIElementCreateSystemWide() : app).map(FocusLookup.owner)
            }, supportsEnhanced: {
                // Native apps can expose this flag too. Require evidence of
                // Chromium before requesting its delayed accessibility tree.
                guard let bundleURL else { return false }
                return Bundle(url: bundleURL)?.object(forInfoDictionaryKey: "ChromiumBaseVersion") is String
            }, request: { Self.request($0, on: app, allowed: allowed) }, pid: pid)
        }, refresh: { if active() { refresh() } })
    }

    enum Step: Equatable {
        case manual, enhanced(manualEnabled: Bool), poll
    }
    enum Outcome: Equatable {
        case next(Step), refresh, stop
    }

    // Request manual access immediately, allow foreground ownership to settle,
    // then back off to one read per second. Never poll indefinitely.
    func run(delays: ArraySlice<TimeInterval> = [0, 0.25, 0.25, 0.5, 1, 1, 1],
             step: Step = .manual, probe: @escaping (Step) -> Outcome, refresh: @escaping () -> Void) {
        guard let delay = delays.first else { return }
        worker.request(after: delay, read: { probe(step) }) { [weak self] outcome in
            switch outcome {
            case .stop: return
            case .refresh: refresh()
            case .next(let next):
                if next == .poll { self?.requiresVerifiedFocus = true }
                self?.run(delays: delays.dropFirst(), step: next, probe: probe, refresh: refresh)
            }
        }
    }

    static func probe(_ step: Step, focus: (Bool) -> Result<pid_t?, LayoutTrace.FocusFailure>,
                      supportsEnhanced: () -> Bool, request: (String) -> Bool, pid: pid_t) -> Outcome {
        if step == .manual {
            return .next(.enhanced(manualEnabled: request("AXManualAccessibility")))
        }
        for system in [false, true] {
            switch focus(system) {
            case .success(let owner): return owner == pid ? .refresh : .next(step)
            case .failure(.lookup(AXError.noValue.rawValue)): continue
            case .failure(.lookup(AXError.cannotComplete.rawValue)): return .next(step)
            case .failure: return .stop
            }
        }
        if case .enhanced(let manualEnabled) = step {
            let enhanced = supportsEnhanced() && request("AXEnhancedUserInterface")
            if !enhanced && !manualEnabled { return .stop }
        }
        return .next(.poll)
    }

    private static func request(_ name: String, on app: AXUIElement, allowed: () -> Bool) -> Bool {
        let attribute = name as CFString
        return requestFlag(read: {
            var raw: CFTypeRef?
            guard AXUIElementCopyAttributeValue(app, attribute, &raw) == .success else { return nil }
            return raw as? Bool
        }, writable: {
            var value: DarwinBoolean = false
            return AXUIElementIsAttributeSettable(app, attribute, &value) == .success && value.boolValue && allowed()
        }, enable: {
            _ = AXUIElementSetAttributeValue(app, attribute, kCFBooleanTrue)
        })
    }

    static func requestFlag(read: () -> Bool?, writable: () -> Bool, enable: () -> Void) -> Bool {
        guard let active = read() else { return false }
        if active { return true }
        guard writable() else { return false }
        enable()
        // Some hosts report AXError.notImplemented even though the flag changed.
        return read() == true
    }
}
