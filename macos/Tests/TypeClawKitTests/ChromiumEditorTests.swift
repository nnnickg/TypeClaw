import AppKit
import XCTest
@testable import TypeClawKit

final class ChromiumEditorTests: XCTestCase {
    func testChromiumEditing() throws {
        guard ProcessInfo.processInfo.environment["TYPECLAW_TEST_CHROME"] != nil else {
            throw XCTSkip("requires a local Chrome executable")
        }
        let fixture = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .deletingLastPathComponent().appendingPathComponent("Fixtures/ChromiumEditor.mjs")
        let host = Process()
        host.executableURL = URL(fileURLWithPath: "/usr/bin/env")
        host.arguments = ["node", fixture.path]
        let input = Pipe(), output = Pipe()
        host.standardInput = input
        host.standardOutput = output
        try host.run()
        defer {
            input.fileHandleForWriting.closeFile()
            host.waitUntilExit()
            XCTAssertEqual(host.terminationStatus, 0)
        }
        func command(_ name: String = "read") -> String {
            if !name.isEmpty { input.fileHandleForWriting.write(Data((name + "\n").utf8)) }
            return String(decoding: output.fileHandleForReading.availableData, as: UTF8.self)
                .trimmingCharacters(in: .newlines)
        }
        let pid = try XCTUnwrap(pid_t(command("")))
        let browser = try XCTUnwrap(NSRunningApplication(processIdentifier: pid))
        browser.activate(options: [])
        var scenarios = ["normal", "offset", "manual", "g", "other", "middle",
                         "last-g", "last-other", "last-middle"]
        if ProcessInfo.processInfo.environment["TYPECLAW_TEST_STALE_RANGE"] == "1" {
            scenarios.append("last-rewrite")
        }
        for kind in ["textarea", "contenteditable"] {
            for scenario in scenarios {
                XCTAssertEqual(command(kind), "ghsdbn,ghsdbn,a,6,6")
                let offset = scenario == "offset"
                let manual = scenario == "manual"
                let normal = scenario == "normal" || offset || manual
                let text = offset ? "left ghsdbn right" : "ghsdbn"
                let position = offset ? 11 : manual ? 4 : 6
                if offset || manual { _ = command(offset ? "offset" : "middle") }
                var verified: EditorSample?
                let ready = Date(timeIntervalSinceNow: 2)
                repeat {
                    if browser.isActive, let active = EditorCaret.focused(pid: pid),
                       let sample = EditorCaret.capturePrefix(active, pid: pid, radius: 129),
                       String(decoding: sample.units, as: UTF16.self) == text, sample.position == position {
                        verified = sample
                        break
                    }
                    RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.02))
                } while Date() < ready
                let sample = try XCTUnwrap(verified, kind)
                let field = sample.element
                let caret = try XCTUnwrap(EditorCaret(sample, expecting: "ghsdbn", trailing: manual ? 2 : 0))
                let replacer = TypeClawTextReplacer(poster: LiveEditorTests.NoGlobalInput()) { delay, work in
                    DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(delay), execute: work)
                }
                var current = true, done = false, posted = false, hit = false
                var barrier = "", changed = ""
                var checks = 0
                func valid() -> Bool {
                    guard browser.isActive, let active = EditorCaret.focused(pid: pid) else { return false }
                    return CFEqual(active, field)
                }
                guard valid() else { return XCTFail("Chrome fixture lost focus") }
                // Inject after all AX reads, with an unchanged input revision.
                // The provider can still apply the original range or decline it.
                if scenario.hasPrefix("last-") {
                    let accepted = caret.writeRange("привіт", validate: valid, authorize: { true }, isCurrent: {
                        checks += 1
                        if checks == 2 { changed = command(String(scenario.dropFirst(5))) }
                        return true
                    })
                    XCTAssertFalse(changed.isEmpty)
                    RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.2))
                    let result = command()
                    print(kind, scenario, changed, "AX accepted", accepted, "final", result)
                    switch scenario {
                    case "last-rewrite":
                        XCTAssertEqual(changed, "planet,ghsdbn,a,6,6")
                        if result.hasPrefix("привіт,") {
                            let restored = command("undo")
                            print(kind, "stale range Undo", restored)
                            XCTAssertTrue(restored.hasPrefix("planet,ghsdbn,a,"), restored)
                        }
                        XCTAssertEqual(result, "planet,ghsdbn,a,6,6", kind)
                    case "last-other": XCTAssertEqual(result, "ghsdbn,ghsdbn,b,6,6")
                    case "last-middle": XCTAssertTrue(["ghsdbn,ghsdbn,a,4,4", "привіт,ghsdbn,a,4,4"].contains(result))
                    default: XCTAssertTrue(["ghsdbng,ghsdbn,a,7,7", "привітg,ghsdbn,a,7,7"].contains(result))
                    }
                    continue
                }
                replacer.replaceLastToken(reason: manual ? "manual" : "auto", caret: caret, with: "привіт",
                    isCurrent: { current }, isStillValid: {
                        guard valid() else { return false }
                        if scenario == "g" && !hit {
                            let state = command()
                            if state.hasSuffix(",a,0,6") || state.hasSuffix(",a,6,0") {
                                barrier = state
                                current = false
                                hit = true
                                changed = command("g")
                            }
                        }
                        return true
                    }, authorizeWrite: {
                        barrier = command()
                        if !normal {
                            hit = true
                            changed = command(scenario)
                            if scenario == "g" { current = false }
                        }
                        return browser.isActive
                    }, didAbandon: { done = true }, didPost: { done = true; posted = true })
                let deadline = Date(timeIntervalSinceNow: 0.6)
                while !done && Date() < deadline {
                    RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.005))
                }
                RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.15))
                let result = command()
                print("CHROME", kind, scenario, "barrier", barrier, "changed", changed, "final", result, "posted", posted)
                XCTAssertTrue(done)
                XCTAssertEqual(barrier, "\(text),ghsdbn,a,\(position),\(position)")
                if normal {
                    let corrected = text.replacingOccurrences(of: "ghsdbn", with: "привіт")
                    XCTAssertEqual(result, "\(corrected),ghsdbn,a,\(position),\(position)")
                    XCTAssertTrue(posted, "\(kind) \(scenario)")
                    XCTAssertTrue(command("undo").hasPrefix("\(text),ghsdbn,a,"))
                } else {
                    XCTAssertTrue(hit)
                    XCTAssertFalse(posted)
                    XCTAssertEqual(result, scenario == "g" ? "ghsdbng,ghsdbn,a,7,7" : changed)
                }
            }
        }
    }
}
