import Carbon
import XCTest
@testable import TypeClawKit
import TypeClawFFI

final class KeyboardSourceTests: XCTestCase {
    func testDestinationPublishedDuringCancellationRebindsWithoutConfirming() {
        let request = InputSourceRequest(revision: 4, started: 1, generation: 7, original: 1, destination: 2)
        var bound: UInt64 = 1
        XCTAssertEqual(request.resolve(bound, now: 1.01, generation: 7), .wait)
        let observed: UInt64 = 2
        XCTAssertTrue(InputSourceRequest.bindingCurrent(request, unchanged: { bound == observed }) {
            XCTAssertEqual(request.resolve(observed, now: 1.02, generation: 8), .rebind)
            bound = observed
        })
        XCTAssertEqual(bound, observed)
        XCTAssertFalse(InputSourceRequest.bindingCurrent(nil, unchanged: { false }) { XCTFail() })
    }

    private func native(_ suffix: String) throws -> [UInt32] {
        let all = KeyboardSource.available(includeDisabled: true)
        guard let source = all.first(where: { KeyboardSource.id($0) == "com.apple.keylayout." + suffix }) else {
            throw XCTSkip("TIS does not provide \(suffix)")
        }
        return try XCTUnwrap(KeyboardSource.map(source))
    }

    private func preparedAutomaticEdit() throws -> TypeClawEngine {
        let engine = try TypeClawEngine()
        engine.clearSources()
        engine.addSource(id: 1, map: try native("ABC"))
        engine.addSource(id: 2, map: try native("Ukrainian"))
        XCTAssertEqual(engine.bindSource(context: 1, active: 1), 2)
        for key: UInt8 in [6, 7, 18, 3] { _ = try engine.observe(physicalKey: key) }
        XCTAssertEqual(engine.prepareEdit(Array("ghsd".utf16), caret: 4).ready, 1)
        return engine
    }

    func testPreviewInterruptedBeforePostingExtendsTheOriginalWord() throws {
        let engine = try preparedAutomaticEdit()
        XCTAssertEqual(engine.pendingReplacement()?.text, "прив")
        XCTAssertTrue(engine.interruptAutomatic())
        XCTAssertTrue(engine.queuedAutomatic)
        for key: UInt8 in [1, 13] { _ = try engine.observe(physicalKey: key) }
        XCTAssertEqual(engine.prepareEdit(Array("ghsdbn".utf16), caret: 6).ready, 1)
        let edit = try XCTUnwrap(engine.pendingReplacement())
        XCTAssertEqual(edit.inverseText, "ghsdbn")
        XCTAssertEqual(edit.text, "привіт")
        XCTAssertTrue(engine.submitPendingReplacement())
        XCTAssertFalse(engine.submitPendingReplacement())
        XCTAssertEqual(engine.checkSource(2, elapsedMs: 0).ready, 1)
    }

    func testInterruptedReadbackRequiresANewVerifiedWord() throws {
        let engine = try preparedAutomaticEdit()
        XCTAssertEqual(engine.takePendingReplacement()?.text, "прив")
        XCTAssertTrue(engine.interruptAutomatic())
        XCTAssertNil(engine.takePendingReplacement())
        for key: UInt8 in [1, 13] { _ = try engine.observe(physicalKey: key) }
        XCTAssertEqual(engine.prepareEdit(Array("привbn".utf16), caret: 6).ready, 1)
        let edit = try XCTUnwrap(engine.takePendingReplacement())
        XCTAssertEqual(edit.inverseText, "привbn")
        XCTAssertEqual(edit.text, "привіт")
        XCTAssertEqual(engine.editDestination, 2)
        XCTAssertEqual(engine.checkSource(2, elapsedMs: 0).ready, 1)
    }

    func testManualArmDoesNotDispatchOrForgetTheWord() throws {
        let engine = try preparedAutomaticEdit()
        engine.armManual()
        XCTAssertNil(engine.pendingReplacement())
        XCTAssertEqual(try engine.forceSwitchLayout(), .switchFutureLayout(.secondary))
        XCTAssertEqual(engine.prepareEdit(Array("ghsd".utf16), caret: 4).ready, 1)
        XCTAssertEqual(engine.takePendingReplacement()?.text, "прив")
    }

    func testInputBeforeConfirmationKeepsTheSubmittedEditUntilTheExactSourceArrives() throws {
        let engine = try preparedAutomaticEdit()
        XCTAssertTrue(engine.submitPendingReplacement())
        XCTAssertEqual(engine.checkSource(1, elapsedMs: 1).retry_ms, 2)
        XCTAssertTrue(engine.deferLetter(1, modifiers: 0))
        XCTAssertFalse(engine.interruptAutomatic())
        XCTAssertNil(engine.pendingReplacement())
        XCTAssertEqual(engine.checkSource(2, elapsedMs: 6).ready, 1)
        XCTAssertEqual(engine.bindSource(context: 1, active: 2), 1)
        XCTAssertTrue(engine.queuedAutomatic)
        _ = try engine.observe(physicalKey: 13)
        XCTAssertEqual(engine.prepareEdit(Array("привbт".utf16), caret: 6).ready, 1)
        XCTAssertEqual(engine.takePendingReplacement()?.text, "привіт")
        XCTAssertEqual(engine.editDestination, 2)
    }

    func testIssuedSourceSurvivesEditCancellationOnlyAsAnExactRebind() {
        let request = InputSourceRequest(revision: 7, started: 1, generation: 3,
                                         original: 1, destination: 2)
        XCTAssertEqual(request.resolve(1, now: 1.01, generation: 4), .wait)
        XCTAssertEqual(request.resolve(2, now: 1.02, generation: 3), .confirm)
        XCTAssertEqual(request.resolve(2, now: 1.02, generation: 4), .rebind)
        XCTAssertEqual(request.resolve(3, now: 1.02, generation: 4), .reject)
        XCTAssertEqual(request.resolve(0, now: 1.02, generation: 4), .reject)
        XCTAssertEqual(request.resolve(2, now: 1.25, generation: 4), .reject)
    }

    func testDeferredLetterAndSpaceNeedAFreshVerifiedRange() throws {
        let engine = try preparedAutomaticEdit()
        XCTAssertTrue(engine.submitPendingReplacement())
        XCTAssertTrue(engine.deferLetter(1, modifiers: 0))
        XCTAssertTrue(engine.deferSpace())
        XCTAssertEqual(engine.checkSource(2, elapsedMs: 4).ready, 1)
        XCTAssertGreaterThan(engine.pendingDeleteCount, 0)
        let sample = Array("привb ".utf16)
        XCTAssertEqual(engine.prepareEdit(sample, caret: sample.count).ready, 1)
        XCTAssertEqual(engine.takePendingReplacement()?.text, "приві ")
    }

    func testSpaceDuringConfirmationStartsANewVerifiedWord() throws {
        let engine = try preparedAutomaticEdit()
        XCTAssertTrue(engine.submitPendingReplacement())
        XCTAssertTrue(engine.deferSpace())
        XCTAssertEqual(engine.checkSource(1, elapsedMs: 1).retry_ms, 2)
        XCTAssertTrue(engine.deferLetter(6, modifiers: 0))
        XCTAssertEqual(engine.checkSource(2, elapsedMs: 5).ready, 1)
        XCTAssertEqual(engine.bindSource(context: 1, active: 2), 1)
        _ = try engine.observe(physicalKey: 7)
        let sample = Array("прив gр".utf16)
        XCTAssertEqual(engine.prepareEdit(sample, caret: sample.count).ready, 1)
        let edit = try XCTUnwrap(engine.takePendingReplacement())
        XCTAssertEqual(edit.inverseText, "gр")
        XCTAssertEqual(edit.text, "пр")
    }

    func testDelayedEditorMapAfterSourceConfirmation() throws {
        let engine = try preparedAutomaticEdit()
        XCTAssertTrue(engine.submitPendingReplacement())
        XCTAssertEqual(engine.checkSource(2, elapsedMs: 0).ready, 1)
        XCTAssertEqual(engine.bindSource(context: 1, active: 2), 1)
        for key: UInt8 in [1, 13] {
            XCTAssertEqual(try engine.observe(physicalKey: key), .switchFutureLayout(.secondary))
        }
        XCTAssertEqual(engine.prepareEdit(Array("привbт".utf16), caret: 6).ready, 1)
        let edit = try XCTUnwrap(engine.takePendingReplacement())
        XCTAssertEqual(edit.inverseText, "привbт")
        XCTAssertEqual(edit.text, "привіт")
        XCTAssertEqual(engine.editDestination, 2)
        XCTAssertEqual(engine.checkSource(2, elapsedMs: 0).ready, 1)
    }

    func testInputDuringSourceSelectionUsesTheConfirmedNativeMaps() throws {
        let engine = try TypeClawEngine()
        engine.clearSources()
        engine.addSource(id: 1, map: try native("ABC"))
        engine.addSource(id: 2, map: try native("Ukrainian"))
        XCTAssertEqual(engine.bindSource(context: 1, active: 1), 2)
        for key: UInt8 in [6, 7, 18, 3] { _ = try engine.observe(physicalKey: key) }
        XCTAssertEqual(engine.prepareEdit(Array("ghsd".utf16), caret: 4).ready, 1)
        XCTAssertEqual(engine.takePendingReplacement()?.text, "прив")
        XCTAssertEqual(engine.checkSource(1, elapsedMs: 0).retry_ms, 2)
        XCTAssertEqual(engine.checkSource(2, elapsedMs: 2).ready, 1)
        XCTAssertEqual(engine.bindSource(context: 1, active: 2), 1)
        XCTAssertTrue(engine.interruptAutomatic())
        XCTAssertNil(engine.takePendingReplacement())
        for key: UInt8 in [1, 13] { _ = try engine.observe(physicalKey: key) }
        XCTAssertEqual(engine.prepareEdit(Array("привbт".utf16), caret: 6).ready, 1)
        let edit = try XCTUnwrap(engine.takePendingReplacement())
        XCTAssertEqual(edit.inverseText, "привbт")
        XCTAssertEqual(edit.text, "привіт")
        XCTAssertEqual(engine.editDestination, 2)
        XCTAssertEqual(engine.checkSource(2, elapsedMs: 0).ready, 1)
    }

    func testNativePunctuationUsesTheSamePositionForProbingAndInput() throws {
        let engine = try TypeClawEngine()
        engine.clearSources()
        engine.addSource(id: 1, map: try native("ABC"))
        engine.addSource(id: 2, map: try native("Ukrainian"))
        XCTAssertEqual(engine.bindSource(context: 1, active: 1), 2)
        for (key, flags, ending) in [(kVK_ANSI_Comma, 0, ","), (kVK_ANSI_Period, 0, "."),
                                     (kVK_ANSI_1, Int(TC_MOD_SHIFT), "!")] {
            engine.resetToken()
            for letter: UInt8 in [6, 7, 18, 3, 1, 13] { _ = try engine.observe(physicalKey: letter) }
            let position = try XCTUnwrap(TypeClawMacKeyCode.position(for: UInt16(key)))
            _ = try engine.observe(physicalKey: position, modifiers: UInt8(flags))
            XCTAssertTrue(engine.queuedAutomatic)
            XCTAssertEqual(engine.prepareEdit(Array(("ghsdbn" + ending).utf16), caret: 7).ready, 1)
            XCTAssertEqual(engine.takePendingReplacement()?.text, "привіт" + ending)
        }
    }

    func testPunctuationOnlyNarrowsTheVerifiedRangeAtTheCaret() throws {
        let engine = try TypeClawEngine()
        engine.clearSources()
        engine.addSource(id: 1, map: try native("ABC"))
        engine.addSource(id: 2, map: try native("Ukrainian"))
        XCTAssertEqual(engine.bindSource(context: 1, active: 1), 2)
        for (left, right, expected, replacement) in [
            ("ghsdbn,ghsd", "bn", "ghsdbn", "привіт"),
            ("ghsd", "bn,ghsdbn", "ghsdbn", "привіт"),
            ("ghsd", "bn…", "ghsdbn", "привіт"),
            ("#[derive(Debu", "g, PartialEq, Eq)]", "Debug", "Вуігп"),
            ("#[derive(Debug, Part", "ialEq, Eq)]", "PartialEq", "ЗфкешфдУй"),
        ] {
            engine.resetToken()
            _ = try engine.forceSwitchLayout()
            let sample = Array((left + right).utf16)
            let verified = engine.prepareEdit(sample, caret: left.utf16.count)
            XCTAssertEqual(verified.ready, 1)
            XCTAssertEqual(verified.trailing, expected.utf16.count - 4)
            let plan = try XCTUnwrap(engine.takePendingReplacement())
            XCTAssertEqual(plan.inverseText, expected)
            XCTAssertEqual(plan.text, replacement)
        }
    }

    func testNativeAliasesLayersAndInvalidation() throws {
        let engine = try TypeClawEngine()
        engine.clearSources()
        for (index, name) in ["ABC", "US", "British-PC", "Canadian-CSA", "Ukrainian"].enumerated() {
            engine.addSource(id: UInt64(index + 1), map: try native(name))
        }
        for id: UInt64 in 1...4 {
            XCTAssertEqual(engine.bindSource(context: 10, active: id), 5)
            _ = try engine.observe(physicalKey: 15)
            XCTAssertEqual(engine.tokenLength, 1)
            XCTAssertEqual(engine.bindSource(context: 10, active: 5, english: 1), id)
            XCTAssertEqual(engine.tokenLength, 0)
        }
        XCTAssertEqual(engine.bindSource(context: 11, active: 5), 0)
        XCTAssertEqual(engine.bindSource(context: 11, active: 1), 5)
        _ = try engine.observe(physicalKey: 15)
        _ = engine.bindSource(context: 11, active: 2)
        XCTAssertEqual(engine.tokenLength, 0)
        _ = try engine.observe(physicalKey: 15)
        _ = engine.bindSource(context: 12, active: 2)
        XCTAssertEqual(engine.tokenLength, 0)
        _ = engine.bindSource(context: 12, active: 4)
        _ = try engine.observe(physicalKey: 27)
        XCTAssertEqual(engine.tokenLength, 0)
        _ = try engine.observe(physicalKey: 15, modifiers: UInt8(TC_MOD_OPTION))
        XCTAssertEqual(engine.tokenLength, 0)
        _ = try engine.observe(physicalKey: 31, modifiers: UInt8(TC_MOD_SHIFT))
        _ = try engine.forceSwitchLayout()
        let shifted = try XCTUnwrap(engine.takePendingReplacement())
        XCTAssertEqual(shifted.inverseText, "'")
        XCTAssertEqual(shifted.text, "Б")
    }

    func testAgentPreparesTheWholeWordOnBothSidesOfTheCaret() throws {
        let engine = try TypeClawEngine()
        engine.clearSources()
        engine.addSource(id: 1, map: try native("ABC"))
        engine.addSource(id: 2, map: try native("Ukrainian"))
        XCTAssertEqual(engine.bindSource(context: 1, active: 1), 2)
        for key: UInt8 in [15, 14, 17, 19] { _ = try engine.observe(physicalKey: key) }
        try engine.observeArrow(left: true)
        _ = try engine.forceSwitchLayout()
        let sample = Array("💡 before port after".utf16)
        let position = "💡 before por".utf16.count
        XCTAssertEqual(engine.prepareEdit(sample, caret: position + 1).ready, 0)
        let check = engine.prepareEdit(sample, caret: position)
        XCTAssertEqual(check.ready, 1)
        XCTAssertEqual(check.trailing, 1)
        XCTAssertEqual(engine.takePendingReplacement()?.text, "зщке")
        XCTAssertGreaterThan(engine.checkSource(1, elapsedMs: 0).retry_ms, 0)
        XCTAssertEqual(engine.checkSource(2, elapsedMs: 2).ready, 1)
        try engine.observeArrow(left: false)
        _ = try engine.observeSpace()
        _ = try engine.observe(physicalKey: 15)
        XCTAssertEqual(try engine.currentLayout, .secondary)
        _ = try engine.forceSwitchLayout()
        XCTAssertEqual(engine.takePendingReplacement()?.inverseText, "з")
    }

    func testEditedWordAfterManualSwitchUsesBoundMaps() throws {
        let engine = try TypeClawEngine()
        engine.clearSources()
        engine.addSource(id: 1, map: try native("ABC"))
        engine.addSource(id: 2, map: try native("Ukrainian"))
        XCTAssertEqual(engine.bindSource(context: 1, active: 1), 2)
        for key: UInt8 in [15, 14, 17, 19] { _ = try engine.observe(physicalKey: key) }
        _ = try engine.forceSwitchLayout()
        XCTAssertEqual(engine.takePendingReplacement()?.text, "зщке")
        XCTAssertEqual(engine.bindSource(context: 1, active: 2), 1)
        func edited(_ word: String) throws -> String? {
            engine.resetToken()
            _ = try engine.observeBackspace()
            XCTAssertEqual(engine.tokenLength, 0)
            _ = try engine.forceSwitchLayout()
            let check = engine.prepareEdit(Array(word.utf16), caret: word.utf16.count)
            guard check.ready != 0 else { return nil }
            return engine.takePendingReplacement()?.text
        }
        XCTAssertEqual(try edited("зщк"), "por")
        XCTAssertEqual(try edited("Зще"), "Pot")
        XCTAssertNil(try edited("з2к"))
        XCTAssertNil(try edited("зpк"))
        engine.setHostContext(flags: typeclaw_ffi_context_secure_input())
        XCTAssertNil(try edited("зщк"))
        engine.setHostContext(flags: 0)
        engine.clearSources()
        XCTAssertNil(try edited("зщк"))
    }

    func testDeleteAcrossWordsRetainsAlreadyActiveSourceThenReverses() throws {
        let engine = try TypeClawEngine()
        engine.clearSources()
        engine.addSource(id: 1, map: try native("US"))
        engine.addSource(id: 7, map: try native("ABC"))
        engine.addSource(id: 2, map: try native("Ukrainian"))
        XCTAssertEqual(engine.bindSource(context: 10, active: 7), 2)
        for key: UInt8 in [15, 14, 17, 19] { _ = try engine.observe(physicalKey: key) }
        for (index, step) in [("port port", "зщке", UInt64(2)), ("port", "зщке", 2), ("зщке", "port", 7)].enumerated() {
            if index == 1 {
                for _ in 0..<5 { _ = try engine.observeBackspace() }
            }
            _ = try engine.forceSwitchLayout()
            let sample = Array(("before " + step.0).utf16)
            XCTAssertEqual(engine.prepareEdit(sample, caret: sample.count).ready, 1)
            XCTAssertEqual(engine.takePendingReplacement()?.text, step.1)
            XCTAssertEqual(engine.editDestination, step.2)
            XCTAssertEqual(engine.checkSource(step.2, elapsedMs: 0).ready, 1)
            XCTAssertEqual(engine.bindSource(context: 10, active: step.2), step.2 == 2 ? 7 : 2)
        }
    }

    func testRepeatedManualSwitchesKeepCaretAndSource() throws {
        let engine = try TypeClawEngine()
        engine.clearSources()
        engine.addSource(id: 1, map: try native("US"))
        engine.addSource(id: 7, map: try native("ABC"))
        engine.addSource(id: 2, map: try native("Ukrainian"))
        for trailing in [0, 1] {
            XCTAssertEqual(engine.bindSource(context: 10, active: 7), 2)
            engine.resetToken()
            for key: UInt8 in [15, 14, 17, 19] { _ = try engine.observe(physicalKey: key) }
            if trailing == 1 { try engine.observeArrow(left: true) }
            for (before, after, target): (String, String, UInt64) in [
                ("port", "зщке", 2), ("зщке", "port", 7), ("port", "зщке", 2)
            ] {
                _ = try engine.forceSwitchLayout()
                let check = engine.prepareEdit(Array(before.utf16), caret: before.utf16.count - trailing)
                XCTAssertEqual(check.ready, 1)
                XCTAssertEqual(check.trailing, trailing)
                XCTAssertEqual(engine.takePendingReplacement()?.text, after)
                XCTAssertNil(engine.takePendingReplacement())
                XCTAssertTrue(engine.confirmSource(target))
                XCTAssertEqual(engine.bindSource(context: 10, active: target), target == 7 ? 2 : 7)
            }
        }
    }

    func testFreshOptionAfterClickOrArrowUsesOnlyTheNewCaret() throws {
        let engine = try TypeClawEngine()
        engine.clearSources()
        engine.addSource(id: 1, map: try native("ABC"))
        engine.addSource(id: 2, map: try native("US"))
        engine.addSource(id: 3, map: try native("Ukrainian"))
        for context: UInt64 in [1, 2] {
            XCTAssertEqual(engine.bindSource(context: context, active: 2), 3)
            _ = try engine.observe(physicalKey: 15)
            _ = try engine.forceSwitchLayout()
            engine.resetToken() // mouse down
            if context == 2 { try engine.observeArrow(left: true) }
            let caret = "💡 before por".utf16.count
            let sample = Array("💡 before port after".utf16)
            XCTAssertEqual(engine.prepareEdit(sample, caret: caret).ready, 0)
            for (word, converted, target) in [("port", "зщке", 3), ("зщке", "port", 2)] {
                _ = try engine.forceSwitchLayout()
                let check = engine.prepareEdit(Array("💡 before \(word) after".utf16), caret: caret)
                XCTAssertEqual(check.ready, 1)
                XCTAssertEqual(check.trailing, 1)
                XCTAssertEqual(engine.takePendingReplacement()?.text, converted)
                XCTAssertTrue(engine.confirmSource(UInt64(target)))
            }
        }
    }

    func testVerifiedEditAndFocusInvalidation() throws {
        let engine = try TypeClawEngine()
        engine.clearSources()
        engine.addSource(id: 1, map: try native("ABC"))
        engine.addSource(id: 2, map: try native("Ukrainian"))
        for forward in [true, false] {
            XCTAssertEqual(engine.bindSource(context: 1, active: 1), 2)
            if forward { try engine.observeForwardDelete() } else { _ = try engine.observeBackspace() }
            _ = try engine.observe(physicalKey: 17)
            _ = try engine.forceSwitchLayout()
            XCTAssertEqual(engine.prepareEdit(Array("a2b".utf16), caret: 2).ready, 0)
            XCTAssertEqual(engine.prepareEdit(Array("port".utf16), caret: 3).ready, 1)
            XCTAssertEqual(engine.takePendingReplacement()?.text, "зщке")
            XCTAssertTrue(engine.confirmSource(2))
            _ = engine.bindSource(context: 2, active: 2)
            XCTAssertEqual(engine.prepareEdit(Array("зщке".utf16), caret: 3).ready, 0)
            _ = try engine.forceSwitchLayout()
            XCTAssertEqual(engine.prepareEdit(Array("зщке".utf16), caret: 3).ready, 1)
            XCTAssertEqual(engine.takePendingReplacement()?.text, "port")
            XCTAssertTrue(engine.confirmSource(1))
        }
    }

    func testSameFieldNotificationRevalidatesThePrefixBeforeMoreTyping() throws {
        let engine = try TypeClawEngine()
        engine.clearSources()
        engine.addSource(id: 1, map: try native("ABC"))
        engine.addSource(id: 2, map: try native("Ukrainian"))
        XCTAssertEqual(engine.bindSource(context: 1, active: 1), 2)
        let field = AXUIElementCreateApplication(getpid())
        let refresh = AccessibilityRefresh()
        defer { refresh.invalidate() }
        for missed in 0...1 {
            engine.resetToken()
            _ = try engine.observe(physicalKey: 6)
            let known = try XCTUnwrap(engine.activePrefix)
            engine.resetToken()
            refresh.request(after: 30, read: { true }, apply: { _ in XCTFail("stale refresh") })
            refresh.rememberPrefix(known, field: field, source: 1)
            if missed == 1 { refresh.missedLetter(source: 1) }
            let prefix = try XCTUnwrap(refresh.takePrefix(source: 1, field: field))
            XCTAssertNil(refresh.takePrefix(source: 1, field: field))
            let sample = Array(("before " + "gh".prefix(missed + 1)).utf16)
            XCTAssertEqual(prefix.awaitingLetter(units: Array("before g".utf16), caret: 8), missed == 1)
            XCTAssertFalse(prefix.awaitingLetter(units: Array("before x".utf16), caret: 8))
            if missed == 1 {
                XCTAssertFalse(prefix.recover(in: engine, units: Array("before g".utf16), caret: 8))
            }
            XCTAssertFalse(prefix.recover(in: engine, units: Array("before xh".utf16), caret: sample.count))
            XCTAssertFalse(prefix.recover(in: engine, units: sample, caret: sample.count - 1))
            XCTAssertEqual(engine.tokenLength, 0)
            XCTAssertTrue(prefix.recover(in: engine, units: sample, caret: sample.count))
            XCTAssertFalse(engine.queuedAutomatic)
            for key in [UInt8(7), 18, 3, 1, 13].dropFirst(missed) {
                _ = try engine.observe(physicalKey: key)
            }
            XCTAssertTrue(engine.queuedAutomatic)
            XCTAssertNil(engine.activePrefix)
            XCTAssertEqual(engine.prepareEdit(Array("before ghsdbn".utf16), caret: 13).ready, 1)
            XCTAssertEqual(engine.takePendingReplacement()?.text, "привіт")
            XCTAssertNil(engine.activePrefix)
        }
    }

    func testDelayedPrefixRequiresOneInsertionAtThePreviousCaret() {
        let field = AXUIElementCreateApplication(getpid())
        func sample(_ left: String, _ right: String = "", other: Bool = false) -> EditorSample {
            let units = Array((left + right).utf16)
            return EditorSample(element: other ? AXUIElementCreateSystemWide() : field,
                                position: left.utf16.count, units: units, caret: left.utf16.count,
                                count: units.count, radius: 64)
        }
        let prior = sample("before g", " after")
        XCTAssertTrue(prior.matches(sample("before g", " after")))
        XCTAssertFalse(prior.matches(sample("before ", "g after")))
        XCTAssertFalse(prior.matches(sample("before h", " after")))
        XCTAssertFalse(prior.matches(sample("before g", " after", other: true)))
        XCTAssertTrue(sample("before gh", " after").addsOneUnit(to: prior))
        for stale in [prior, sample("before g ", "after"), sample("before ghs", " after"),
                      sample("before gh", " other"), sample("before xh", " after"),
                      sample("before gh", " after", other: true)] {
            XCTAssertFalse(stale.addsOneUnit(to: prior))
        }
    }

    func testInterruptedWordCannotCrossAFieldSourceOrCancellation() {
        let refresh = AccessibilityRefresh()
        let field = AXUIElementCreateApplication(getpid())
        defer { refresh.invalidate() }
        func interrupt() {
            refresh.request(after: 30, read: { true }, apply: { _ in XCTFail("stale refresh") })
            refresh.rememberPrefix(Array("gh".utf16), field: field, source: 1)
        }
        interrupt()
        XCTAssertNil(refresh.takePrefix(source: 1, field: AXUIElementCreateSystemWide()))
        interrupt()
        XCTAssertNil(refresh.takePrefix(source: 2, field: field))
        interrupt()
        refresh.discardPrefix()
        XCTAssertNil(refresh.takePrefix(source: 1, field: field))
        interrupt()
        refresh.invalidate()
        XCTAssertNil(refresh.takePrefix(source: 1, field: field))
    }

    func testOptionDuringFocusRefreshNeedsAFreshTapInTheVerifiedField() throws {
        let engine = try TypeClawEngine()
        engine.clearSources()
        engine.addSource(id: 1, map: try native("ABC"))
        engine.addSource(id: 2, map: try native("Ukrainian"))
        XCTAssertEqual(engine.bindSource(context: 1, active: 1), 2)
        let refresh = AccessibilityRefresh()
        defer { refresh.invalidate() }
        refresh.request(after: 30, read: { true }, apply: { _ in XCTFail("stale refresh") })
        for _ in 0..<4 { refresh.missedLetter(source: 1) }
        for flags: CGEventFlags in [.maskAlternate, []] {
            refresh.modifierChanged(TapInput(type: .flagsChanged, keyCode: UInt16(kVK_Option), flags: flags))
        }
        let sample = Array("before port".utf16)
        XCTAssertEqual(engine.bindSource(context: 2, active: 1), 2)
        let prefix = try XCTUnwrap(refresh.takePrefix(source: 1))
        XCTAssertTrue(prefix.recover(in: engine, units: sample, caret: sample.count))
        XCTAssertNil(engine.takePendingReplacement())
        _ = try engine.forceSwitchLayout()
        engine.resetToken() // The editor did not provide a range on the first read.
        _ = try engine.forceSwitchLayout()
        XCTAssertEqual(engine.prepareEdit(sample, caret: sample.count).ready, 1)
        XCTAssertEqual(engine.takePendingReplacement()?.text, "зщке")
        XCTAssertEqual(engine.bindSource(context: 3, active: 1), 2)
        XCTAssertEqual(engine.prepareEdit(sample, caret: sample.count).ready, 0)
        _ = try engine.forceSwitchLayout()
        XCTAssertEqual(engine.prepareEdit(sample, caret: sample.count).ready, 1)
        XCTAssertEqual(engine.takePendingReplacement()?.text, "зщке")
    }

    func testDelayedFirstKeyNeedsTheSameFieldSourceAndFreshInput() throws {
        let refresh = AccessibilityRefresh()
        let field = AXUIElementCreateApplication(getpid())
        let other = AXUIElementCreateSystemWide()
        refresh.request(after: 30, read: { true }, apply: { _ in XCTFail("stale refresh") })
        defer { refresh.invalidate() }
        refresh.rememberPrefix([], field: field, source: 1)
        XCTAssertTrue(refresh.verifyingField)
        XCTAssertNil(refresh.takePrefix(source: 1, field: field))
        for (candidate, source) in [(other, UInt64(1)), (field, 2)] {
            refresh.rememberPrefix([], field: field, source: 1)
            refresh.missedLetter(source: 1)
            XCTAssertNil(refresh.takePrefix(source: source, field: candidate))
        }
        refresh.rememberPrefix([], field: field, source: 1)
        refresh.missedLetter(source: 1)
        let prefix = try XCTUnwrap(refresh.takePrefix(source: 1, field: field))
        XCTAssertTrue(prefix.awaitingLetter(units: [], caret: 0))
        XCTAssertEqual(prefix.count, 1)
        refresh.rememberPrefix([], field: field, source: 1)
        refresh.missedLetter(source: 1)
        refresh.missedLetter(source: 1)
        let burst = try XCTUnwrap(refresh.takePrefix(source: 1, field: field))
        XCTAssertFalse(burst.awaitingLetter(units: [], caret: 0))
        XCTAssertTrue(burst.awaitingLetter(units: Array("g".utf16), caret: 1))
        XCTAssertNil(refresh.takePrefix(source: 1, field: field))
        let engine = try TypeClawEngine()
        engine.clearSources()
        engine.addSource(id: 1, map: try native("ABC"))
        engine.addSource(id: 2, map: try native("Ukrainian"))
        XCTAssertEqual(engine.bindSource(context: 1, active: 1), 2)
        XCTAssertFalse(prefix.recover(in: engine, units: Array("ag".utf16), caret: 2))
        XCTAssertTrue(prefix.recover(in: engine, units: Array("g".utf16), caret: 1))
        XCTAssertFalse(engine.queuedAutomatic)
        for key: UInt8 in [7, 18, 3, 1, 13] { _ = try engine.observe(physicalKey: key) }
        XCTAssertTrue(engine.queuedAutomatic)
        XCTAssertEqual(engine.prepareEdit(Array("ghsdbn".utf16), caret: 6).ready, 1)
        XCTAssertEqual(engine.takePendingReplacement()?.text, "привіт")
    }

    func testVerifiedPrefixNeedsNewInputAndCannotFollowFocus() throws {
        let engine = try TypeClawEngine()
        engine.clearSources()
        engine.addSource(id: 1, map: try native("ABC"))
        engine.addSource(id: 2, map: try native("Ukrainian"))
        for missed in 1...4 {
            XCTAssertEqual(engine.bindSource(context: 1, active: 1), 2)
            let sample = Array(("before " + "ghsd".prefix(missed)).utf16)
            XCTAssertTrue(engine.recoverPrefix(sample, caret: sample.count, missed: missed))
            XCTAssertFalse(engine.queuedAutomatic)
            XCTAssertEqual(try engine.currentLayout, .english)
            for key in [UInt8(6), 7, 18, 3, 1, 13].dropFirst(missed) {
                _ = try engine.observe(physicalKey: key)
            }
            XCTAssertTrue(engine.queuedAutomatic)
            XCTAssertEqual(engine.prepareEdit(Array("before ghsdbn".utf16), caret: 13).ready, 1)
            XCTAssertEqual(engine.takePendingReplacement()?.text, "привіт")
            engine.resetToken()
            XCTAssertTrue(engine.recoverPrefix(sample, caret: sample.count, missed: missed))
            XCTAssertEqual(engine.bindSource(context: 2, active: 1), 2)
            XCTAssertEqual(engine.tokenLength, 0)
        }
    }

    func testTypingDuringDelayedCaretReadExtendsOnlyTheSameField() throws {
        let engine = try TypeClawEngine()
        engine.clearSources()
        engine.addSource(id: 1, map: try native("ABC"))
        engine.addSource(id: 2, map: try native("Ukrainian"))
        for nextField: UInt64 in [1, 2] {
            XCTAssertEqual(engine.bindSource(context: 1, active: 1), 2)
            engine.resetToken()
            for key: UInt8 in [6, 7, 18, 3] { _ = try engine.observe(physicalKey: key) }
            XCTAssertGreaterThan(engine.prepareEdit(Array("ghs".utf16), caret: 3).retry_ms, 0)
            XCTAssertTrue(engine.queuedAutomatic)
            XCTAssertEqual(engine.bindSource(context: nextField, active: 1), 2)
            for key: UInt8 in [1, 13] { _ = try engine.observe(physicalKey: key) }
            let check = engine.prepareEdit(Array("ghsdbn".utf16), caret: 6)
            if nextField == 1 {
                XCTAssertEqual(check.ready, 1)
                XCTAssertEqual(engine.takePendingReplacement()?.text, "привіт")
            } else {
                XCTAssertEqual(check.ready, 0)
                XCTAssertEqual(engine.tokenLength, 2)
                XCTAssertFalse(engine.queuedAutomatic)
            }
        }
    }

    func testAutomaticSpaceAndDelayedCaretUseTheConfirmedSourceForTheNextKey() throws {
        let engine = try TypeClawEngine()
        engine.clearSources()
        engine.addSource(id: 1, map: try native("ABC"))
        engine.addSource(id: 2, map: try native("Ukrainian"))
        XCTAssertEqual(engine.bindSource(context: 1, active: 1), 2)
        for key: UInt8 in [6, 7, 18, 3] { _ = try engine.observe(physicalKey: key) }
        XCTAssertTrue(engine.queuedAutomatic)
        XCTAssertEqual(try engine.observeSpace(), .switchFutureLayout(.secondary))
        XCTAssertFalse(engine.queuedAutomatic)
        XCTAssertEqual(engine.correctionDelay(intervalUs: 38_000), 2)
        XCTAssertGreaterThan(engine.prepareEdit(Array("ghsd".utf16), caret: 4).retry_ms, 0)
        XCTAssertEqual(engine.prepareEdit(Array("ghsd ".utf16), caret: 5, retry: true).ready, 1)
        let plan = try XCTUnwrap(engine.takePendingReplacement())
        XCTAssertEqual(plan.inverseText, "ghsd ")
        XCTAssertEqual(plan.text, "прив ")
        XCTAssertFalse(engine.resumeUncommittedToken())
        XCTAssertTrue(engine.confirmSource(2))
        XCTAssertEqual(engine.tokenLength, 0)
        XCTAssertEqual(try engine.observe(physicalKey: 15), .none)
        XCTAssertEqual(try engine.currentLayout, .secondary)
        _ = try engine.forceSwitchLayout()
        XCTAssertEqual(engine.takePendingReplacement()?.inverseText, "з")
    }

    func testBundledPackOnNativeMaps() throws {
        let engine = try TypeClawEngine()
        let secondary = try native("Ukrainian")
        for name in ["ABC", "US", "British-PC", "Canadian-CSA"] {
            engine.clearSources()
            engine.addSource(id: 1, map: try native(name))
            engine.addSource(id: 2, map: secondary)
            XCTAssertEqual(engine.bindSource(context: 1, active: 1), 2)
            for key: UInt8 in [6, 7, 18, 3, 1, 13] {
                if try engine.observe(physicalKey: key) == .switchFutureLayout(.secondary) {
                    if engine.tokenLength == 6 {
                        let plan = try XCTUnwrap(engine.takePendingReplacement())
                        XCTAssertEqual(plan.inverseText, "ghsdbn")
                        XCTAssertEqual(plan.text, "привіт")
                    } else {
                        XCTAssertTrue(engine.resumeUncommittedToken())
                        XCTAssertFalse(engine.resumeUncommittedToken())
                    }
                }
            }
            XCTAssertEqual(engine.tokenLength, 6)
            XCTAssertEqual(try engine.currentLayout, .secondary)
            XCTAssertEqual(engine.bindSource(context: 2, active: 1), 2)
            XCTAssertFalse(engine.resumeUncommittedToken())
            XCTAssertEqual(engine.tokenLength, 0)
            for (keys, original, output, manual): ([UInt8], String, String, Bool) in [
                ([15,14,17,19], "port", "зщке", true),
                ([6,7,18,3], "ghsd", "прив", false),
                ([7,9,31,9,13,5], "hj,jnf", "робота", false)
            ] {
                XCTAssertEqual(engine.bindSource(context: 1, active: 1), 2)
                engine.resetToken()
                var action = TypeClawObservationAction.none
                var consumed = 0
                for key in keys {
                    action = try engine.observe(physicalKey: key)
                    consumed += 1
                    if action == .switchFutureLayout(.secondary) { break }
                }
                if manual {
                    XCTAssertEqual(action, .none)
                    action = try engine.forceSwitchLayout()
                }
                XCTAssertEqual(action, .switchFutureLayout(.secondary), name)
                let replacement = try XCTUnwrap(engine.takePendingReplacement())
                XCTAssertEqual(replacement.inverseText, String(original.prefix(consumed)))
                let rest = keys.dropFirst(consumed).compactMap { UnicodeScalar(secondary[Int($0)]) }
                XCTAssertEqual(replacement.text + String(String.UnicodeScalarView(rest)), output, name)
                XCTAssertEqual(engine.bindSource(context: 1, active: 2), 1)
            }
        }
    }
}
