import AppKit
import XCTest
@testable import TypeClawKit

extension AutomaticAcceptanceTests {
    private enum Writer: String, CaseIterable {
        case range, value, selected, markers, criteria
    }

    private enum Timing: String { case stay, move, appendThenMove }

    // Each alternative runs only in the disposable fixture. A zero AX status
    // alone cannot establish either a successful correction or its recipient.
    func checkNativeWrites(_ app: NSRunningApplication, _ command: @escaping (String) -> String) throws {
        let sources = KeyboardSource.available(includeDisabled: true)
        let maps = try ["ABC", "Ukrainian"].map { name in
            let source = try XCTUnwrap(sources.first { KeyboardSource.id($0) == "com.apple.keylayout." + name })
            return try XCTUnwrap(KeyboardSource.map(source))
        }
        let markerExperiment = ProcessInfo.processInfo.environment["TYPECLAW_TEST_TEXT_OPERATION"] == "1"
        let writers = markerExperiment ? [.markers] : Writer.allCases
        for kind in ["textarea", "contenteditable"] {
            for manual in [false, true] {
                for writer in writers {
                    let timings: [Timing] = writer == .value ? [.stay, .move, .appendThenMove] : [.stay, .move]
                    for timing in timings {
                        try probe(app, command, maps, kind, manual, writer, timing)
                    }
                }
            }
        }
    }

    private func probe(_ app: NSRunningApplication, _ command: @escaping (String) -> String,
                       _ maps: [[UInt32]], _ kind: String, _ manual: Bool, _ writer: Writer, _ timing: Timing) throws {
        let move = timing != .stay
        let label = "\(kind) \(manual ? "Option" : "Space") \(writer.rawValue) \(timing.rawValue)"
        let engine = try TypeClawEngine()
        engine.clearSources()
        engine.addSource(id: 1, map: maps[0])
        engine.addSource(id: 2, map: maps[1])
        XCTAssertEqual(engine.bindSource(context: 1, active: 1), 2)
        XCTAssertEqual(command(kind), "ghsdbn,ghsdbn,a,6,6")
        let typed = command(manual ? "word" : "typed")
        let delimiter = manual ? "" : typed.hasPrefix("ghsdbn\u{a0}") ? "\u{a0}" : " "
        let original = "ghsdbn" + delimiter
        let appended = manual ? "ghsdbng" : "ghsdbn g"
        let end = original.utf16.count
        let start = "\(original),\(original),a,\(end),\(end)"
        let moved = "\(original),\(original),b,\(end),\(end)"
        XCTAssertEqual(typed, start)
        for key: UInt8 in [6, 7, 18, 3, 1, 13] { _ = try engine.observe(physicalKey: key) }
        if manual { engine.armManual() }
        let pid = app.processIdentifier
        if !app.isActive { app.activate(options: []) }
        let limit = Date(timeIntervalSinceNow: 2)
        var captured: EditorSample?
        repeat {
            if app.isActive, let field = EditorCaret.focused(pid: pid),
               let sample = EditorCaret.capturePrefix(field, pid: pid, radius: engine.sampleRadius),
               sample.position == end, sample.units == Array(original.utf16) {
                captured = sample
                break
            }
            RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.01))
        } while Date() < limit
        let sample = try XCTUnwrap(captured, "\(label) active=\(app.isActive) DOM=\(command("read"))")
        let field = sample.element
        var id: CFTypeRef?
        AXUIElementCopyAttributeValue(field, "AXDOMIdentifier" as CFString, &id)
        XCTAssertEqual(id as? String, "A")
        let action = try manual ? engine.forceSwitchLayout() : engine.observeSpace()
        XCTAssertEqual(action, .switchFutureLayout(.secondary))
        let check = engine.prepareEdit(sample.units, caret: sample.caret)
        XCTAssertEqual(check.ready, 1)
        let plan = try XCTUnwrap(engine.pendingReplacement())
        XCTAssertEqual(plan.inverseText, original)
        let text = plan.text
        XCTAssertEqual(text, "привіт" + delimiter)
        let caret = try XCTUnwrap(EditorCaret(sample, expecting: original, trailing: check.trailing))
        XCTAssertEqual(caret.supportsRangeWrite, true)
        var marker: CFTypeRef?
        if writer == .markers {
            XCTAssertEqual(AXUIElementCopyParameterizedAttributeValue(field, "AXTextMarkerRangeForUIElement" as CFString,
                                                                      field, &marker), .success)
            var content: CFTypeRef?
            XCTAssertEqual(AXUIElementCopyParameterizedAttributeValue(field, "AXStringForTextMarkerRange" as CFString,
                                                                      try XCTUnwrap(marker), &content), .success)
            XCTAssertEqual(content as? String, original)
        }
        if writer == .selected {
            var range = CFRange(location: 0, length: end)
            let value = try XCTUnwrap(AXValueCreate(.cfRange, &range))
            let selected = AXUIElementSetAttributeValue(field, kAXSelectedTextRangeAttribute as CFString, value)
            RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.08))
            XCTAssertEqual(selected, .success)
            XCTAssertEqual(command("read"), "\(original),\(original),a,0,\(end)")
        }
        let prior = command("read")
        if move { XCTAssertEqual(command(timing == .appendThenMove ? "pause-append" : "pause"), prior) }
        var result: CFTypeRef?
        let status: AXError
        switch writer {
        case .range:
            let accepted = caret.writeRange(text, validate: { app.isActive }, authorize: {
                engine.submitPendingReplacement()
            }, isCurrent: { true })
            status = accepted ? .success : .failure
        case .value, .selected:
            XCTAssertTrue(engine.submitPendingReplacement())
            let attribute = writer == .value ? kAXValueAttribute : kAXSelectedTextAttribute
            status = AXUIElementSetAttributeValue(field, attribute as CFString, text as CFString)
        case .markers, .criteria:
            XCTAssertTrue(engine.submitPendingReplacement())
            let args: [String: Any] = writer == .markers
                ? ["AXTextOperationType": "TextOperationReplacePreserveCase",
                   "AXTextOperationMarkerRanges": [try XCTUnwrap(marker)], "AXTextOperationReplacementString": text]
                : ["AXSelectTextActivity": "AXSelectTextActivityFindAndReplace",
                   "AXSelectTextSearchStrings": [original], "AXSelectTextReplacementString": text]
            let attribute = writer == .markers ? "AXTextOperation" : "AXSelectTextWithCriteria"
            status = AXUIElementCopyParameterizedAttributeValue(field, attribute as CFString, args as CFDictionary, &result)
        }
        if move {
            let states = command("paused-other")
            if timing == .appendThenMove {
                print("QUEUED", label, states)
                XCTAssertTrue(states.hasPrefix("\(appended),\(original),a,\(end + 1),\(end + 1)|"), states)
                XCTAssertTrue(states.contains(" -> \(appended),\(original),b,\(end),\(end)|"), states)
            } else {
                XCTAssertEqual(states, prior + "|[] -> " + moved + "|[\"focusin/B//B\"]", label)
            }
            XCTAssertEqual(command("resume"), "resumed")
        }
        RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.2))
        let final = command("read"), events = command("trace")
        print("NATIVE", label, "status", status.rawValue, "final", final.debugDescription, events)
        if timing == .appendThenMove {
            XCTAssertTrue(final.hasPrefix("\(appended),") || (!manual && final.hasPrefix("привіт g,"))
                || final.hasPrefix("\(text)g,"), "\(label) lost the queued character in A: \(final)")
            XCTAssertTrue(final.hasSuffix(",\(original),b,\(end),\(end)"))
        } else if move {
            XCTAssertTrue([moved, "\(text),\(original),b,\(end),\(end)"].contains(final), "\(label) \(final)")
            XCTAssertFalse(events.contains("input/B/"), label)
        } else {
            XCTAssertEqual(final, "\(text),\(original),a,\(end),\(end)", label)
        }
    }
}
