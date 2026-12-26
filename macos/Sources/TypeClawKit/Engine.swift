import Foundation
import TypeClawFFI

public enum TypeClawError: Error, CustomStringConvertible {
    case engineCreationFailed
    case engineCreationFailedFromConfig(String)
    case unknownObservationTag(UInt8)
    case unknownLayout(UInt8)

    public var description: String {
        switch self {
        case .engineCreationFailed:
            return "typeclaw_engine_new_embedded returned null"
        case let .engineCreationFailedFromConfig(source):
            return "TypeClaw engine constructor returned null for \(source)"
        case let .unknownObservationTag(tag):
            return "unknown observation tag: \(tag)"
        case let .unknownLayout(layout):
            return "unknown layout: \(layout)"
        }
    }
}

public enum TypeClawLayout: UInt8, Equatable {
    case english = 0
    case secondary = 1
}

public enum TypeClawObservationAction: Equatable {
    case none
    case switchFutureLayout(TypeClawLayout)
    case resetToken
}

public struct TypeClawReplacement: Equatable {
    public let deleteCount: Int
    public let text: String
    public let inverseText: String?

    public init(deleteCount: Int, text: String, inverseText: String? = nil) {
        self.deleteCount = deleteCount
        self.text = text
        self.inverseText = inverseText
    }
}

public final class TypeClawEngine {
    private let raw: OpaquePointer
    public let sourceDescription: String

    public init() throws {
        guard let engine = typeclaw_engine_new_embedded() else {
            throw TypeClawError.engineCreationFailed
        }
        raw = engine
        sourceDescription = "embedded"
    }

    public init(hostConfig: TypeClawHostConfig) throws {
        let sourceDescription = hostConfig.engineSourceDescription
        let engine = typeclaw_engine_new_from_host_config(hostConfig.raw)

        guard let engine else {
            let error = TypeClawHostConfig.lastErrorMessage() ?? "unknown error"
            throw TypeClawError.engineCreationFailedFromConfig("\(sourceDescription): \(error)")
        }
        raw = engine
        self.sourceDescription = sourceDescription
    }

    deinit {
        typeclaw_engine_free(raw)
    }

    public func clearSources() {
        typeclaw_sources_clear(raw)
    }

    public func addSource(id: UInt64, map: [UInt32]) {
        typeclaw_sources_add(raw, id, map, map.count)
    }

    public func bindSource(context: UInt64, active: UInt64, english: UInt64 = 0, secondary: UInt64 = 0) -> UInt64 {
        typeclaw_sources_bind(raw, context, active, english, secondary)
    }

    public var currentLayout: TypeClawLayout {
        get throws {
            let layout = typeclaw_engine_current_layout(raw)
            guard let decoded = TypeClawLayout(rawValue: layout) else {
                throw TypeClawError.unknownLayout(layout)
            }
            return decoded
        }
    }

    public var tokenLength: Int {
        Int(typeclaw_engine_token_len(raw))
    }

    public var activePrefix: [UInt16]? {
        let count = tokenLength
        guard count > 0 else { return nil }
        var units = [UInt16](repeating: 0, count: count)
        return typeclaw_engine_copy_active_prefix(raw, &units, count) == count ? units : nil
    }

    public var sampleRadius: Int { typeclaw_engine_sample_radius(raw) }
    public var pendingDeleteCount: Int { Int(typeclaw_engine_pending_replacement_delete_count(raw)) }
    public var queuedAutomatic: Bool { typeclaw_engine_queued_automatic(raw) != 0 }

    @discardableResult
    public func recoverPrefix(_ units: [UInt16], caret: Int, missed: Int) -> Bool {
        typeclaw_engine_recover_prefix(raw, units, units.count, caret, missed) != 0
    }

    public func correctionDelay(intervalUs: UInt64) -> Int {
        Int(typeclaw_engine_delay_ms(raw, intervalUs))
    }

    public func prepareEdit(_ sample: [UInt16], caret: Int, retry: Bool = false) -> TcEditCheck {
        typeclaw_engine_prepare_edit(raw, sample, sample.count, caret, retry ? 1 : 0)
    }

    public func deferSpace() -> Bool {
        typeclaw_engine_defer_space(raw) != 0
    }

    public func deferLetter(_ physical: UInt8, modifiers: UInt8) -> Bool {
        typeclaw_engine_defer_letter(raw, physical, modifiers) != 0
    }

    public func checkSource(_ source: UInt64, elapsedMs: UInt64) -> TcEditCheck {
        typeclaw_engine_check_source(raw, source, elapsedMs)
    }

    public func observeSpace() throws -> TypeClawObservationAction {
        try observe(event: TcEvent(tag: UInt8(TC_EVENT_SPACE), physical: 0, modifiers: 0, codepoint: 0))
    }

    public func confirmSource(_ source: UInt64) -> Bool {
        typeclaw_engine_confirm_source(raw, source) != 0
    }

    public func forgetToggle() {
        typeclaw_engine_forget_toggle(raw)
    }

    public func observeForwardDelete() throws {
        _ = try observe(event: TcEvent(tag: UInt8(TC_EVENT_DELETE), physical: 0, modifiers: 0, codepoint: 0))
    }

    public func observeArrow(left: Bool) throws {
        let tag = UInt8(left ? TC_EVENT_LEFT : TC_EVENT_RIGHT)
        _ = try observe(event: TcEvent(tag: tag, physical: 0, modifiers: 0, codepoint: 0))
    }

    public var editDestination: UInt64 { typeclaw_engine_edit_destination(raw) }

    public func takePendingReplacement() -> TypeClawReplacement? {
        let plan = pendingReplacement()
        _ = submitPendingReplacement()
        return plan
    }

    public func submitPendingReplacement() -> Bool {
        typeclaw_engine_take_pending_replacement_utf8(raw, nil, 0) != 0
    }

    public func pendingReplacement() -> TypeClawReplacement? {
        let deleteCount = pendingDeleteCount
        let length = Int(typeclaw_engine_pending_replacement_utf8_len(raw))
        let inverseText = copyPendingReplacementInverseText()
        guard deleteCount > 0, length > 0 else {
            return nil
        }

        var buffer = [CChar](repeating: 0, count: length + 1)
        let required = Int(typeclaw_engine_copy_pending_replacement_utf8(raw, &buffer, buffer.count))
        guard required == length else {
            return nil
        }
        return TypeClawReplacement(
            deleteCount: deleteCount,
            text: String(cString: buffer),
            inverseText: inverseText
        )
    }

    private func copyPendingReplacementInverseText() -> String? {
        let length = Int(typeclaw_engine_pending_replacement_inverse_utf8_len(raw))
        guard length > 0 else {
            return nil
        }

        var buffer = [CChar](repeating: 0, count: length + 1)
        let required = Int(
            typeclaw_engine_copy_pending_replacement_inverse_utf8(raw, &buffer, buffer.count)
        )
        guard required == length else {
            return nil
        }
        return String(cString: buffer)
    }

    public static func defaultConfig() -> TcEngineConfig {
        var config = TcEngineConfig()
        typeclaw_engine_default_config(&config)
        return config
    }

    public func interruptAutomatic() -> Bool {
        typeclaw_engine_interrupt_automatic(raw) != 0
    }

    public func armManual() {
        typeclaw_engine_arm_manual(raw)
    }

    public func resumeUncommittedToken() -> Bool {
        typeclaw_engine_resume_uncommitted_token(raw) != 0
    }

    public func resetToken() {
        typeclaw_engine_reset_token(raw)
    }

    public func resetLayout(_ layout: TypeClawLayout) {
        typeclaw_engine_reset_layout(raw, layout.rawValue)
    }

    public func setHostContext(flags: UInt32) {
        typeclaw_engine_set_host_context(raw, flags)
    }

    public func observe(physicalKey: UInt8, modifiers: UInt8 = 0) throws -> TypeClawObservationAction {
        try observe(event: typeclaw_ffi_letter_event(physicalKey, modifiers))
    }

    public func observeLiteral(_ scalar: UnicodeScalar) throws -> TypeClawObservationAction {
        try observe(event: typeclaw_ffi_literal_event(scalar.value))
    }

    public func observeBackspace() throws -> TypeClawObservationAction {
        try observe(event: typeclaw_ffi_backspace_event())
    }

    public func observeHostBypass(modifiers: UInt8) throws -> TypeClawObservationAction {
        try observe(event: typeclaw_ffi_host_bypass_event(modifiers | UInt8(TC_MOD_COMMAND)))
    }

    public func endToken() throws -> TypeClawObservationAction {
        try observe(event: typeclaw_ffi_end_token_event())
    }

    public func forceSwitchLayout() throws -> TypeClawObservationAction {
        try withFreshObservation {
            typeclaw_engine_force_switch_layout(raw, $0)
        }
    }

    private func observe(event: TcEvent) throws -> TypeClawObservationAction {
        try withFreshObservation {
            typeclaw_engine_observe(raw, event, $0)
        }
    }

    private func withFreshObservation(
        _ call: (UnsafeMutablePointer<TcObservation>) -> Void
    ) throws -> TypeClawObservationAction {
        var observation = typeclaw_ffi_empty_observation()
        call(&observation)
        return try Self.decode(observation: observation)
    }

    private static func decode(
        observation: TcObservation
    ) throws -> TypeClawObservationAction {
        switch observation.tag {
        case UInt8(TC_OBSERVATION_NONE):
            return .none
        case UInt8(TC_OBSERVATION_SWITCH_FUTURE_LAYOUT):
            return .switchFutureLayout(try decodeLayout(observation.layout))
        case UInt8(TC_OBSERVATION_RESET_TOKEN):
            return .resetToken
        default:
            throw TypeClawError.unknownObservationTag(observation.tag)
        }
    }

    private static func decodeLayout(_ value: UInt8) throws -> TypeClawLayout {
        guard let layout = TypeClawLayout(rawValue: value) else {
            throw TypeClawError.unknownLayout(value)
        }
        return layout
    }

}
