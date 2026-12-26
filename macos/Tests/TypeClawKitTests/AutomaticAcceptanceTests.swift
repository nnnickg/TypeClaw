import AppKit
import XCTest
@testable import TypeClawKit

final class AutomaticAcceptanceTests: XCTestCase {
    private enum Scenario {
        case normal, nextKey, lateKey, focus, concurrent, visible, stale
        case cancelBefore, queuedFocus, cancelAfter, queuedEdit, queuedKey, formatted
    }
    private let environment = ProcessInfo.processInfo.environment

    func testAppKit() throws { try runEditor(chrome: false) }
    func testChrome() throws { try runEditor(chrome: true) }

    func testChromeCancellation() throws {
        try runEditor(chrome: true, cancellation: true)
    }

    func testChromeNativeWrites() throws {
        try runEditor(chrome: true, native: true)
    }

    private func runEditor(chrome: Bool, cancellation: Bool = false, native: Bool = false) throws {
        let flag = native ? "TYPECLAW_TEST_NATIVE" : cancellation ? "TYPECLAW_TEST_AX_CANCEL" : "TYPECLAW_TEST_AUTOMATIC"
        guard environment[flag] == "1",
              let path = environment[chrome ? "TYPECLAW_TEST_CHROME" : "TYPECLAW_TEST_EDITOR"] else {
            throw XCTSkip("requires a disposable editor")
        }
        let host = Process()
        host.executableURL = URL(fileURLWithPath: chrome ? "/usr/bin/env" : path)
        if chrome {
            let fixture = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
                .deletingLastPathComponent().appendingPathComponent("Fixtures/ChromiumEditor.mjs")
            host.arguments = ["node", fixture.path]
        }
        if native { host.environment = environment.merging(["TYPECLAW_TEST_AX_CANCEL": "1"]) { _, new in new } }
        let input = Pipe(), output = Pipe()
        host.standardInput = input
        host.standardOutput = output
        try host.run()
        defer {
            input.fileHandleForWriting.closeFile()
            host.waitUntilExit()
            XCTAssertEqual(host.terminationStatus, 0)
        }
        func command(_ name: String) -> String {
            if !name.isEmpty { input.fileHandleForWriting.write(Data((name + "\n").utf8)) }
            return String(decoding: output.fileHandleForReading.availableData, as: UTF8.self)
                .trimmingCharacters(in: .newlines)
        }
        let ready = command("")
        if !chrome { XCTAssertEqual(ready, "ready") }
        let pid = chrome ? try XCTUnwrap(pid_t(ready)) : host.processIdentifier
        let app = try XCTUnwrap(NSRunningApplication(processIdentifier: pid))
        app.activate(options: [])
        if native {
            try checkNativeWrites(app, command)
            return
        }
        var scenarios: [Scenario] = [.normal, .nextKey, .lateKey, .focus, .concurrent, .visible]
        if environment["TYPECLAW_TEST_STALE_RANGE"] == "1" { scenarios.append(.stale) }
        if environment["TYPECLAW_TEST_FOCUS"] == "1" {
            scenarios = [.normal, .focus, .focus, .focus, .focus, .focus]
        }
        if cancellation {
            scenarios = [.normal, .cancelBefore, .queuedFocus, .cancelAfter, .queuedEdit, .queuedKey]
        } else {
            scenarios.append(.formatted)
        }
        for kind in chrome ? ["textarea", "contenteditable"] : ["AppKit"] {
            for manual in [false, true] {
                for scenario in scenarios {
                    if chrome { XCTAssertEqual(command(kind), "ghsdbn,ghsdbn,a,6,6") }
                    try exercise(kind, scenario, app, command, manual: manual)
                }
            }
        }
    }

    private func exercise(_ kind: String, _ scenario: Scenario, _ app: NSRunningApplication,
                          _ command: @escaping (String) -> String, manual: Bool) throws {
        let engine = try TypeClawEngine()
        engine.clearSources()
        let sources = KeyboardSource.available(includeDisabled: true)
        for (i, name) in ["ABC", "Ukrainian"].enumerated() {
            let source = try XCTUnwrap(sources.first { KeyboardSource.id($0) == "com.apple.keylayout." + name })
            engine.addSource(id: UInt64(i + 1), map: try XCTUnwrap(KeyboardSource.map(source)))
        }
        XCTAssertEqual(engine.bindSource(context: 1, active: 1), 2)
        let kind = kind + (manual ? " Option" : " Space")
        let formatted = scenario == .formatted
        let typed = command(manual ? "word" : "typed")
        let space = manual ? "" : typed.hasPrefix("ghsdbn\u{a0}") ? "\u{a0}" : " "
        let original = "ghsdbn" + space, replacement = "привіт" + space
        let n = original.utf16.count
        let start = "\(original),\(original),a,\(n),\(n)"
        XCTAssertEqual(typed, start)
        if formatted { _ = command(manual ? "formatted" : "formatted-space") }
        for key: UInt8 in [6, 7, 18, 3, 1, 13] { _ = try engine.observe(physicalKey: key) }
        if manual { engine.armManual() }
        let position = n + (formatted ? 5 : 0)
        func normalized(_ text: String) -> String { text.replacingOccurrences(of: "\u{a0}", with: " ") }
        let source = normalized(formatted ? "left " + original + " right" : original)
        let pid = app.processIdentifier
        var captured: EditorSample?
        let deadline = Date(timeIntervalSinceNow: 2)
        repeat {
            if app.isActive, let field = EditorCaret.focused(pid: pid),
               let sample = EditorCaret.capturePrefix(field, pid: pid, radius: 129), sample.position == position,
               normalized(String(decoding: sample.units, as: UTF16.self)) == source {
                captured = sample
                break
            }
            RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.02))
        } while Date() < deadline
        let sample = try XCTUnwrap(captured, "\(kind) \(scenario) \(command("read"))")
        let action = try manual ? engine.forceSwitchLayout() : engine.observeSpace()
        XCTAssertEqual(action, .switchFutureLayout(.secondary))
        let check = engine.prepareEdit(sample.units, caret: sample.caret)
        XCTAssertEqual(check.ready, 1)
        let plan = try XCTUnwrap(engine.pendingReplacement())
        let expected = try XCTUnwrap(plan.inverseText)
        let caret = try XCTUnwrap(EditorCaret(sample, expecting: expected, trailing: check.trailing))
        XCTAssertEqual(caret.supportsRangeWrite, true)
        let replacer = TypeClawTextReplacer(poster: LiveEditorTests.NoGlobalInput()) { delay, work in
            DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(delay), execute: work)
        }
        var checks = 0
        var submitted = false, done = false, posted = false, changed = ""
        let started = ProcessInfo.processInfo.systemUptime
        if [.cancelBefore, .queuedFocus, .cancelAfter, .queuedEdit, .queuedKey].contains(scenario) {
            checkCancellation(kind, scenario, command, engine, caret, plan.text, replacer, original)
            return
        }
        replacer.replaceLastToken(reason: manual ? "manual" : "auto", caret: caret, with: plan.text, isCurrent: {
            // S must stay after the last AX read, even when another revision
            // check is added before the read.
            if submitted { checks += 1 }
            if checks == (scenario == .stale ? 2 : 1) && changed.isEmpty && scenario != .normal && !formatted {
                XCTAssertEqual(command("read"), start)
                changed = command(scenario == .focus ? "other" : scenario == .stale ? "rewrite" : "g")
                let ms = (ProcessInfo.processInfo.systemUptime - started) * 1000
                print(kind, scenario, "after validation", changed.debugDescription, "ms", ms)
                if scenario == .nextKey || scenario == .lateKey { XCTAssertLessThan(ms, 150) }
            }
            return scenario != .nextKey || changed.isEmpty
        }, isStillValid: {
            guard app.isActive, let field = EditorCaret.focused(pid: pid) else { return false }
            return CFEqual(field, sample.element)
        }, authorizeWrite: {
            submitted = engine.submitPendingReplacement()
            if scenario == .concurrent || scenario == .visible {
                changed = command("rewrite")
                if scenario == .visible {
                    let limit = Date(timeIntervalSinceNow: 1)
                    var values = [String]()
                    repeat {
                        if let live = EditorCaret.capture(sample.element, radius: 129) {
                            values.append(String(decoding: live.units, as: UTF16.self))
                            if values.last?.hasPrefix("planet") == true { break }
                        }
                        Thread.sleep(forTimeInterval: 0.005)
                    } while Date() < limit
                    print(kind, "AX control", values)
                    XCTAssertTrue(values.last?.hasPrefix("planet") == true)
                }
            }
            return submitted
        }, didAbandon: { done = true }, didPost: { done = true; posted = true })
        let end = Date(timeIntervalSinceNow: 0.6)
        while !done && Date() < end { RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.005)) }
        RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.2))
        let result = command("read")
        if environment["TYPECLAW_TEST_FOCUS"] == "1" {
            print("TRACE", kind, scenario, command("trace"))
        }
        print(kind, scenario, "final", result.debugDescription, "posted", posted)
        XCTAssertTrue(submitted && done, kind)
        switch scenario {
        case .formatted:
            let corrected = normalized("left " + replacement + " right")
            XCTAssertTrue(posted)
            XCTAssertEqual(normalized(String(result.prefix { $0 != "," })), corrected)
            let styled = kind.hasPrefix("contenteditable")
                ? normalized("<b>left </b>" + replacement + "<i> right</i>") : corrected
            XCTAssertEqual(normalized(command("styles")), styled)
        case .cancelBefore, .queuedFocus, .cancelAfter, .queuedEdit, .queuedKey:
            XCTFail("expected cancellation barrier")
        case .normal:
            XCTAssertTrue(posted)
            XCTAssertEqual(result, "\(replacement),\(original),a,\(n),\(n)")
            guard !manual else { return }
            let undo = command("undo")
            print(kind, "Undo", undo.debugDescription)
            XCTAssertTrue(undo.hasPrefix("\(original),\(original),a,"), "\(kind) normal Undo \(undo)")
        case .nextKey, .lateKey:
            XCTAssertEqual(changed, "ghsdbn\(manual ? "" : " ")g,\(original),a,\(n+1),\(n+1)")
            let corrected = "привіт\(manual ? "" : " ")g,\(original),a,\(n+1),\(n+1)"
            let preserved = "\(replacement)g,\(original),a,\(n+1),\(n+1)"
            XCTAssertTrue([changed, corrected, preserved].contains(result), result)
            if scenario == .nextKey { XCTAssertFalse(posted) }
        case .focus:
            XCTAssertEqual(changed, "\(original),\(original),b,\(n),\(n)")
            XCTAssertEqual(result, changed, "\(kind) focus")
            XCTAssertFalse(posted)
        case .concurrent, .visible, .stale:
            XCTAssertEqual(changed, "planet\(space),\(original),a,\(n),\(n)")
            if result.hasPrefix("привіт") {
                let undo = command("undo")
                print(kind, scenario, "Undo", undo.debugDescription)
                XCTAssertTrue(undo.hasPrefix("planet\(space),\(original),a,"), "\(kind) \(scenario) Undo \(undo)")
            }
            XCTAssertEqual(result, changed, "\(kind) \(scenario)")
        }
    }

    private func checkCancellation(_ kind: String, _ scenario: Scenario, _ command: @escaping (String) -> String,
                                   _ engine: TypeClawEngine, _ caret: EditorCaret, _ text: String,
                                   _ replacer: TypeClawTextReplacer, _ original: String) {
        let n = original.utf16.count
        let start = "\(original),\(original),a,\(n),\(n)"
        let moved = "\(original),\(original),b,\(n),\(n)"
        let after: String
        let pause: String
        switch scenario {
        case .queuedEdit:
            pause = "pause-rewrite"
            after = "planet" + start.dropFirst(6)
        case .queuedKey:
            pause = "pause-key"
            after = "ghsdbn\(n == 7 ? " " : "")g,\(original),a,\(n+1),\(n+1)"
        default:
            pause = "pause"
            after = moved
        }
        var submitted = false, accepted = false, cancelled = false
        var posted = false, abandoned = false
        func moveAndResume() {
            let states = command("paused-other")
            XCTAssertTrue(states.hasPrefix(start + "|[] -> " + after + "|"), states)
            if scenario == .cancelAfter {
                replacer.cancelPending(reason: "focus")
                cancelled = true
            }
            print("BARRIER", kind, scenario, "AX accepted", accepted, states, "cancelled", cancelled)
            XCTAssertEqual(command("resume"), "resumed")
        }
        replacer.replaceLastToken(reason: n == 6 ? "manual" : "auto", caret: caret, with: text, isCurrent: { true }, isStillValid: {
            // The next validity callback after authorization is reached only
            // when writeRange returned true, before the first readback.
            if submitted {
                accepted = true
                moveAndResume()
                return false
            }
            return true
        }, authorizeWrite: {
            submitted = engine.submitPendingReplacement()
            guard submitted else { return false }
            XCTAssertEqual(command(pause), start)
            if scenario == .cancelBefore {
                replacer.cancelPending(reason: "focus")
                cancelled = true
            }
            return submitted
        }, didAbandon: { abandoned = true }, didPost: { posted = true })
        if submitted && !accepted { moveAndResume() }
        XCTAssertTrue(submitted)
        XCTAssertEqual(accepted, scenario != .cancelBefore)
        XCTAssertEqual(cancelled, scenario == .cancelBefore || scenario == .cancelAfter)
        XCTAssertEqual(abandoned, !cancelled)
        RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.25))
        let result = command("read"), trace = command("trace")
        print("CANCEL", kind, scenario, result.debugDescription, trace, "posted", posted)
        XCTAssertFalse(posted)
        XCTAssertFalse(trace.contains("input/B/"))
        if scenario == .queuedKey {
            let corrected = "привіт" + after.dropFirst(6)
            let actual = result.replacingOccurrences(of: "\u{a0}g,", with: " g,")
            XCTAssertTrue([after, corrected].contains(actual), result)
        } else {
            XCTAssertEqual(result, after, "\(kind) \(scenario) \(trace)")
        }
    }
}
