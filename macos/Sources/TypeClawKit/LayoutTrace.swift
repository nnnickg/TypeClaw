import ApplicationServices
import Foundation

/// Main-thread, opt-in diagnostics. Emit state transitions, never an event stream.
/// No field identifiers, text, input source names or physical keys enter this API.
public final class LayoutTrace {
    public enum Path: String { case automatic, manual, context }

    public enum FocusFailure: Error, Equatable {
        case missingContext, frontmostChanged, invalidPID, untrusted, secureInput
        case lookup(Int32), invalidElement, subrole(Int32), secureField
        case wrongOwner, focusChanged, notEditor, disabledEditor, notFocused, noEditableRange, policyPending

        fileprivate var code: String {
            switch self {
            case .missingContext: return "missing_context"
            case .frontmostChanged: return "frontmost_changed"
            case .invalidPID: return "invalid_pid"
            case .untrusted: return "untrusted"
            case .secureInput: return "secure_input"
            case .lookup(let status): return "lookup_failed ax_status=\(status)"
            case .invalidElement: return "invalid_element"
            case .subrole(let status): return "subrole_failed ax_status=\(status)"
            case .secureField: return "secure_field"
            case .wrongOwner: return "owner_mismatch"
            case .focusChanged: return "focus_changed"
            case .notEditor: return "not_text_editor"
            case .disabledEditor: return "disabled_editor"
            case .notFocused: return "not_focused"
            case .noEditableRange: return "no_editable_range"
            case .policyPending: return "field_policy_pending"
            }
        }
    }

    public enum Binding: String {
        case ready, unchanged
        case unavailable = "current_unavailable"
        case unknown = "unknown_source"
        case missingMap = "missing_map"
        case noPair = "no_safe_pair"

        public static func outcome(hasCurrent: Bool, active: UInt64, mapped: Bool, target: UInt64) -> Self {
            guard hasCurrent else { return .unavailable }
            guard active != 0 else { return .unknown }
            guard mapped else { return .missingMap }
            return target == 0 ? .noPair : .ready
        }
    }

    public enum State: Equatable {
        case policy, refreshing, secureInput, cached, focusFailed(FocusFailure), focused(Binding)

        fileprivate var fields: String {
            switch self {
            case .policy: return "policy=disabled ax=skipped bind=skipped"
            case .refreshing: return "policy=context_pending ax=skipped bind=skipped"
            case .secureInput: return "policy=secure_input ax=skipped bind=skipped"
            case .cached: return "ax=cached bind=cached"
            case .focusFailed(let reason): return "ax=\(reason.code) bind=skipped"
            case .focused(let binding): return "ax=ready bind=\(binding.rawValue)"
            }
        }
    }

    private var query: (pid_t?, String?, pid_t?)?
    private var comparison: (Int32, pid_t?, FocusFailure?)?

    public func beginLookup(frontmost: pid_t?, bundle: String?, queryPID: pid_t?) {
        if let query, query == (frontmost, bundle, queryPID) { return }
        query = (frontmost, bundle, queryPID)
        comparison = nil
        emit("frontmost_pid=\(frontmost ?? 0) frontmost_bundle=\(bundle ?? "unknown") query_pid=\(queryPID ?? 0)")
    }

    public func compareSystem(appStatus: Int32, owner: pid_t?, failure: FocusFailure?) {
        if let comparison, comparison == (appStatus, owner, failure) { return }
        comparison = (appStatus, owner, failure)
        let reason = appStatus == AXError.noValue.rawValue ? "no_value" : "cannot_complete"
        let code = failure?.code ?? "verified"
        emit("app_ax=\(reason) app_status=\(appStatus) system_pid=\(owner ?? 0) system_ax=\(code)")
    }

    private var last: [Path: State] = [:]
    private var entered: Set<Path> = []
    private let emit: (String) -> Void

    public init(emit: @escaping (String) -> Void) {
        self.emit = emit
    }

    public func reset() {
        query = nil
        comparison = nil
        last.removeAll(keepingCapacity: true)
        entered.removeAll(keepingCapacity: true)
    }

    public func record(_ path: Path, _ state: State) {
        guard last[path] != state else { return }
        last[path] = state
        entered.remove(path)
        emit("path=\(path.rawValue) \(state.fields)")
    }

    public func engineEntry(_ path: Path) {
        guard path != .context, entered.insert(path).inserted else { return }
        let call = path == .manual ? "forceSwitchLayout" : "observe"
        emit("path=\(path.rawValue) ffi=\(call)")
    }
}
