import AppKit
import XCTest
@testable import TypeClawKit

final class LiveEditorTests: XCTestCase {
    final class NoGlobalInput: TypeClawTextEventPosting {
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
        // Run before any typing so Undo cannot consume a previous scenario’s key.
        if ProcessInfo.processInfo.environment["TYPECLAW_TEST_STALE_RANGE"] == "1" {
            XCTAssertEqual(command("read"), "ghsdbn,6,0")
            let target = try capture()
            var during = ""
            var checks = 0
            let accepted = target.writeRange("привіт", validate: { true }, authorize: { true }, isCurrent: {
                checks += 1
                if checks == 2 { during = command("rewrite") }
                return true
            })
            let result = command("read")
            print("AppKit stale range", during, "AX accepted", accepted, "final", result)
            XCTAssertEqual(during, "planet,6,0")
            XCTAssertEqual(command("second"), "ghsdbn")
            if result.hasPrefix("привіт,") {
                let restored = command("undo")
                print("AppKit", "stale range Undo", restored)
                XCTAssertTrue(restored.hasPrefix("planet,"), restored)
                XCTAssertEqual(command("second"), "ghsdbn")
            }
            XCTAssertEqual(result, "planet,6,0")
            XCTAssertEqual(command("reset"), "ghsdbn,6,0")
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
        for change in ["other", "middle"] {
            var hit = false
            replacer.replaceLastToken(reason: "auto", caret: try capture(), with: "привіт",
                isCurrent: { true }, isStillValid: { true }, authorizeWrite: {
                    hit = true
                    _ = command(change)
                    return true
                }, didAbandon: {}, didPost: { XCTFail("stale correction") })
            XCTAssertTrue(hit)
            XCTAssertEqual(command("second"), "ghsdbn")
            let result = command("read")
            XCTAssertEqual(result, change == "middle" ? "ghsdbn,4,0" : "ghsdbn,6,0")
            _ = command("first")
            XCTAssertEqual(command("end"), "ghsdbn,6,0")
        }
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

        // Simulate a change that AX and the input revision have not yet
        // published. The provider now owns the outcome of the range write.
        for change in ["other", "middle", "g"] {
            XCTAssertEqual(command("reset"), "ghsdbn,6,0")
            var checks = 0
            _ = try capture().writeRange("привіт", validate: { true }, authorize: { true }, isCurrent: {
                checks += 1
                if checks == 2 { _ = command(change) }
                return true
            })
            XCTAssertEqual(checks, 2)
            let result = command("read")
            XCTAssertEqual(command("second"), "ghsdbn")
            switch change {
            case "other": XCTAssertEqual(result, "ghsdbn,6,0")
            case "middle": XCTAssertTrue(["ghsdbn,4,0", "привіт,4,0", "привіт,6,0"].contains(result))
            default: XCTAssertTrue(["ghsdbng,7,0", "привітg,7,0"].contains(result))
            }
        }
    }
}
