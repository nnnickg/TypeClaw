import Carbon
import XCTest
@testable import TypeClawKit
import TypeClawFFI

final class KeyboardSourceTests: XCTestCase {
    private func native(_ suffix: String) throws -> [UInt32] {
        let all = KeyboardSource.available(includeDisabled: true)
        guard let source = all.first(where: { KeyboardSource.id($0) == "com.apple.keylayout." + suffix }) else {
            throw XCTSkip("TIS does not provide \(suffix)")
        }
        return try XCTUnwrap(KeyboardSource.map(source))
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

    func testWordAfterDeletionIncludesBothSidesOfCaret() throws {
        let text = "one\npot end"
        for position in 4...7 {
            let word = try XCTUnwrap(EditorCaret.word(in: text, caret: position, limit: 3))
            XCTAssertEqual(word.text, "pot")
            XCTAssertEqual(word.trailing, 7 - position)
        }
        XCTAssertNil(EditorCaret.word(in: "port", caret: 2, limit: 3))
        XCTAssertNil(EditorCaret.word(in: "port", caret: 5, limit: 4))
        XCTAssertEqual(EditorCaret.word(in: "port ", caret: 5, limit: 4)?.text, "")
        XCTAssertEqual(EditorCaret.word(in: "💡 pot", caret: 4, limit: 3)?.trailing, 2)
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
        _ = try engine.observeBackspace()
        XCTAssertEqual(engine.tokenLength, 0)
        XCTAssertEqual(engine.convertEditedWord("зщк"), "por")
        XCTAssertEqual(engine.convertEditedWord("Зще"), "Pot")
        XCTAssertNil(engine.convertEditedWord("з2к"))
        XCTAssertNil(engine.convertEditedWord("зpк"))
        engine.setHostContext(flags: typeclaw_ffi_context_secure_input())
        XCTAssertNil(engine.convertEditedWord("зщк"))
        engine.setHostContext(flags: 0)
        engine.clearSources()
        XCTAssertNil(engine.convertEditedWord("зщк"))
    }

    func testLocalRussianPackOnNativeMaps() throws {
        guard let dir = ProcessInfo.processInfo.environment["TYPECLAW_TEST_RU"] else {
            throw XCTSkip("Set TYPECLAW_TEST_RU to a directory with config.toml and ru/")
        }
        let config = try TypeClawHostConfig.load(environment: [
            "TYPECLAW_CONFIG": dir + "/config.toml", "TYPECLAW_PACK_DIR": dir
        ])
        let engine = try TypeClawEngine(hostConfig: config)
        let russian = try native("Russian")
        for name in ["ABC", "US", "British-PC", "Canadian-CSA"] {
            engine.clearSources()
            engine.addSource(id: 1, map: try native(name))
            engine.addSource(id: 2, map: russian)
            XCTAssertEqual(engine.bindSource(context: 1, active: 1), 2)
            for key: UInt8 in [6, 9, 23, 19, 21, 4] {
                if try engine.observe(physicalKey: key) == .switchFutureLayout(.secondary) {
                    let plan = try XCTUnwrap(engine.takePendingReplacement())
                    if engine.tokenLength == 6 {
                        XCTAssertEqual(plan.inverseText, "gjxtve")
                        XCTAssertEqual(plan.text, "почему")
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
                ([6,9,23,19], "gjxt", "поче", false),
                ([7,5,31,9,13,5], "hf,jnf", "работа", false)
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
                let rest = keys.dropFirst(consumed).compactMap { UnicodeScalar(russian[Int($0)]) }
                XCTAssertEqual(replacement.text + String(String.UnicodeScalarView(rest)), output, name)
                XCTAssertEqual(engine.bindSource(context: 1, active: 2), 1)
            }
        }
    }
}
