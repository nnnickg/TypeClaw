import AppKit
import ApplicationServices
import Carbon
import Foundation
import IOKit
import os
import ServiceManagement
import UserNotifications
#if SWIFT_PACKAGE
import TypeClawKit
#endif
import TypeClawFFI

private let logger = Logger(
    subsystem: "io.github.nnnickg.typeclaw.agent",
    category: "Agent"
)
private let layoutLogger = Logger(
    subsystem: "io.github.nnnickg.typeclaw.agent",
    category: "Layout"
)
private let slowProcessThresholdMs = 2.0
private let slowHostThresholdMs = 0.75
private let slowCallThresholdMs = 0.25
private let inputMonitoringProbeSeconds: TimeInterval = 30.0
private let tapTimeoutWindowSeconds: TimeInterval = 10.0
private let tapTimeoutBackoffSeconds: TimeInterval = 5.0
private let accessibilityRefreshDebounceSeconds: TimeInterval = 0.075
private let accessibilityContextMaxDepth = 6
private let accessibilityPolicyAttributes = [
    kAXRoleAttribute, kAXSubroleAttribute, kAXRoleDescriptionAttribute,
    kAXIdentifierAttribute, kAXDescriptionAttribute, kAXParentAttribute,
]

@inline(__always)
private func measured<T>(
    _ name: String,
    thresholdMs: Double,
    _ body: () throws -> T
) rethrows -> T {
    let started = ProcessInfo.processInfo.systemUptime
    defer {
        logPerformance(name: name, started: started, thresholdMs: thresholdMs)
    }
    return try body()
}

private enum TypeClawStartupError: Error, CustomStringConvertible {
    case eventTapCreationFailed
    case eventTapRunLoopSourceFailed
    case inputMonitoringPermissionDenied

    var description: String {
        switch self {
        case .eventTapCreationFailed:
            return "failed to create CGEvent tap; Accessibility/Input Monitoring permission is required"
        case .eventTapRunLoopSourceFailed:
            return "failed to create event tap run-loop source"
        case .inputMonitoringPermissionDenied:
            return "Input Monitoring permission is required. Enable TypeClaw in System Settings > Privacy & Security > Input Monitoring, then relaunch TypeClaw."
        }
    }
}

private func terminateForStartupFailure(_ error: Error) -> Never {
    let message = "TypeClaw startup failed: \(String(describing: error))"
    logger.error("\(message, privacy: .public)")
    FileHandle.standardError.write(Data("\(message)\n".utf8))

    NSApplication.shared.setActivationPolicy(.regular)
    NSApplication.shared.activate(ignoringOtherApps: true)
    let alert = NSAlert()
    alert.alertStyle = .critical
    alert.messageText = "TypeClaw Failed to Start"
    alert.informativeText = String(describing: error)
    alert.addButton(withTitle: "OK")
    alert.runModal()

    exit(1)
}

private let eventTapCallback: CGEventTapCallBack = { _, type, event, userInfo in
    guard event.getIntegerValueField(.eventSourceUserData) != TapInput.syntheticEventMarker else {
        return Unmanaged.passUnretained(event)
    }
    guard let userInfo else {
        return Unmanaged.passUnretained(event)
    }
    let agent = Unmanaged<TypeClawAgent>.fromOpaque(userInfo).takeUnretainedValue()
    autoreleasepool {
        if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
            agent.input.submit(nil, deliver: agent.handleEvent)
            DispatchQueue.main.async {
                if type == .tapDisabledByTimeout { agent.handleTapDisabledByTimeout() }
                else { agent.reenableEventTap(reason: "userInput") }
            }
            return
        }
        let keyboard = type == .keyDown || type == .flagsChanged
        let input = keyboard && IsSecureEventInputEnabled() ? nil : TapInput(
            type: type,
            keyCode: keyboard ? UInt16(truncatingIfNeeded: event.getIntegerValueField(.keyboardEventKeycode)) : 0,
            flags: event.flags
        )
        agent.input.submit(input, deliver: agent.handleEvent)
    }
    return Unmanaged.passUnretained(event)
}

private let accessibilityObserverCallback: AXObserverCallback = { observer, _, notification, userInfo in
    guard let userInfo else {
        return
    }
    let agent = Unmanaged<TypeClawAgent>.fromOpaque(userInfo).takeUnretainedValue()
    agent.handleAccessibilityNotification(observer, notification as String)
}

private let inputSourceChangedCallback: CFNotificationCallback = { _, observer, name, _, _ in
    guard let observer else {
        return
    }
    let agent = Unmanaged<TypeClawAgent>.fromOpaque(observer).takeUnretainedValue()
    let reload = name?.rawValue == kTISNotifyEnabledKeyboardInputSourcesChanged
    // The distributed notification may arrive on a non-main thread; engine and
    // source binding must stay on main.
    DispatchQueue.main.async {
        agent.handleInputSourceChangedNotification(reload: reload)
    }
}

private final class TypeClawAgent: NSObject {
    private let hostConfig: TypeClawHostConfig
    private let engine: TypeClawEngine
    private let sourceSwitcher: InputSourceSwitcher
    private let layoutTrace: LayoutTrace? = ProcessInfo.processInfo.environment["TYPECLAW_STAGE_LOG"]?.isEmpty == false
        ? LayoutTrace { message in layoutLogger.notice("\(message, privacy: .public)") }
        : nil
    private let textReplacer = TypeClawTextReplacer()
    private var eventTap: CFMachPort?
    fileprivate let input = InputDelivery()
    private var hostPolicyLogKey = ""
    private var cachedHostContextSnapshot: HostContextSnapshot?
    private var currentFrontmostApplication: NSRunningApplication?
    private var observesFieldChanges = false
    private var accessibilityObserver: AXObserver?
    private var accessibilityApplication: AXUIElement?
    private let accessibilityRegistration = AccessibilityRefresh(qos: .userInitiated)
    private let accessibilityRefresh = AccessibilityRefresh()
    private var refreshInFlightWhenObserverReady: UInt64?
    private let accessibilityActivation = AccessibilityActivation()
    private var accessibilityTrustLogged = false
    private var previousKeyArrival: UInt64?
    private var keyIntervalUs = UInt64.max
    private let armRead = AccessibilityRefresh(qos: .userInitiated)
    private var armed: EditorSample?
    private var releasedRevision: UInt64?
    private var optionTap = StandaloneOption()
    /// True while the engine has already flipped its inferred layout for a
    /// `switchFutureLayout` action but the OS input-source selection has not
    /// completed yet. Every path that drops that selection must re-sync the
    /// engine with the real input source or the two diverge silently.
    private var engineSwitchAwaitingSelection = false
    private var sourceRequest: InputSourceRequest?
    private var currentReplacementFocus: ReplacementFocus?
    private var policyElement: AXUIElement?
    private var inputSourceStateReady = false
    private var inputSourceObserverRegistered = false
    private let editorRead = AccessibilityRefresh(qos: .userInitiated)
    private var pendingSelection: ReplacementFocus?
    private var replacementGeneration: UInt64 = 0
    private var inputMonitoringProbeTimer: Timer?
    private var inputMonitoringAccessRevoked = false
    private var inputMonitoringRevocationNotified = false
    private var tapTimeouts: [TimeInterval] = []
    private var tapReenableWorkItem: DispatchWorkItem?

    init(hostConfig: TypeClawHostConfig, engine: TypeClawEngine) {
        self.hostConfig = hostConfig
        self.engine = engine
        sourceSwitcher = InputSourceSwitcher(config: hostConfig, engine: engine)
        super.init()

        logger.notice(
            "initialized agent source=\(engine.sourceDescription, privacy: .public) config=\(hostConfig.sourcePath == nil ? "defaults" : "loaded", privacy: .public) disabledBundles=\(hostConfig.disabledBundleIDCount, privacy: .public) autoDisabledBundles=\(hostConfig.autoDisabledBundleIDCount, privacy: .public) manualSwitch=option"
        )
    }

    func start() throws {
        configureLaunchAtLogin()
        promptForAccessibilityTrustIfNeeded()
        guard requestInputMonitoringAccessIfNeeded() else {
            throw TypeClawStartupError.inputMonitoringPermissionDenied
        }
        startInputMonitoringAccessProbe()
        currentFrontmostApplication = NSWorkspace.shared.frontmostApplication
        syncLayoutWithCurrentInputSource()
        registerInputSourceChangedObserver()
        let baseContext = installBaseHostContext(reason: "start")
        configureAccessibilityObserver(
            for: currentFrontmostApplication,
            basePolicy: baseContext.policy
        )
        requestAccessibilityRefresh(reason: "start", force: true)

        NSWorkspace.shared.notificationCenter.addObserver(
            self,
            selector: #selector(frontmostApplicationChanged(_:)),
            name: NSWorkspace.didActivateApplicationNotification,
            object: nil
        )

        let eventMask = (1 << CGEventType.keyDown.rawValue)
            | (1 << CGEventType.flagsChanged.rawValue)
            | (1 << CGEventType.leftMouseDown.rawValue)
            | (1 << CGEventType.rightMouseDown.rawValue)
            | (1 << CGEventType.otherMouseDown.rawValue)
        guard let tap = CGEvent.tapCreate(
            tap: .cgSessionEventTap,
            place: .tailAppendEventTap,
            options: .listenOnly,
            eventsOfInterest: CGEventMask(eventMask),
            callback: eventTapCallback,
            userInfo: Unmanaged.passUnretained(self).toOpaque()
        ) else {
            throw TypeClawStartupError.eventTapCreationFailed
        }

        eventTap = tap
        guard let source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, tap, 0) else {
            throw TypeClawStartupError.eventTapRunLoopSourceFailed
        }
        let listener = Thread {
            CFRunLoopAddSource(CFRunLoopGetCurrent(), source, .commonModes)
            CFRunLoopRun()
        }
        listener.name = "TypeClaw input"
        listener.qualityOfService = .userInteractive
        listener.start()
        CGEvent.tapEnable(tap: tap, enable: true)
        logger.notice("started event-tap observer")
    }

    private func configureLaunchAtLogin() {
        let bundleURL = Bundle.main.bundleURL.standardizedFileURL
        guard bundleURL.pathExtension == "app",
              isInstalledApplicationBundle(bundleURL)
        else {
            logger.debug("login item registration skipped bundle=\(bundleURL.path, privacy: .public)")
            return
        }

        let service = SMAppService.mainApp
        switch service.status {
        case .enabled:
            logger.debug("login item already enabled")
        case .requiresApproval:
            logger.notice("login item requires user approval in System Settings")
        case .notRegistered, .notFound:
            do {
                try service.register()
                logger.notice("login item registered bundle=\(bundleURL.path, privacy: .public)")
            } catch {
                logger.error("login item registration failed: \(String(describing: error), privacy: .public)")
            }
        @unknown default:
            logger.error("login item status unknown")
        }
    }

    private func isInstalledApplicationBundle(_ bundleURL: URL) -> Bool {
        let path = bundleURL.path
        return path.hasPrefix("/Applications/")
            || path.hasPrefix("\(NSHomeDirectory())/Applications/")
    }

    func handleEvent(_ event: TapInput?) {
        guard let event else {
            previousKeyArrival = nil
            optionTap = StandaloneOption()
            resetPendingManualSwitch()
            accessibilityRefresh.discardPrefix()
            cancelPendingReplacement(reason: "inputInterrupted")
            engine.resetToken()
            return
        }
        switch event.type {
        case .keyDown:
            guard !inputMonitoringAccessRevoked else {
                return
            }
            processKey(event)
        case .flagsChanged:
            guard !inputMonitoringAccessRevoked else {
                return
            }
            processFlagsChanged(event)
        case .leftMouseDown, .rightMouseDown, .otherMouseDown:
            // Start the policy read now so an immediate Option tap does not
            // spend the entire gesture inside the focus debounce interval.
            handlePotentialFocusChange(reason: "mouseDown", immediate: true)
        default:
            break
        }
    }

    fileprivate func handleTapDisabledByTimeout() {
        let now = ProcessInfo.processInfo.systemUptime
        tapTimeouts = tapTimeouts.filter { now - $0 <= tapTimeoutWindowSeconds }
        tapTimeouts.append(now)

        if tapTimeouts.count >= 2 {
            logger.error("event tap disabled by timeout repeatedly; backing off before re-enable")
            tapTimeouts.removeAll()
            reenableEventTap(reason: "timeoutBackoff", delay: tapTimeoutBackoffSeconds)
            return
        }

        reenableEventTap(reason: "timeout")
    }

    fileprivate func reenableEventTap(reason: String, delay: TimeInterval = 0) {
        guard let eventTap else {
            return
        }

        tapReenableWorkItem?.cancel()
        let workItem = DispatchWorkItem { [weak self] in
            guard let self else {
                return
            }
            guard !self.inputMonitoringAccessRevoked else {
                logger.debug("event tap re-enable skipped reason=\(reason, privacy: .public) inputMonitoringRevoked=true")
                return
            }
            CGEvent.tapEnable(tap: eventTap, enable: true)
            self.tapReenableWorkItem = nil
            logger.notice("re-enabled event tap reason=\(reason, privacy: .public)")
        }
        tapReenableWorkItem = workItem

        if delay > 0 {
            DispatchQueue.main.asyncAfter(deadline: .now() + delay, execute: workItem)
        } else {
            DispatchQueue.main.async(execute: workItem)
        }
    }

    @objc private func frontmostApplicationChanged(_ notification: Notification) {
        activate(NSWorkspace.shared.frontmostApplication
            ?? notification.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication)
    }

    private func activate(_ app: NSRunningApplication?) {
        input.invalidate()
        optionTap = StandaloneOption()
        resetPendingManualSwitch()
        resetCachedHostState()
        engine.resetToken()
        currentFrontmostApplication = app
        let baseContext = installBaseHostContext(reason: "appChanged")
        configureAccessibilityObserver(
            for: currentFrontmostApplication,
            basePolicy: baseContext.policy
        )
        requestAccessibilityRefresh(reason: "appChanged", force: true)
        logger.debug("frontmost application changed")
    }

    fileprivate func handleAccessibilityNotification(_ observer: AXObserver, _ notificationName: String) {
        guard let current = accessibilityObserver, observer === current else { return }
        // A provider may announce the current field again mid-word. Cancel
        // the edit unconditionally and revalidate only the unfinished prefix.
        let field = sourceSwitcher.field
        let drained = input.invalidate()
        let source = sourceSwitcher.active
        let prefix: [UInt16]?
        if notificationName == kAXFocusedUIElementChangedNotification, drained,
           inputSourceStateReady, !engineSwitchAwaitingSelection, !IsSecureEventInputEnabled(),
           sourceSwitcher.sourceUnchanged {
            prefix = engine.activePrefix
        } else {
            prefix = nil
        }
        invalidateHostContext(reason: notificationName)
        requestAccessibilityRefresh(reason: notificationName, force: true)
        if let field, let prefix {
            accessibilityRefresh.rememberPrefix(prefix, field: field, source: source)
        }
    }

    private func processKey(_ event: TapInput) {
        let processStarted = ProcessInfo.processInfo.systemUptime
        // Use tap arrival times when AX stalls the main queue.
        keyIntervalUs = previousKeyArrival.map { (event.receivedAt - $0) / 1000 } ?? .max
        previousKeyArrival = event.receivedAt
        defer {
            logPerformance(name: "processKey", started: processStarted, thresholdMs: slowProcessThresholdMs)
        }

        let keyCode = event.keyCode
        if let request = sourceRequest, request.generation == replacementGeneration,
           processStarted - request.started < 0.25, inputSourceStateReady,
           currentFrontmostApplication?.isActive == true,
           !IsSecureEventInputEnabled(), !shouldBypassHost(event.flags) {
            if Int(keyCode) == kVK_Space, !event.flags.contains(.maskShift), engine.deferSpace() {
                return
            }
            if let physical = TypeClawMacKeyCode.position(for: keyCode),
               engine.deferLetter(physical, modifiers: ffiModifiers(from: event.flags)) {
                return
            }
        }
        if sourceRequest != nil, !sourceSwitcher.sourceUnchanged { checkRequestedSource() }
        // Supersede only queued work. Rust consumes the next action against
        // the pending proposal before any range has been selected.
        if let pending = pendingSelection, engineSwitchAwaitingSelection,
           pending == currentReplacementFocus, inputSourceStateReady,
           sourceSwitcher.sourceUnchanged, engine.queuedAutomatic {
            engineSwitchAwaitingSelection = false
            cancelPendingInputSourceSelection(reason: "continuedTyping")
        }
        if sourceRequest == nil, engineSwitchAwaitingSelection, pendingSelection == nil {
            interruptAutomatic()
        }
        cancelPendingReplacement(reason: "keyDown", contextBoundary: false)
        resetPendingManualSwitch()

        let flags = event.flags
        let modifiers = ffiModifiers(from: flags)

        let hostContext = currentHostContext(engine: engine, reason: "keyDown")
        if hostContext.automaticProcessingDisabled || !syncLayoutWithCurrentInputSource(path: .automatic) {
            if !inputSourceStateReady, !hostContext.secureInput,
               accessibilityRefresh.isPending, !shouldBypassHost(flags),
               TypeClawMacKeyCode.physicalKeyIndex(for: keyCode) != nil {
                accessibilityRefresh.missedLetter(source: sourceSwitcher.current)
            } else {
                accessibilityRefresh.discardPrefix()
            }
            if hostContext.automaticProcessingDisabled { traceBlocked(.automatic, hostContext) }
            engine.resetToken()
            return
        }

        if shouldBypassHost(flags) {
            observeHostBypass(engine: engine, modifiers: modifiers)
            return
        }

        do {
            switch Int(keyCode) {
            case kVK_Return, kVK_Tab, kVK_Escape, kVK_Space:
                let action = try measured("ffi.endToken", thresholdMs: slowCallThresholdMs) {
                    if Int(keyCode) == kVK_Space && !flags.contains(.maskShift) {
                        return try engine.observeSpace()
                    }
                    return try engine.endToken()
                }
                applyObservation(action, engine: engine, source: "auto")
                if Int(keyCode) == kVK_Tab || Int(keyCode) == kVK_Escape {
                    handlePotentialFocusChange(reason: "focusKey")
                }
                return
            case kVK_ForwardDelete:
                try engine.observeForwardDelete()
                return
            case kVK_LeftArrow, kVK_RightArrow:
                if flags.contains(.maskShift) {
                    handlePotentialFocusChange(reason: "selection", immediate: true)
                } else {
                    try engine.observeArrow(left: Int(keyCode) == kVK_LeftArrow)
                }
                return
            case kVK_Delete:
                let action = try measured("ffi.observeBackspace", thresholdMs: slowCallThresholdMs) {
                    try engine.observeBackspace()
                }
                applyObservation(action, engine: engine, source: "auto")
                return
            default:
                break
            }

            if shouldBypassNonTextKey(keyCode: keyCode) {
                observeHostBypass(engine: engine, modifiers: modifiers)
                handlePotentialFocusChange(reason: "navigationKey", immediate: true)
                return
            }

            if let physical = TypeClawMacKeyCode.position(for: keyCode) {
                layoutTrace?.engineEntry(.automatic)
                let action = try measured("ffi.observe", thresholdMs: slowCallThresholdMs) {
                    try engine.observe(physicalKey: physical, modifiers: modifiers)
                }
                applyObservation(action, engine: engine, source: "auto")
                return
            }

            let action = try measured("ffi.endToken", thresholdMs: slowCallThresholdMs) {
                try engine.endToken()
            }
            applyObservation(action, engine: engine, source: "auto")
        } catch {
            engine.resetToken()
            logger.error("engine observe failed: \(String(describing: error), privacy: .public)")
        }
    }

    private func processFlagsChanged(_ event: TapInput) {
        let processStarted = ProcessInfo.processInfo.systemUptime
        defer {
            logPerformance(
                name: "processFlagsChanged",
                started: processStarted,
                thresholdMs: slowProcessThresholdMs
            )
        }

        // Shift and CapsLock alone never start a shortcut chord; cancelling on
        // them would drop an in-flight token replacement scheduled a few
        // events earlier (e.g. Shift pressed for the next capitalized word).
        accessibilityRefresh.modifierChanged(event)
        let option = optionTap.observe(event)
        if sourceRequest != nil, !sourceSwitcher.sourceUnchanged { checkRequestedSource() }
        if !event.shiftLike {
            if option == .pressed,
               let pending = pendingSelection, pending == currentReplacementFocus,
               inputSourceStateReady, sourceSwitcher.sourceUnchanged, engine.resumeUncommittedToken() {
                engineSwitchAwaitingSelection = false
                cancelPendingInputSourceSelection(reason: "manualArm")
            }
            cancelPendingReplacement(reason: "flagsChanged", contextBoundary: false)
        }

        guard option != .canceled else {
            engine.forgetToggle()
            resetPendingManualSwitch()
            return
        }
        guard syncLayoutWithCurrentInputSource(path: .manual) else { return }

        if option == .pressed {
            resetPendingManualSwitch()
            guard !cachedHostContext().manualSwitchDisabled, !IsSecureEventInputEnabled(),
                  let app = currentFrontmostApplication, let focus = currentReplacementFocus,
                  let field = sourceSwitcher.field, let policyElement, CFEqual(policyElement, field),
                  app.processIdentifier == focus.pid else { return }
            engine.armManual()
            let radius = engine.sampleRadius
            // Never wait for AX on Option-down. A quick release may arrive
            // first, but any intervening input cancels this gesture.
            armRead.request(after: 0) {
                Self.readEditor(app: app, field: field, policy: policyElement, recovering: true,
                                radius: radius, current: { true })
            } apply: { [weak self] read in
                guard let self else { return }
                if read.policyChanged {
                    self.handlePotentialFocusChange(reason: "manualFieldChanged", immediate: true)
                    return
                }
                guard let sample = read.sample, self.currentReplacementFocus == focus,
                      self.sourceSwitcher.unchanged(field), app.isActive,
                      ProcessInfo.processInfo.systemUptime - processStarted < 0.25 else {
                    self.resetPendingManualSwitch()
                    return
                }
                self.armed = sample
                if let revision = self.releasedRevision { self.finishManualSwitch(revision) }
            }
            return
        }

        guard let revision = input.revision else {
            resetPendingManualSwitch()
            engine.forgetToggle()
            return
        }
        if armRead.isPending {
            releasedRevision = revision
        } else {
            finishManualSwitch(revision)
        }
    }

    private func finishManualSwitch(_ revision: UInt64) {
        defer { resetPendingManualSwitch() }
        guard let armed, input.revision == revision, sourceSwitcher.unchanged(armed.element) else { return }
        let hostContext = currentHostContext(engine: engine, reason: "flagsChanged")
        guard !hostContext.manualSwitchDisabled else {
            traceBlocked(.manual, hostContext)
            return
        }

        do {
            layoutTrace?.engineEntry(.manual)
            let action = try measured("ffi.forceSwitchLayout", thresholdMs: slowCallThresholdMs) {
                try engine.forceSwitchLayout()
            }
            applyObservation(
                action,
                engine: engine,
                source: "manual"
            )
        } catch {
            engine.resetToken()
            logger.error("manual layout switch failed: \(String(describing: error), privacy: .public)")
        }
    }

    private func applyObservation(
        _ action: TypeClawObservationAction,
        engine: TypeClawEngine,
        source: String
    ) {
        let started = ProcessInfo.processInfo.systemUptime
        defer {
            logPerformance(
                name: "observation.apply.\(source)",
                started: started,
                thresholdMs: slowCallThresholdMs
            )
        }

        switch action {
        case .resetToken:
            return
        case .none where !engine.queuedAutomatic:
            return
        case .none, .switchFutureLayout:
            guard sourceRequest == nil, let focus = currentReplacementFocus else {
                engine.resetToken()
                return
            }
            engineSwitchAwaitingSelection = true
            scheduleInputSourceSelection(
                focus: focus,
                source: action == .none ? "probe" : source,
                replacementGeneration: replacementGeneration
            )
        }
    }

    private func scheduleInputSourceSelection(
        focus: ReplacementFocus,
        source: String,
        replacementGeneration capturedReplacementGeneration: UInt64,
        retry: (sample: EditorSample, delay: Int)? = nil
    ) {
        pendingSelection = focus
        // Keep the token pending until the worker returns. A letter arriving
        // during a slow read can still extend it without replaying any keys.
        guard let revision = input.revision else { return }
        guard let app = currentFrontmostApplication, app.processIdentifier == focus.pid,
              let field = sourceSwitcher.field, sourceSwitcher.canSelect() else {
            cancelPendingInputSourceSelection(reason: "bindingChanged")
            return
        }
        let delay = retry?.delay ?? engine.correctionDelay(intervalUs: keyIntervalUs)
        let radius = engine.sampleRadius
        // With no physical token, verify ownership, editability and the
        // policy element on the AX worker before reading any existing text.
        let existingWord = source == "manual" && engine.pendingDeleteCount == 0
        let recovering = accessibilityActivation.requiresVerifiedFocus || !observesFieldChanges || existingWord
        let policy = policyElement
        let arm = source == "manual" ? armed : nil
        let start = ProcessInfo.processInfo.systemUptime
        editorRead.request(after: Double(delay) / 1000) { [input] () -> EditorRead in
            Self.readEditor(app: app, field: field, policy: policy, recovering: recovering,
                            radius: radius, current: { input.revision == revision })
        } apply: { [weak self] read in
            guard let self, capturedReplacementGeneration == self.replacementGeneration,
                  self.engineSwitchAwaitingSelection else { return }
            if let (status, owner, failure) = read.fallback {
                self.recordFallback(status, owner, failure)
            }
            guard self.input.revision == revision else { return }
            self.pendingSelection = nil
            // A click can arrive before the provider publishes the new field.
            // Refresh policy for the next gesture. Never replay this one.
            if read.policyChanged {
                self.handlePotentialFocusChange(reason: "fieldPolicy", immediate: true)
                return
            }
            guard let sample = read.sample, self.currentReplacementFocus == focus,
                  !self.cachedHostContext().automaticProcessingDisabled,
                  app.isActive, !IsSecureEventInputEnabled(),
                  self.sourceSwitcher.unchanged(sample.element),
                  ProcessInfo.processInfo.systemUptime - start < 0.25,
                  arm.map({ sample.matches($0) }) ?? true,
                  retry.map({ sample.follows($0.sample) }) ?? true else {
                self.abandonPendingLayoutSwitch(reason: "replacementFocusInvalid")
                return
            }
            self.completeInputSourceSelection(focus: focus, source: source,
                replacementGeneration: capturedReplacementGeneration, revision: revision,
                sample: sample, retried: retry != nil)
        }
    }

    private static func readEditor(
        app: NSRunningApplication, field: AXUIElement, policy: AXUIElement?,
        recovering: Bool, radius: Int, current: () -> Bool
    ) -> EditorRead {
        var read = EditorRead()
        guard current(), app.isActive, !IsSecureEventInputEnabled() else { return read }
        let result = EditorCaret.focusResult(
            pid: app.processIdentifier, recovering: recovering, foreground: { app.isActive },
            policyMatches: { candidate in policy.map { CFEqual($0, candidate) } ?? false },
            report: { read.fallback = ($0, $1, $2) }
        )
        if case .failure(let failure) = result {
            read.policyChanged = failure == .policyPending || AccessibilityRefresh.canDiscover(after: failure)
        }
        guard case .success(let element) = result else { return read }
        guard CFEqual(field, element) else {
            read.policyChanged = true
            return read
        }
        guard app.isActive, current(), !IsSecureEventInputEnabled() else { return read }
        read.sample = EditorCaret.capture(element, radius: radius)
        return read
    }

    private struct EditorRead {
        var policyChanged = false
        var sample: EditorSample?
        var fallback: (Int32, pid_t?, LayoutTrace.FocusFailure?)?
    }

    private func completeInputSourceSelection(
        focus: ReplacementFocus, source: String,
        replacementGeneration capturedReplacementGeneration: UInt64, revision: UInt64,
        sample: EditorSample, retried: Bool
    ) {
        let check = engine.prepareEdit(sample.units, caret: sample.caret, retry: retried)
        if check.retry_ms > 0 {
            guard source != "manual" else {
                abandonPendingLayoutSwitch(reason: "manualCaretChanged")
                return
            }
            // A delayed caret is still pre-selection. Let the next key cancel
            // this read and extend the token just like the initial wait.
            scheduleInputSourceSelection(
                focus: focus, source: source, replacementGeneration: capturedReplacementGeneration,
                retry: (sample, Int(check.retry_ms))
            )
            return
        }
        guard check.ready != 0 else {
            if source == "probe" {
                engineSwitchAwaitingSelection = false
                return
            }
            abandonPendingLayoutSwitch(reason: "unverifiedWord")
            return
        }
        if engine.pendingDeleteCount == 0 {
            _ = engine.takePendingReplacement()
            guard EditorCaret(sample, expecting: "", trailing: 0) != nil,
                  replacementFocusIsStillValid(focus) else {
                abandonPendingLayoutSwitch(reason: "unverifiedEmpty")
                return
            }
            selectFutureLayout(revision: revision)
            return
        }
        guard let plan = engine.pendingReplacement(), let original = plan.inverseText,
              let caret = EditorCaret(sample, expecting: original, trailing: check.trailing) else {
            abandonPendingLayoutSwitch(reason: "caretMismatch")
            return
        }
        textReplacer.replaceLastToken(
            reason: source,
            caret: caret,
            with: plan.text,
            isCurrent: { [weak self] in
                guard let self, capturedReplacementGeneration == self.replacementGeneration,
                      !IsSecureEventInputEnabled() else { return false }
                return self.input.revision == revision
            },
            isStillValid: { [weak self] in
                guard let self else { return false }
                return capturedReplacementGeneration == self.replacementGeneration
                    && self.replacementFocusIsStillValid(focus)
            },
            authorizeWrite: { [weak self] in
                self?.engine.submitPendingReplacement() == true
            },
            didAbandon: { [weak self] in
                guard let self, capturedReplacementGeneration == self.replacementGeneration else { return }
                if self.input.revision != revision { self.interruptAutomatic() }
                self.abandonPendingLayoutSwitch(reason: "replacementValidationFailed")
            },
            didPost: { [weak self] in
                guard let self, capturedReplacementGeneration == self.replacementGeneration else { return }
                self.selectFutureLayout(revision: revision)
            }
        )
    }

    // A physical key may arrive during AX readback or between polls. No
    // old selection or layout request survives. The next edit needs fresh AX proof.
    private func interruptAutomatic() {
        guard engineSwitchAwaitingSelection, inputSourceStateReady,
              sourceSwitcher.sourceUnchanged, !IsSecureEventInputEnabled(),
              engine.interruptAutomatic() else { return }
        engineSwitchAwaitingSelection = false
    }

    private func selectFutureLayout(revision: UInt64) {
        let generation = replacementGeneration
        let started = ProcessInfo.processInfo.systemUptime
        let request = InputSourceRequest(revision: revision, started: started, generation: generation,
                                         original: sourceSwitcher.active, destination: engine.editDestination)
        guard sourceSwitcher.requestSelection(ifCurrent: {
            generation == replacementGeneration && !IsSecureEventInputEnabled() && input.revision == revision
        }) else {
            guard generation == replacementGeneration else { return }
            if input.revision != revision { interruptAutomatic() }
            abandonPendingLayoutSwitch(reason: "inputSourceSelectionFailed")
            return
        }
        sourceRequest = request
        checkRequestedSource()
    }

    // A key can arrive inside TISSelectInputSource. Observing an already
    // requested switch is safe. Any further edit needs a new input revision.
    private func checkRequestedSource() {
        guard let request = sourceRequest else { return }
        let now = ProcessInfo.processInfo.systemUptime
        let observed = sourceSwitcher.current
        let resolution = request.resolve(observed, now: now, generation: replacementGeneration)
        guard resolution != .reject, !IsSecureEventInputEnabled(), inputSourceStateReady,
              currentFrontmostApplication?.isActive == true else {
            sourceRequest = nil
            abandonPendingLayoutSwitch(reason: "sourceRequestExpired")
            return
        }
        if resolution == .wait {
            DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(2)) { [weak self] in
                guard let self, self.sourceRequest === request else { return }
                self.checkRequestedSource()
            }
            return
        }
        sourceRequest = nil
        // A cancelled edit can only update the binding. Never confirm it,
        // restore a selection or schedule another write on its behalf.
        if resolution == .confirm {
            guard engineSwitchAwaitingSelection,
                  engine.checkSource(observed, elapsedMs: UInt64((now - request.started) * 1000)).ready != 0 else {
                abandonPendingLayoutSwitch(reason: "inputSourceUnconfirmed")
                return
            }
        }
        guard let field = sourceSwitcher.field, sourceSwitcher.bind(field),
              sourceSwitcher.current == observed, sourceSwitcher.sourceUnchanged else {
            abandonPendingLayoutSwitch(reason: "inputSourceUnconfirmed")
            inputSourceStateReady = false
            return
        }
        engineSwitchAwaitingSelection = false
        guard resolution == .confirm else { return }
        if engine.pendingDeleteCount > 0, let focus = currentReplacementFocus {
            engineSwitchAwaitingSelection = true
            scheduleInputSourceSelection(focus: focus, source: "auto", replacementGeneration: replacementGeneration)
        } else if input.revision != request.revision {
            _ = engine.interruptAutomatic()
        }
    }

    private func replacementFocusIsStillValid(_ focus: ReplacementFocus) -> Bool {
        guard currentReplacementFocus == focus else {
            return false
        }
        guard !cachedHostContext().automaticProcessingDisabled,
              case .success(let element) = focusedEditor() else { return false }
        return sourceSwitcher.unchanged(element) && sourceSwitcher.canSelect()
    }

    private func observeHostBypass(engine: TypeClawEngine, modifiers: UInt8) {
        _ = try? measured("ffi.observeHostBypass", thresholdMs: slowCallThresholdMs) {
            try engine.observeHostBypass(modifiers: modifiers)
        }
    }

    private func traceBlocked(_ path: LayoutTrace.Path, _ context: HostContextSnapshot) {
        let state: LayoutTrace.State = context.secureInput ? .secureInput
            : (currentReplacementFocus == nil ? .refreshing : .policy)
        layoutTrace?.record(path, state)
    }

    private func focusedEditor() -> Result<AXUIElement, LayoutTrace.FocusFailure> {
        let app = NSWorkspace.shared.frontmostApplication
        layoutTrace?.beginLookup(frontmost: app?.processIdentifier, bundle: app?.bundleIdentifier,
                                 queryPID: currentReplacementFocus?.pid)
        guard let pid = currentReplacementFocus?.pid else { return .failure(.missingContext) }
        guard app?.processIdentifier == pid else {
            DispatchQueue.main.async { [weak self] in self?.reconcileApplication() }
            return .failure(.frontmostChanged)
        }
        return EditorCaret.focusResult(
            pid: pid, recovering: accessibilityActivation.requiresVerifiedFocus,
            foreground: { NSWorkspace.shared.frontmostApplication?.processIdentifier == pid },
            policyMatches: { [self] candidate in
                if let policyElement, CFEqual(policyElement, candidate) { return true }
                return false
            },
            report: recordFallback
        )
    }

    private func recordFallback(_ status: Int32, _ owner: pid_t?, _ failure: LayoutTrace.FocusFailure?) {
        accessibilityActivation.recordFallback(appStatus: status, failure: failure)
        layoutTrace?.compareSystem(appStatus: status, owner: owner, failure: failure)
    }

    private func bindingCurrent() -> Bool {
        InputSourceRequest.bindingCurrent(sourceRequest, unchanged: { sourceSwitcher.sourceUnchanged },
                                          reconcile: checkRequestedSource)
    }

    @discardableResult
    private func syncLayoutWithCurrentInputSource(
        verifyField: Bool = false, path: LayoutTrace.Path = .context
    ) -> Bool {
        // AX focus notifications invalidate this binding. Live field and range
        // validation still gates every selection, write and source change.
        if !verifyField, bindingCurrent(), inputSourceStateReady {
            layoutTrace?.record(path, .cached)
            return true
        }
        if path != .context {
            if !accessibilityRefresh.isPending {
                let previous = policyElement
                invalidateHostContext(reason: "fieldPolicy")
                requestAccessibilityRefresh(reason: "fieldPolicy", force: true)
                if let previous {
                    accessibilityRefresh.rememberPrefix([], field: previous, source: sourceSwitcher.current)
                }
            }
            return false
        }
        let focus: Result<AXUIElement, LayoutTrace.FocusFailure>
        if let policyElement {
            focus = focusedEditor().flatMap { element in
                CFEqual(element, policyElement) ? .success(element) : .failure(.policyPending)
            }
        } else {
            focus = .failure(.policyPending)
        }
        if inputSourceStateReady, case .success(let element) = focus, sourceSwitcher.unchanged(element) {
            layoutTrace?.record(path, .focused(.unchanged))
            return true
        }
        engineSwitchAwaitingSelection = false
        resetPendingManualSwitch()
        cancelPendingReplacement(reason: "contextChanged")
        engine.resetToken()
        switch focus {
        case .failure(let failure):
            inputSourceStateReady = false
            layoutTrace?.record(path, .focusFailed(failure))
        case .success(let element):
            inputSourceStateReady = sourceSwitcher.bind(element)
            layoutTrace?.record(path, .focused(sourceSwitcher.bindingOutcome))
        }
        return inputSourceStateReady
    }

    /// Called whenever a scheduled `switchFutureLayout` side effect is dropped
    /// before `selectFutureLayout` ran. The engine already flipped its inferred
    /// layout when it emitted the action, so force it back to the real OS
    /// input source; otherwise the engine keeps scoring against a layout the
    /// user is not typing in and never re-emits the switch.
    private func abandonPendingLayoutSwitch(reason: String) {
        guard engineSwitchAwaitingSelection else {
            return
        }
        engineSwitchAwaitingSelection = false
        logger.debug("abandoned pending layout switch reason=\(reason, privacy: .public)")
        // A rejected word doesn't invalidate the keyboard map. The next
        // gesture still needs fresh field, policy and range verification.
        engine.resetToken()
        inputSourceStateReady = bindingCurrent() && inputSourceStateReady && policyElement != nil
    }

    fileprivate func handleInputSourceChangedNotification(reload: Bool) {
        if reload || !bindingCurrent() {
            input.invalidate()
            optionTap = StandaloneOption()
        }
        accessibilityRefresh.discardPrefix()
        if reload { sourceSwitcher.reload() }
        syncLayoutWithCurrentInputSource()
    }

    private func handlePotentialFocusChange(reason: String, immediate: Bool = false) {
        resetPendingManualSwitch()
        engine.resetToken()
        cancelPendingReplacement(reason: reason)
        // Some editors expose a focused field without AX notifications.
        guard accessibilityApplication != nil else { return }
        invalidateHostContext(reason: reason)
        requestAccessibilityRefresh(reason: reason, force: immediate)
    }

    private func registerInputSourceChangedObserver() {
        guard !inputSourceObserverRegistered else {
            return
        }
        let center = CFNotificationCenterGetDistributedCenter()
        let observer = Unmanaged.passUnretained(self).toOpaque()
        CFNotificationCenterAddObserver(
            center,
            observer,
            inputSourceChangedCallback,
            kTISNotifySelectedKeyboardInputSourceChanged,
            nil,
            .deliverImmediately
        )
        CFNotificationCenterAddObserver(
            center, observer, inputSourceChangedCallback,
            kTISNotifyEnabledKeyboardInputSourcesChanged, nil, .deliverImmediately
        )
        inputSourceObserverRegistered = true
        logger.debug("subscribed to TIS selected keyboard input source notification")
    }

    private func unregisterInputSourceChangedObserver() {
        guard inputSourceObserverRegistered else {
            return
        }
        let center = CFNotificationCenterGetDistributedCenter()
        let observer = Unmanaged.passUnretained(self).toOpaque()
        CFNotificationCenterRemoveEveryObserver(center, observer)
        inputSourceObserverRegistered = false
    }

    deinit {
        inputMonitoringProbeTimer?.invalidate()
        tapReenableWorkItem?.cancel()
        unregisterInputSourceChangedObserver()
    }

    private struct HostContextSnapshot {
        let secureInput: Bool
        let automaticProcessingDisabled: Bool
        let manualSwitchDisabled: Bool

        static let unknown = HostContextSnapshot(
            secureInput: false,
            automaticProcessingDisabled: true,
            manualSwitchDisabled: true
        )
    }

    private struct ResolvedHostContext {
        let snapshot: HostContextSnapshot
        let engineFlags: UInt32
        let policy: TypeClawHostInputPolicy
        let facts: TypeClawHostSurfaceFacts
        let element: AXUIElement?
        let focusMissing: Bool
        let pid: pid_t
        let secureInput: Bool
    }

    private struct ReplacementFocus: Equatable {
        let pid: pid_t
        let bundleID: String?
        let focusedElementRole: String?
        let focusedElementSubrole: String?
        let focusedElementIdentifier: String?
        let focusedWindowTitle: String?

        init(_ resolved: ResolvedHostContext) {
            pid = resolved.pid
            bundleID = resolved.facts.bundleID
            focusedElementRole = resolved.facts.focusedElementRole
            focusedElementSubrole = resolved.facts.focusedElementSubrole
            focusedElementIdentifier = resolved.facts.focusedElementIdentifier
            focusedWindowTitle = resolved.facts.focusedWindowTitle
        }
    }

    private func cachedHostContext() -> HostContextSnapshot {
        if let cachedHostContextSnapshot {
            return cachedHostContextSnapshot
        }

        return .unknown
    }

    private func currentHostContext(engine: TypeClawEngine, reason: String) -> HostContextSnapshot {
        let secureInput = measured("secureInput.keyPath", thresholdMs: slowCallThresholdMs) {
            IsSecureEventInputEnabled()
        }
        if secureInput {
            engine.resetToken()
            return HostContextSnapshot(secureInput: true, automaticProcessingDisabled: true, manualSwitchDisabled: true)
        }

        if let cachedHostContextSnapshot,
           cachedHostContextSnapshot.secureInput
        {
            if accessibilityApplication != nil {
                invalidateHostContext(reason: "\(reason).secureInputCleared")
                requestAccessibilityRefresh(reason: "\(reason).secureInputCleared", force: true)
                return .unknown
            }
            invalidateHostContext(reason: "\(reason).secureInputCleared")
            // An app activated in secure input may never have had an observer.
            let generation = accessibilityRefresh.generation
            DispatchQueue.main.async { [weak self] in
                guard let self, generation == self.accessibilityRefresh.generation,
                      self.accessibilityApplication == nil,
                      let app = self.currentFrontmostApplication
                else { return }
                let base = self.installBaseHostContext(reason: "secureInputCleared")
                self.configureAccessibilityObserver(for: app, basePolicy: base.policy)
                self.requestAccessibilityRefresh(reason: "secureInputCleared", force: true)
            }
            return .unknown
        }

        return cachedHostContext()
    }

    @discardableResult
    private func installBaseHostContext(reason: String) -> ResolvedHostContext {
        let resolved = resolveHostContext(
            app: currentFrontmostApplication,
            hostConfig: hostConfig,
            accessibility: .empty,
            metricPrefix: "hostBaseFacts"
        )
        installHostContext(resolved, reason: reason)
        return resolved
    }

    private func requestAccessibilityRefresh(reason: String, force: Bool) {
        guard let app = currentFrontmostApplication, accessibilityApplication != nil else { return }
        let hostConfig = hostConfig
        let delay = force ? 0 : accessibilityRefreshDebounceSeconds
        accessibilityRefresh.request(after: delay) { [weak self] () -> ResolvedHostContext? in
            guard let self else { return nil }
            let secureInput = measured("secureInput", thresholdMs: slowCallThresholdMs) {
                IsSecureEventInputEnabled()
            }
            let accessibility: AccessibilitySnapshot = secureInput ? .empty : measured("accessibilitySnapshot.refresh", thresholdMs: slowHostThresholdMs) {
                self.accessibilitySnapshot(for: app)
            }
            return self.resolveHostContext(
                app: app,
                hostConfig: hostConfig,
                secureInput: secureInput,
                accessibility: accessibility,
                metricPrefix: "hostSurfaceFacts"
            )
        } apply: { [weak self] resolved in
            guard let self, let resolved,
                  app.processIdentifier == self.currentFrontmostApplication?.processIdentifier
            else { return }
            let generation = self.accessibilityRefresh.generation
            let observerBecameReady = self.refreshInFlightWhenObserverReady == generation
            self.refreshInFlightWhenObserverReady = nil
            self.installHostContext(resolved, reason: reason)
            if resolved.focusMissing { self.accessibilityActivation.resumeDiscoveryForMissingFocus() }
            if observerBecameReady, generation == self.accessibilityRefresh.generation, app.isActive,
               !self.inputSourceStateReady, !resolved.snapshot.automaticProcessingDisabled {
                self.requestAccessibilityRefresh(reason: "observerReady", force: true)
            }
        }
    }

    private func resolveHostContext(
        app: NSRunningApplication?,
        hostConfig: TypeClawHostConfig,
        accessibility: AccessibilitySnapshot,
        metricPrefix: String
    ) -> ResolvedHostContext {
        let secureInput = measured("secureInput", thresholdMs: slowCallThresholdMs) {
            IsSecureEventInputEnabled()
        }
        return resolveHostContext(
            app: app,
            hostConfig: hostConfig,
            secureInput: secureInput,
            accessibility: accessibility,
            metricPrefix: metricPrefix
        )
    }

    private func resolveHostContext(
        app: NSRunningApplication?,
        hostConfig: TypeClawHostConfig,
        secureInput: Bool,
        accessibility: AccessibilitySnapshot,
        metricPrefix: String
    ) -> ResolvedHostContext {
        let facts = measured("\(metricPrefix).refresh", thresholdMs: slowHostThresholdMs) {
            TypeClawHostSurfaceFacts(
                secureInput: secureInput,
                bundleID: app?.bundleIdentifier,
                applicationName: app?.localizedName,
                inputClientClass: nil,
                focusedElementRole: accessibility.focusedElementRole,
                focusedElementSubrole: accessibility.focusedElementSubrole,
                focusedElementRoleDescription: accessibility.focusedElementRoleDescription,
                focusedElementIdentifier: accessibility.focusedElementIdentifier,
                focusedElementDescription: accessibility.focusedElementDescription,
                focusedElementContext: accessibility.focusedElementContext,
                focusedWindowTitle: accessibility.focusedWindowTitle
            )
        }
        let policy = measured("hostPolicy.resolve", thresholdMs: slowCallThresholdMs) {
            hostConfig.resolveInputPolicy(facts: facts)
        }

        var flags: UInt32 = 0
        if policy.secureInput {
            flags |= typeclaw_ffi_context_secure_input()
        }
        if policy.automaticProcessingDisabled && policy.manualSwitchDisabled {
            flags |= typeclaw_ffi_context_automatic_processing_disabled()
        } else if policy.automaticProcessingDisabled {
            flags |= typeclaw_ffi_context_automatic_switching_disabled()
        }

        return ResolvedHostContext(
            snapshot: HostContextSnapshot(
                secureInput: policy.secureInput,
                automaticProcessingDisabled: policy.automaticProcessingDisabled && policy.manualSwitchDisabled,
                manualSwitchDisabled: policy.manualSwitchDisabled
            ),
            engineFlags: flags,
            policy: policy,
            facts: facts,
            element: accessibility.element,
            focusMissing: accessibility.focusMissing,
            pid: app?.processIdentifier ?? 0,
            secureInput: secureInput
        )
    }

    private func configureAccessibilityObserver(
        for app: NSRunningApplication?,
        basePolicy: TypeClawHostInputPolicy
    ) {
        teardownAccessibilityObserver()

        guard let app, shouldRefineWithAccessibility(basePolicy) else { return }
        guard AXIsProcessTrusted() else {
            if !accessibilityTrustLogged {
                logger.debug("accessibility not trusted; embedded terminal detection unavailable")
                accessibilityTrustLogged = true
            }
            return
        }

        // Publishing a focused element and supporting notifications are
        // independent capabilities. Do not gate discovery on the observer.
        accessibilityActivation.start(pid: app.processIdentifier, bundleURL: app.bundleURL,
                                      active: { app.isActive }) { [weak self] in
            guard let self, self.currentFrontmostApplication?.processIdentifier == app.processIdentifier,
                  !IsSecureEventInputEnabled(), !self.accessibilityRefresh.verifyingField else { return }
            self.requestAccessibilityRefresh(reason: "editorReady", force: true)
        }

        let appElement = AXUIElementCreateApplication(app.processIdentifier)
        accessibilityApplication = appElement
        registerFocusNotifications(app, element: appElement, names: [
            kAXFocusedUIElementChangedNotification,
            kAXFocusedWindowChangedNotification,
        ])
    }

    // AX registration can wait on a busy provider. Keep the main queue free
    // to observe input while the independent focus read discovers the field.
    private func registerFocusNotifications(
        _ app: NSRunningApplication, element: AXUIElement, names: [String],
        observer existing: AXObserver? = nil, attempt: Int = 0, delay: TimeInterval = 0
    ) {
        let refcon = Unmanaged.passUnretained(self).toOpaque()
        accessibilityRegistration.request(after: delay) { () -> (AXObserver, [AXError])? in
            guard app.isActive else { return nil }
            var observer = existing
            if observer == nil {
                let status = AXObserverCreate(app.processIdentifier, accessibilityObserverCallback, &observer)
                guard status == .success else {
                    logger.debug("AXObserverCreate failed status=\(status.rawValue, privacy: .public)")
                    return nil
                }
                _ = AXUIElementSetMessagingTimeout(element, 0.01)
            }
            guard let observer else { return nil }
            let statuses = names.map {
                AXObserverAddNotification(observer, element, $0 as CFString, refcon)
            }
            return (observer, statuses)
        } apply: { [weak self] result in
            guard let self, let (observer, statuses) = result,
                  self.accessibilityApplication === element, app.isActive else { return }

            var pending = [String]()
            var added = false
            for (name, status) in zip(names, statuses) {
                if status == .success || status == .notificationAlreadyRegistered {
                    added = true
                    if name == kAXFocusedUIElementChangedNotification { self.observesFieldChanges = true }
                } else {
                    if status == .cannotComplete { pending.append(name) }
                    logger.debug("AXObserverAddNotification failed status=\(status.rawValue, privacy: .public) notification=\(name, privacy: .public)")
                }
            }
            if added {
                if self.accessibilityObserver == nil {
                    CFRunLoopAddSource(CFRunLoopGetMain(), AXObserverGetRunLoopSource(observer), .commonModes)
                    self.accessibilityObserver = observer
                    logger.debug("AX observer attached attempt=\(attempt, privacy: .public)")
                }
                // Recheck the field after the subscription gap. Leave an
                // existing focus read and its captured prefix in flight.
                if self.accessibilityRefresh.isPending {
                    self.refreshInFlightWhenObserverReady = self.accessibilityRefresh.generation
                } else {
                    self.requestAccessibilityRefresh(reason: "observerReady", force: true)
                }
            }
            let delays: [TimeInterval] = [0.25, 0.5, 1]
            guard !pending.isEmpty, attempt < delays.count else { return }
            self.registerFocusNotifications(app, element: element, names: pending,
                                            observer: observer, attempt: attempt + 1, delay: delays[attempt])
        }
    }

    private func teardownAccessibilityObserver() {
        accessibilityRegistration.invalidate()
        accessibilityRefresh.invalidate()
        refreshInFlightWhenObserverReady = nil
        if let observer = accessibilityObserver {
            CFRunLoopRemoveSource(CFRunLoopGetMain(), AXObserverGetRunLoopSource(observer), .commonModes)
        }
        observesFieldChanges = false
        accessibilityActivation.stopProbing()
        accessibilityObserver = nil
        accessibilityApplication = nil
    }

    private func shouldRefineWithAccessibility(_ policy: TypeClawHostInputPolicy) -> Bool {
        !(policy.automaticProcessingDisabled && policy.manualSwitchDisabled)
    }

    private func installHostContext(_ resolved: ResolvedHostContext, reason: String) {
        measured("ffi.setHostContext", thresholdMs: slowCallThresholdMs) {
            engine.setHostContext(flags: resolved.engineFlags)
        }

        let logKey = [
            String(resolved.engineFlags),
            String(resolved.policy.flags),
            String(resolved.policy.reason),
            resolved.facts.bundleID ?? "",
            resolved.facts.focusedElementIdentifier ?? "",
            resolved.facts.focusedElementRole ?? "",
            resolved.facts.focusedElementContext ?? "",
        ].joined(separator: "|")

        if logKey != hostPolicyLogKey {
            logger.debug(
                "hostPolicy reason=\(resolved.policy.reasonDescription, privacy: .public) refresh=\(reason, privacy: .public) secure=\(resolved.policy.secureInput, privacy: .private) autoDisabled=\(resolved.policy.automaticProcessingDisabled, privacy: .private) manualDisabled=\(resolved.policy.manualSwitchDisabled, privacy: .private) terminal=\(resolved.policy.terminalSurface, privacy: .private) bundleID=\(resolved.facts.bundleID ?? "unknown", privacy: .private) axRole=\(resolved.facts.focusedElementRole ?? "unknown", privacy: .private) axSubrole=\(resolved.facts.focusedElementSubrole ?? "unknown", privacy: .private) axID=\(resolved.facts.focusedElementIdentifier ?? "unknown", privacy: .private) axContext=\(resolved.facts.focusedElementContext ?? "unknown", privacy: .private)"
            )
            hostPolicyLogKey = logKey
        }

        cachedHostContextSnapshot = resolved.snapshot
        policyElement = resolved.element
        currentReplacementFocus = ReplacementFocus(resolved)
        defer { accessibilityRefresh.discardPrefix() }
        // Bundle-level policy has no field. Wait for discovery before doing
        // a live focus read or binding the source pair to an editor.
        guard !resolved.snapshot.automaticProcessingDisabled, let field = resolved.element else {
            inputSourceStateReady = false
            return
        }
        guard syncLayoutWithCurrentInputSource(verifyField: true) else { return }
        accessibilityActivation.stopProbing()
        guard !resolved.policy.automaticProcessingDisabled,
              let prefix = accessibilityRefresh.takePrefix(source: sourceSwitcher.active, field: field),
              sourceSwitcher.unchanged(field),
              let sample = EditorCaret.capturePrefix(field, pid: resolved.pid, radius: engine.sampleRadius),
              case .success(let current) = focusedEditor(), CFEqual(current, field),
              sourceSwitcher.unchanged(field) else { return }
        if !prefix.recover(in: engine, units: sample.units, caret: sample.caret),
           prefix.awaitingLetter(units: sample.units, caret: sample.caret) {
            checkDelayedPrefix(prefix, after: sample, pid: resolved.pid)
        }
    }

    // The tap may have counted one letter before AX exposes it. Re-read
    // once off main. Only a future keystroke can propose an edit.
    private func checkDelayedPrefix(_ prefix: AccessibilityRefresh.Prefix, after prior: EditorSample, pid: pid_t) {
        guard let revision = input.revision, let app = currentFrontmostApplication,
              app.processIdentifier == pid else { return }
        let generation = accessibilityRefresh.generation
        let radius = engine.sampleRadius
        let field = prior.element
        editorRead.request(after: 0.020) { [input] () -> EditorSample? in
            guard input.revision == revision, app.isActive, !IsSecureEventInputEnabled() else { return nil }
            return EditorCaret.capturePrefix(field, pid: pid, radius: radius)
        } apply: { [weak self] sample in
            guard let self, let sample, sample.addsOneUnit(to: prior),
                  generation == self.accessibilityRefresh.generation, self.input.revision == revision,
                  self.inputSourceStateReady, self.sourceSwitcher.unchanged(field),
                  case .success(let current) = self.focusedEditor(), CFEqual(current, field),
                  self.sourceSwitcher.unchanged(field), self.input.revision == revision else { return }
            prefix.recover(in: self.engine, units: sample.units, caret: sample.caret)
        }
    }

    private func promptForAccessibilityTrustIfNeeded() {
        guard !AXIsProcessTrusted() else {
            return
        }

        let options = [
            kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: true
        ] as NSDictionary
        let trusted = AXIsProcessTrustedWithOptions(options)
        logger.notice("accessibility trust prompt requested trusted=\(trusted, privacy: .public)")
    }

    private func requestInputMonitoringAccessIfNeeded() -> Bool {
        switch IOHIDCheckAccess(kIOHIDRequestTypeListenEvent) {
        case kIOHIDAccessTypeGranted:
            return true
        case kIOHIDAccessTypeDenied:
            logger.notice("input monitoring access denied")
            return false
        case kIOHIDAccessTypeUnknown:
            let granted = IOHIDRequestAccess(kIOHIDRequestTypeListenEvent)
            logger.notice("input monitoring access requested granted=\(granted, privacy: .public)")
            return granted
        default:
            logger.error("input monitoring access status unknown")
            return false
        }
    }

    private func startInputMonitoringAccessProbe() {
        inputMonitoringProbeTimer?.invalidate()
        let timer = Timer.scheduledTimer(withTimeInterval: inputMonitoringProbeSeconds, repeats: true) { [weak self] _ in
            self?.probeInputMonitoringAccess()
        }
        timer.tolerance = inputMonitoringProbeSeconds / 3
        inputMonitoringProbeTimer = timer
    }

    private func probeInputMonitoringAccess() {
        switch IOHIDCheckAccess(kIOHIDRequestTypeListenEvent) {
        case kIOHIDAccessTypeGranted:
            if inputMonitoringAccessRevoked {
                inputMonitoringAccessRevoked = false
                inputMonitoringRevocationNotified = false
                reenableEventTap(reason: "inputMonitoringRestored")
                logger.notice("input monitoring access restored")
            } else if let eventTap, tapReenableWorkItem == nil, !CGEvent.tapIsEnabled(tap: eventTap) {
                reenableEventTap(reason: "monitoringProbe")
            }
            reconcileApplication()
        case kIOHIDAccessTypeDenied, kIOHIDAccessTypeUnknown:
            handleInputMonitoringAccessRevoked()
        default:
            logger.error("input monitoring access status unknown during runtime probe")
            handleInputMonitoringAccessRevoked()
        }
    }

    // Repair a missed activation off the event tap. Never revive a cancelled edit.
    private func reconcileApplication() {
        guard let app = NSWorkspace.shared.frontmostApplication else { return }
        if AccessibilityRefresh.needsActivation(
            frontmost: app.processIdentifier,
            observed: currentFrontmostApplication?.processIdentifier,
            hasContext: currentReplacementFocus != nil,
            refreshing: accessibilityRefresh.isPending
        ) {
            activate(app)
        }
    }

    private func handleInputMonitoringAccessRevoked() {
        input.invalidate()
        optionTap = StandaloneOption()
        resetPendingManualSwitch()
        if !inputMonitoringAccessRevoked {
            logger.error("input monitoring access revoked; event processing disabled")
            notifyInputMonitoringAccessRevoked()
        }
        inputMonitoringAccessRevoked = true
        engine.resetToken()
        cancelPendingReplacement(reason: "inputMonitoringRevoked")
        if let eventTap {
            CGEvent.tapEnable(tap: eventTap, enable: false)
        }
    }

    private func notifyInputMonitoringAccessRevoked() {
        guard !inputMonitoringRevocationNotified else {
            return
        }
        inputMonitoringRevocationNotified = true

        let content = UNMutableNotificationContent()
        content.title = "TypeClaw Input Monitoring Disabled"
        content.body = "Enable TypeClaw in System Settings > Privacy & Security > Input Monitoring, then restart TypeClaw if typing is not observed."
        let center = UNUserNotificationCenter.current()
        center.requestAuthorization(options: [.alert]) { granted, error in
            if let error {
                logger.error(
                    "notification authorization failed: \(String(describing: error), privacy: .public)"
                )
                return
            }
            guard granted else {
                logger.notice("notification authorization denied")
                return
            }
            center.add(
                UNNotificationRequest(
                    identifier: "typeclaw-input-monitoring-revoked",
                    content: content,
                    trigger: nil
                )
            ) { error in
                if let error {
                    logger.error(
                        "notification delivery failed: \(String(describing: error), privacy: .public)"
                    )
                }
            }
        }
        NSApplication.shared.requestUserAttention(.criticalRequest)
    }

    private struct AccessibilitySnapshot {
        let element: AXUIElement?
        let focusMissing: Bool
        let focusedElementRole: String?
        let focusedElementSubrole: String?
        let focusedElementRoleDescription: String?
        let focusedElementIdentifier: String?
        let focusedElementDescription: String?
        let focusedElementContext: String?
        let focusedWindowTitle: String?

        static let empty = AccessibilitySnapshot(
            element: nil,
            focusMissing: false,
            focusedElementRole: nil,
            focusedElementSubrole: nil,
            focusedElementRoleDescription: nil,
            focusedElementIdentifier: nil,
            focusedElementDescription: nil,
            focusedElementContext: nil,
            focusedWindowTitle: nil
        )
    }

    private func accessibilitySnapshot(for app: NSRunningApplication?) -> AccessibilitySnapshot {
        guard let app else {
            return .empty
        }

        let appElement = AXUIElementCreateApplication(app.processIdentifier)
        _ = AXUIElementSetMessagingTimeout(appElement, 0.01)
        var focusMissing = false
        let focusedElement = measured("AX.focusedElement", thresholdMs: slowCallThresholdMs) {
            EditorCaret.policyFocus(app: appElement, pid: app.processIdentifier) { focusMissing = true }
        }
        let focusedWindow = measured("AX.focusedWindow", thresholdMs: slowCallThresholdMs) {
            copyAXElement(appElement, attribute: kAXFocusedWindowAttribute as CFString)
        }
        if let focusedElement {
            _ = AXUIElementSetMessagingTimeout(focusedElement, 0.01)
        }
        if let focusedWindow {
            _ = AXUIElementSetMessagingTimeout(focusedWindow, 0.01)
        }

        let facts = focusedElement.map { element in
            measured("AX.elementFacts", thresholdMs: slowCallThresholdMs) { accessibilityPolicyFacts(element) }
        } ?? [:]
        return AccessibilitySnapshot(
            element: focusedElement,
            focusMissing: focusMissing,
            focusedElementRole: facts[kAXRoleAttribute] as? String,
            focusedElementSubrole: facts[kAXSubroleAttribute] as? String,
            focusedElementRoleDescription: facts[kAXRoleDescriptionAttribute] as? String,
            focusedElementIdentifier: facts[kAXIdentifierAttribute] as? String,
            focusedElementDescription: facts[kAXDescriptionAttribute] as? String,
            focusedElementContext: measured("AX.elementContext", thresholdMs: slowHostThresholdMs) {
                accessibilityContext(from: facts)
            },
            focusedWindowTitle: focusedWindow.flatMap { window in
                measured("AX.windowTitle", thresholdMs: slowCallThresholdMs) {
                    copyAXString(window, attribute: kAXTitleAttribute as CFString)
                }
            }
        )
    }

    private func accessibilityContext(from focusedFacts: [String: AnyObject]) -> String? {
        var context: [String] = []
        var facts = focusedFacts

        for _ in 0..<accessibilityContextMaxDepth {
            guard let parent = facts[kAXParentAttribute], CFGetTypeID(parent) == AXUIElementGetTypeID() else { break }
            let element = parent as! AXUIElement
            _ = AXUIElementSetMessagingTimeout(element, 0.01)
            facts = accessibilityPolicyFacts(element)
            for attribute in accessibilityPolicyAttributes.dropLast() {
                if let value = (facts[attribute] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
                   !value.isEmpty {
                    context.append(value)
                }
            }
        }

        guard !context.isEmpty else {
            return nil
        }
        return context.joined(separator: " ")
    }

    private func accessibilityPolicyFacts(_ element: AXUIElement) -> [String: AnyObject] {
        var raw: CFArray?
        let attributes = accessibilityPolicyAttributes
        if AXUIElementCopyMultipleAttributeValues(element, attributes as CFArray, [], &raw) == .success,
           let values = raw as? [AnyObject], values.count == attributes.count {
            return Dictionary(uniqueKeysWithValues: zip(attributes, values))
        }
        // Some providers reject the batch. Keep their individual policy facts.
        var facts: [String: AnyObject] = [:]
        for attribute in attributes.dropLast() {
            facts[attribute] = copyAXString(element, attribute: attribute as CFString) as NSString?
        }
        facts[kAXParentAttribute] = copyAXElement(element, attribute: kAXParentAttribute as CFString)
        return facts
    }

    private func copyAXElement(_ element: AXUIElement, attribute: CFString) -> AXUIElement? {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, attribute, &value) == .success,
              let value,
              CFGetTypeID(value) == AXUIElementGetTypeID()
        else {
            return nil
        }
        return (value as! AXUIElement)
    }

    private func copyAXString(_ element: AXUIElement, attribute: CFString) -> String? {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, attribute, &value) == .success,
              let value
        else {
            return nil
        }
        return value as? String
    }

    private func resetPendingManualSwitch() {
        if armRead.isPending { armRead.invalidate() }
        armed = nil
        releasedRevision = nil
    }

    private func resetCachedHostState() {
        layoutTrace?.reset()
        accessibilityActivation.reset()
        previousKeyArrival = nil
        keyIntervalUs = .max
        hostPolicyLogKey = ""
        cachedHostContextSnapshot = .unknown
        currentReplacementFocus = nil
        policyElement = nil
        inputSourceStateReady = false
        cancelPendingReplacement(reason: "hostStateReset")
        teardownAccessibilityObserver()
    }

    private func invalidateHostContext(reason: String) {
        layoutTrace?.reset()
        optionTap = StandaloneOption()
        resetPendingManualSwitch()
        cachedHostContextSnapshot = .unknown
        currentReplacementFocus = nil
        policyElement = nil
        inputSourceStateReady = false
        cancelPendingReplacement(reason: reason)
        measured("ffi.setHostContext.invalidate", thresholdMs: slowCallThresholdMs) {
            engine.setHostContext(flags: typeclaw_ffi_context_automatic_processing_disabled())
        }
        engine.resetToken()
        logger.debug("hostPolicy invalidated reason=\(reason, privacy: .public)")
    }

    private func cancelPendingReplacement(reason: String, contextBoundary: Bool = true) {
        // Give an uncommitted selection one chance to prove ownership before
        // expiring the generation used by its live validation closure.
        textReplacer.cancelPending(reason: reason)
        cancelPendingInputSourceSelection(reason: reason)
        replacementGeneration &+= 1
        // A key cancels edit authority. Only a context boundary also
        // drops the identity of a switch already sent to the OS.
        if contextBoundary {
            sourceRequest = nil
            engine.forgetToggle()
        }
        abandonPendingLayoutSwitch(reason: reason)
    }

    private func cancelPendingInputSourceSelection(reason: String) {
        guard pendingSelection != nil else {
            return
        }
        editorRead.invalidate()
        pendingSelection = nil
        logger.debug("pending input source selection cancelled reason=\(reason, privacy: .public)")
        abandonPendingLayoutSwitch(reason: reason)
    }

    private func shouldBypassHost(_ flags: CGEventFlags) -> Bool {
        let bypass: CGEventFlags = [.maskControl, .maskAlternate, .maskCommand]
        return !flags.intersection(bypass).isEmpty
    }

    private func shouldBypassNonTextKey(keyCode: UInt16) -> Bool {
        switch Int(keyCode) {
        case kVK_UpArrow,
             kVK_DownArrow,
             kVK_Home,
             kVK_End,
             kVK_PageUp,
             kVK_PageDown,
             kVK_Help,
             kVK_F1,
             kVK_F2,
             kVK_F3,
             kVK_F4,
             kVK_F5,
             kVK_F6,
             kVK_F7,
             kVK_F8,
             kVK_F9,
             kVK_F10,
             kVK_F11,
             kVK_F12,
             kVK_F13,
             kVK_F14,
             kVK_F15,
             kVK_F16,
             kVK_F17,
             kVK_F18,
             kVK_F19,
             kVK_F20:
            return true
        default:
            return false
        }
    }

    private func ffiModifiers(from flags: CGEventFlags) -> UInt8 {
        var modifiers: UInt8 = 0
        if flags.contains(.maskAlphaShift) { modifiers |= UInt8(TC_MOD_CAPS) }
        if flags.contains(.maskShift) { modifiers |= UInt8(TC_MOD_SHIFT) }
        if flags.contains(.maskControl) {
            modifiers |= UInt8(TC_MOD_CONTROL)
        }
        if flags.contains(.maskAlternate) {
            modifiers |= UInt8(TC_MOD_OPTION)
        }
        if flags.contains(.maskCommand) {
            modifiers |= UInt8(TC_MOD_COMMAND)
        }
        return modifiers
    }

}

private final class InputSourceSwitcher {
    private let config: TypeClawHostConfig
    private let engine: TypeClawEngine
    private var ids: [String: UInt64] = [:]
    private var sources: [UInt64: TISInputSource] = [:]
    private(set) var active: UInt64 = 0
    private var target: UInt64 = 0
    private var contexts: [(AXUIElement, UInt64)] = []
    private var nextContext: UInt64 = 0
    private(set) var field: AXUIElement?

    init(config: TypeClawHostConfig, engine: TypeClawEngine) {
        self.config = config
        self.engine = engine
        reload()
    }

    func reload() {
        engine.clearSources()
        sources.removeAll()
        active = 0
        target = 0
        let list = KeyboardSource.available().compactMap { source in
            KeyboardSource.id(source).map { ($0, source) }
        }.sorted { $0.0 < $1.0 }
        for (name, source) in list {
            guard let map = KeyboardSource.map(source) else { continue }
            let id = ids[name] ?? UInt64(ids.count + 1)
            ids[name] = id
            sources[id] = source
            engine.addSource(id: id, map: map)
        }
    }

    private var currentName: String? {
        guard let source = TISCopyCurrentKeyboardInputSource()?.takeRetainedValue() else { return nil }
        return KeyboardSource.id(source)
    }

    var current: UInt64 { currentName.flatMap { ids[$0] } ?? 0 }

    private var hadCurrentSource = false
    var bindingOutcome: LayoutTrace.Binding {
        .outcome(hasCurrent: hadCurrentSource, active: active, mapped: sources[active] != nil, target: target)
    }

    func bind(_ element: AXUIElement) -> Bool {
        let name = currentName
        hadCurrentSource = name != nil
        let id = name.flatMap { ids[$0] } ?? 0
        let previous = contexts.firstIndex { CFEqual($0.0, element) }
        let context: UInt64
        if let previous {
            context = contexts.remove(at: previous).1
        } else {
            nextContext &+= 1
            context = nextContext
            if contexts.count == 32 { contexts.removeFirst() }
        }
        contexts.append((element, context))
        field = element
        active = id
        target = engine.bindSource(context: context, active: active,
            english: ids[config.macOSEnglishInputSourceID ?? ""] ?? 0,
            secondary: ids[config.macOSSecondaryInputSourceID ?? ""] ?? 0)
        return target != 0
    }

    var sourceUnchanged: Bool { target != 0 && current == active }

    func unchanged(_ element: AXUIElement) -> Bool {
        guard let field else { return false }
        return CFEqual(field, element) && sourceUnchanged
    }

    func canSelect() -> Bool {
        guard active == current, let source = sources[target],
              let value = TISGetInputSourceProperty(source, kTISPropertyInputSourceIsEnabled) else { return false }
        return CFBooleanGetValue(Unmanaged<CFBoolean>.fromOpaque(value).takeUnretainedValue())
    }

    func requestSelection(ifCurrent: () -> Bool) -> Bool {
        let destination = engine.editDestination
        guard destination == active || destination == target,
              canSelect(), let source = sources[destination], ifCurrent() else { return false }
        return destination == active || TISSelectInputSource(source) == noErr
    }
}

NSApplication.shared.setActivationPolicy(.accessory)

do {
    let hostConfig = try TypeClawHostConfig.load()
    let engine = try TypeClawEngine(hostConfig: hostConfig)
    let agent = TypeClawAgent(hostConfig: hostConfig, engine: engine)
    try agent.start()
    NSApplication.shared.run()
    _ = agent
} catch {
    terminateForStartupFailure(error)
}
