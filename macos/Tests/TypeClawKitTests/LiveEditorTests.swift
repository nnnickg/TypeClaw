import AppKit
import XCTest
@testable import TypeClawKit

final class LiveEditorTests: XCTestCase {
    private final class NoGlobalInput: TypeClawTextEventPosting {
        func postUnicode(_ text: String, ifCurrent: () -> Bool) -> Bool {
            XCTFail("expected an editor-bound write")
            return false
        }
    }

    func testKeyDownDuringSelectionAndNativeUndo() throws {
        guard let path = ProcessInfo.processInfo.environment["TYPECLAW_TEST_EDITOR"] else {
            throw XCTSkip("requires the isolated AppKit editor")
        }
        let editor = Process()
        editor.executableURL = URL(fileURLWithPath: path)
        let input = Pipe(), output = Pipe()
        editor.standardInput = input
        editor.standardOutput = output
        try editor.run()
        defer { editor.terminate() }
        func command(_ text: String) -> String {
            if !text.isEmpty { input.fileHandleForWriting.write(Data((text + "\n").utf8)) }
            return String(decoding: output.fileHandleForReading.availableData, as: UTF8.self)
                .trimmingCharacters(in: .newlines)
        }
        XCTAssertEqual(command(""), "ready")
        let pid = editor.processIdentifier
        let field = try XCTUnwrap(EditorCaret.focused(pid: pid))
        func capture(_ trailing: Int = 0) throws -> EditorCaret {
            let sample = try XCTUnwrap(EditorCaret.capture(field, radius: 129))
            return try XCTUnwrap(EditorCaret(sample, expecting: "ghsdbn", trailing: trailing))
        }
        let caret = try capture()
        let replacer = TypeClawTextReplacer(poster: NoGlobalInput(), scheduler: { _, _ in
            XCTFail("expected synchronous AppKit readback")
        })
        XCTAssertEqual(command("middle"), "ghsdbn,4,0")
        var manual = false
        replacer.replaceLastToken(reason: "manual", caret: try capture(2), with: "привіт",
            isCurrent: { true }, isStillValid: { true }, authorizeWrite: { true },
            didAbandon: { XCTFail("manual range write failed") }, didPost: { manual = true })
        XCTAssertTrue(manual)
        XCTAssertEqual(command("read"), "привіт,4,0")
        XCTAssertTrue(command("undo").hasPrefix("ghsdbn,"))
        XCTAssertEqual(command("end"), "ghsdbn,6,0")
        var posted = false
        replacer.replaceLastToken(reason: "auto", caret: caret, with: "привіт",
            isCurrent: { true }, isStillValid: { true },
            authorizeWrite: { command("read") == "ghsdbn,6,0" },
            didAbandon: { XCTFail("range write failed") }, didPost: { posted = true })
        XCTAssertTrue(posted)
        XCTAssertEqual(command("read"), "привіт,6,0")
        XCTAssertTrue(command("undo").hasPrefix("ghsdbn,"))
        XCTAssertEqual(command("end"), "ghsdbn,6,0")
        for change in ["middle", "other", "g"] {
            var checks = 0
            var current = true
            replacer.replaceLastToken(reason: "auto", caret: try capture(), with: "привіт",
                isCurrent: { current }, isStillValid: {
                    checks += 1
                    // At this barrier the old path had already selected the word.
                    // The range path has read the original but has not yet written.
                    if checks == 2 {
                        current = change != "g"
                        _ = command(change)
                    }
                    return true
                }, authorizeWrite: { XCTFail("stale write"); return false },
                didAbandon: {}, didPost: { XCTFail("unexpected post") })
            XCTAssertGreaterThanOrEqual(checks, 2)
            XCTAssertEqual(command("second"), "ghsdbn")
            if change == "g" {
                XCTAssertEqual(command("read"), "ghsdbng,7,0")
            } else {
                _ = command("first")
                XCTAssertEqual(command("end"), "ghsdbn,6,0")
            }
        }
    }
}
