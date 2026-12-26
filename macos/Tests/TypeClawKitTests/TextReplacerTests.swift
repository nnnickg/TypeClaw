import XCTest
@testable import TypeClawKit

final class TextReplacerTests: XCTestCase {
    func testSuccessfulReplacementValidatesBeforeAndAfterSelection() {
        let poster = EventPoster()
        var validationCount = 0
        var didPost = false
        var didAbandon = false
        let replacer = immediateReplacer(poster: poster)

        replacer.replace(
            reason: "test",
            range: poster,
            with: "тест",
            isStillValid: {
                validationCount += 1
                return true
            },
            didAbandon: { didAbandon = true },
            didPost: { didPost = true }
        )

        XCTAssertEqual(validationCount, 5)
        XCTAssertEqual(poster.selections, 1)
        XCTAssertEqual(poster.postedText, ["тест"])
        XCTAssertTrue(didPost)
        XCTAssertFalse(didAbandon)
    }

    func testFocusInvalidationAfterSelectionAbandonsBeforeInsertion() {
        let poster = EventPoster()
        var validationCount = 0
        var didPost = false
        var didAbandon = false
        let replacer = immediateReplacer(poster: poster)

        replacer.replace(
            reason: "test",
            range: poster,
            with: "тест",
            isStillValid: {
                validationCount += 1
                return validationCount == 1
            },
            didAbandon: { didAbandon = true },
            didPost: { didPost = true }
        )

        XCTAssertEqual(poster.selections, 1)
        XCTAssertTrue(poster.postedText.isEmpty)
        XCTAssertEqual(poster.cancellations, 0)
        XCTAssertFalse(didPost)
        XCTAssertTrue(didAbandon)
    }

    func testEventCreationFailureAbandonsTransaction() {
        let poster = EventPoster()
        poster.unicodeResult = false
        var didPost = false
        var didAbandon = false
        let replacer = immediateReplacer(poster: poster)

        replacer.replace(
            reason: "test",
            range: poster,
            with: "тест",
            isStillValid: { true },
            didAbandon: { didAbandon = true },
            didPost: { didPost = true }
        )

        XCTAssertEqual(poster.cancellations, 1)
        XCTAssertFalse(didPost)
        XCTAssertTrue(didAbandon)
    }

    func testSelectionFailurePreventsUnicodeInsertion() {
        let poster = EventPoster()
        poster.selectionResult = false
        var didAbandon = false
        let replacer = immediateReplacer(poster: poster)

        replacer.replace(
            reason: "test",
            range: poster,
            with: "тест",
            isStillValid: { true },
            didAbandon: { didAbandon = true }
        )

        XCTAssertTrue(poster.postedText.isEmpty)
        XCTAssertTrue(didAbandon)
    }

    func testInvalidRequestNeverSelectsOrSchedulesWork() {
        let poster = EventPoster()
        var scheduled: DispatchWorkItem?
        let replacer = TypeClawTextReplacer(
            poster: poster,
            scheduler: { _, item in scheduled = item }
        )

        replacer.replace(
            reason: "test",
            range: poster,
            with: "тест",
            isStillValid: { false }
        )
        XCTAssertNil(scheduled)

        XCTAssertTrue(poster.selections == 0)
        XCTAssertTrue(poster.postedText.isEmpty)
    }

    func testDelayedEditorAcknowledgmentsNeverRepeatWrites() {
        let editor = EventPoster()
        editor.selectionReads = [.pending, .pending, .confirmed]
        editor.insertionReads = [.pending, .confirmed]
        editor.needsRestoration = true
        editor.restorationReads = [.pending, .confirmed]
        var queue: [DispatchWorkItem] = []
        var switches = 0
        var submissions = 0
        let replacer = TypeClawTextReplacer(poster: editor, scheduler: { _, item in queue.append(item) })
        replacer.replace(reason: "test", range: editor, with: "зщке",
                         isStillValid: { true }, authorizeWrite: { submissions += 1; return true },
                         didPost: { switches += 1 })
        while !queue.isEmpty {
            XCTAssertEqual(switches, 0)
            queue.removeFirst().perform()
            if !editor.selectionReads.isEmpty { XCTAssertTrue(editor.postedText.isEmpty) }
        }
        XCTAssertEqual(submissions, 1)
        XCTAssertEqual(editor.selections, 1)
        XCTAssertEqual(editor.postedText, ["зщке"])
        XCTAssertEqual(editor.restores, 1)
        XCTAssertTrue(editor.restorationReads.isEmpty)
        XCTAssertEqual(switches, 1)
    }

    func testChangedOrUnconfirmedSelectionNeverPosts() {
        for reads in [[EditReadback.pending, .invalid], Array(repeating: .pending, count: 12)] {
            let editor = EventPoster()
            editor.selectionReads = reads
            var failed = false
            immediateReplacer(poster: editor).replace(
                reason: "test", range: editor, with: "зщке", isStillValid: { true },
                didAbandon: { failed = true }, didPost: { XCTFail("switched") })
            XCTAssertTrue(failed)
            XCTAssertEqual(editor.selections, 1)
            XCTAssertTrue(editor.postedText.isEmpty)
        }
    }

    func testPartialInsertionAndCaretMismatchNeverSwitch() {
        for badInsertion in [true, false] {
            let editor = EventPoster()
            editor.insertionReads = [.pending, badInsertion ? .invalid : .confirmed]
            editor.needsRestoration = true
            editor.restorationReads = [.invalid]
            var failed = false
            immediateReplacer(poster: editor).replace(
                reason: "test", range: editor, with: "зщке", isStillValid: { true },
                didAbandon: { failed = true }, didPost: { XCTFail("switched") })
            XCTAssertTrue(failed)
            XCTAssertEqual(editor.postedText, ["зщке"])
            XCTAssertEqual(editor.restores, badInsertion ? 0 : 1)
        }
    }

    func testCaretMovedDuringMatchingContentReadInvalidatesSelection() {
        let selected = CFRange(location: 2, length: 4)
        let end = CFRange(location: 6, length: 0)
        var current = selected
        let result = EditorCaret.readback(from: end, "port", to: selected, "port",
            selection: { current }, content: {
                current = end
                return ArraySlice("port".utf16)
            })
        XCTAssertEqual(result, .invalid)
    }

    func testInsertionBetweenSelectionAndTextReadsRequiresExactNewCaretAndWord() {
        let selected = CFRange(location: 2, length: 4)
        let end = CFRange(location: 6, length: 0)
        for (word, range, accepted) in [("зщке", end, true), ("зщке", selected, false),
                                        ("зщке", CFRange(location: 5, length: 0), false),
                                        ("зщк?", end, false), ("portзщке", end, false)] {
            var reads = [selected, range]
            let state = EditorCaret.readback(from: selected, "port", to: end, "зщке",
                                             selection: { reads.removeFirst() },
                                             content: { ArraySlice(word.utf16) })
            XCTAssertEqual(state, accepted ? .confirmed : .invalid)
        }
    }

    func testOnlyAnExactWriteWithAStableNewSuffixConfirms() {
        let suffix = CFRange(location: 5, length: 1)
        let before = Array("abcde".utf16)
        func observe(_ value: String, _ last: CFRange, _ total: Int = 6, changed: String? = nil) -> EditReadback {
            var values = [value, changed ?? value]
            var ranges = [suffix, last]
            var counts = [6, total]
            return EditorCaret.completionState(before: before, replacement: "ABCDE", radius: 129,
                selection: { ranges.removeFirst() }, count: { counts.removeFirst() },
                read: { _ in values.removeFirst() })
        }
        XCTAssertEqual(observe("ABCDEF", suffix), .confirmed)
        XCTAssertEqual(observe("ABCDxF", suffix), .invalid)
        XCTAssertEqual(observe("ABCDEF", suffix, changed: "ABCXEF"), .invalid)
        XCTAssertEqual(observe("ABCDEF", suffix, 7), .invalid)
        XCTAssertEqual(observe("ABCDEF", CFRange(location: 5, length: 0)), .invalid)
        XCTAssertEqual(observe("ABCDEF", CFRange(location: 4, length: 1)), .invalid)
        XCTAssertEqual(observe("ABCDEF", CFRange(location: 5, length: 2)), .invalid)
    }

    func testReadyInsertionCommitsBeforeNextKeyCancelsPendingWork() {
        let editor = EventPoster()
        var queue: [DispatchWorkItem] = []
        var switches = 0
        let replacer = TypeClawTextReplacer(poster: editor, scheduler: { _, item in queue.append(item) })
        replacer.replace(reason: "test", range: editor, with: "зщке", isStillValid: { true },
                         didPost: { switches += 1 })
        XCTAssertTrue(queue.isEmpty)
        replacer.cancelPending(reason: "newInput")
        XCTAssertEqual(editor.postedText, ["зщке"])
        XCTAssertEqual(switches, 1)
        XCTAssertTrue(queue.isEmpty)
    }

    func testNewInputCancelsDelayedSelectionOrInsertion() {
        for pendingSelection in [true, false] {
            let editor = EventPoster()
            if pendingSelection { editor.selectionReads = [.pending, .confirmed] }
            else { editor.insertionReads = [.pending, .confirmed] }
            var queue: [DispatchWorkItem] = []
            let replacer = TypeClawTextReplacer(poster: editor, scheduler: { _, item in queue.append(item) })
            replacer.replace(reason: "test", range: editor, with: "зщке", isStillValid: { true },
                             didPost: { XCTFail("stale switch") })
            XCTAssertEqual(queue.count, 1)
            replacer.cancelPending(reason: "newInput")
            replacer.cancelPending(reason: "newInput")
            while !queue.isEmpty { queue.removeFirst().perform() }
            XCTAssertEqual(editor.postedText.count, pendingSelection ? 0 : 1)
            XCTAssertEqual(editor.cancellations, pendingSelection ? 1 : 0)
        }
    }

    func testCancellationDoesNotTouchAnotherFieldOrUserSelection() {
        for sameField in [false, true] {
            let editor = EventPoster()
            editor.selectionReads = [.pending]
            var valid = true
            var queue: [DispatchWorkItem] = []
            let replacer = TypeClawTextReplacer(poster: editor, scheduler: { _, item in queue.append(item) })
            replacer.replace(reason: "test", range: editor, with: "test", isStillValid: { valid })
            valid = sameField
            editor.ownsRange = !sameField
            replacer.cancelPending(reason: "newInput")
            queue.forEach { $0.perform() }
            XCTAssertEqual(editor.cancellations, 0)
            XCTAssertTrue(editor.postedText.isEmpty)
        }
    }

    func testNewInputAtTheLastMutationCheckPreventsStaleWritesAndCleanup() {
        for stage in ["select", "post", "restore"] {
            let input = InputDelivery()
            let initial = input.revision
            let editor = EventPoster()
            editor.needsRestoration = true
            var submissions = 0
            let sent = expectation(description: stage)
            editor.beforeMutation = { operation in
                if operation == stage {
                    input.submit(TapInput(type: .keyDown, keyCode: 0, flags: [])) { _ in sent.fulfill() }
                }
            }
            immediateReplacer(poster: editor).replace(
                reason: "test", range: editor, with: "test",
                isCurrent: { input.revision == initial }, isStillValid: { true },
                authorizeWrite: { submissions += 1; return true },
                didPost: { XCTFail("switched after stale \(stage)") })
            wait(for: [sent], timeout: 1)
            XCTAssertEqual(submissions, editor.postedText.count)
            XCTAssertEqual(editor.selections, stage == "select" ? 0 : 1)
            XCTAssertEqual(editor.postedText.count, stage == "restore" ? 1 : 0)
            XCTAssertEqual(editor.restores, 0)
            XCTAssertEqual(editor.cancellations, 0)
        }
    }

    func testReentrantCancellationBeforeFirstSelection() {
        let editor = EventPoster()
        let replacer = immediateReplacer(poster: editor)
        editor.beforeMutation = { [weak replacer] _ in replacer?.cancelPending(reason: "focus") }
        replacer.replace(reason: "test", range: editor, with: "test", isStillValid: { true })
        XCTAssertEqual(editor.selections, 0)
        XCTAssertTrue(editor.postedText.isEmpty)
    }

    func testNewTransactionDuringCleanupOwnsItsSelection() {
        let editor = EventPoster()
        editor.selectionReads = [.pending, .pending]
        let replacer = TypeClawTextReplacer(poster: editor, scheduler: { _, _ in })
        replacer.replace(reason: "old", range: editor, with: "test", isStillValid: { true })
        editor.duringCleanup = { [weak editor] in
            guard let editor else { return }
            editor.duringCleanup = nil
            replacer.replace(reason: "fresh", range: editor, with: "test", isStillValid: { true })
        }
        replacer.cancelPending(reason: "timeout")
        XCTAssertEqual(editor.selections, 2)
        XCTAssertEqual(editor.cancellations, 0)
        replacer.cancelPending(reason: "timeout")
        XCTAssertEqual(editor.cancellations, 1)
    }

    func testStaleCancellationCannotCollapseEvenTheSameReselectedRange() {
        for sameRange in [false, true] {
            let delivery = InputDelivery()
            let initial = delivery.revision
            let editor = EventPoster()
            editor.selectionReads = [.pending]
            var retry: DispatchWorkItem?
            let replacer = TypeClawTextReplacer(poster: editor, scheduler: { _, item in retry = item })
            replacer.replace(reason: "test", range: editor, with: "test",
                             isCurrent: { delivery.revision == initial }, isStillValid: { true },
                             didPost: { XCTFail("stale switch") })
            XCTAssertEqual(editor.selections, 1)
            let click = expectation(description: "click delivered on main")
            var readStarted = false
            editor.duringCleanup = { [weak editor] in
                readStarted = true
                let sent = DispatchSemaphore(value: 0)
                DispatchQueue.global().async {
                    delivery.submit(TapInput(type: .leftMouseDown, keyCode: 0, flags: [])) { _ in
                        click.fulfill()
                    }
                    sent.signal()
                }
                XCTAssertEqual(sent.wait(timeout: .now() + 1), .success)
                editor?.ownsRange = sameRange
            }
            replacer.cancelPending(reason: "timeout")
            retry?.perform()
            XCTAssertTrue(readStarted)
            wait(for: [click], timeout: 2)
            XCTAssertEqual(editor.cancellations, 0)
            XCTAssertTrue(editor.postedText.isEmpty)
        }
    }

    func testSharedEditContract() throws {
        let root = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
        let file = root.appendingPathComponent("docs/edit-contract.tsv")
        let cases = try String(contentsOf: file, encoding: .utf8)
            .split(separator: "\n").filter { !$0.hasPrefix("#") }
        XCTAssertFalse(cases.isEmpty)
        func observations(_ field: Substring) -> [EditReadback] {
            field.map { $0 == "c" ? .confirmed : ($0 == "p" ? .pending : .invalid) }
        }
        for row in cases {
            let parts = row.split(separator: "\t")
            guard parts.count == 7 else { return XCTFail("Invalid transaction case") }
            let editor = EventPoster()
            editor.selectionReads = observations(parts[1])
            editor.insertionReads = observations(parts[2])
            editor.needsRestoration = parts[3] != "-"
            editor.restorationReads = observations(parts[3])
            var switches = 0
            var abandoned = 0
            immediateReplacer(poster: editor).replace(
                reason: "test", range: editor, with: "test", isStillValid: { true },
                didAbandon: { abandoned += 1 }, didPost: { switches += 1 })
            XCTAssertEqual(editor.selections, 1, String(parts[0]))
            XCTAssertEqual(editor.postedText.count, Int(parts[4]) ?? -1, String(parts[0]))
            XCTAssertEqual(editor.restores, Int(parts[5]) ?? -1, String(parts[0]))
            XCTAssertEqual(switches, Int(parts[6]) ?? -1, String(parts[0]))
            XCTAssertEqual(abandoned + switches, 1, String(parts[0]))
        }
    }

    private func immediateReplacer(poster: EventPoster) -> TypeClawTextReplacer {
        TypeClawTextReplacer(poster: poster, scheduler: { _, item in item.perform() })
    }
}

private final class EventPoster: TypeClawTextEventPosting, VerifiedEditRange {
    var selectionResult = true
    var unicodeResult = true
    var selections = 0
    var cancellations = 0
    var ownsRange = true
    var duringCleanup: (() -> Void)?
    var beforeMutation: ((String) -> Void)?
    var restores = 0
    var selectionReads: [EditReadback] = [.confirmed]
    var insertionReads: [EditReadback] = [.confirmed]
    var restorationReads: [EditReadback] = [.confirmed]
    var needsRestoration = false
    var postedText: [String] = []

    func selectionState() -> EditReadback { selectionReads.removeFirst() }
    func insertionState(_ text: String) -> EditReadback { insertionReads.removeFirst() }
    func restoredState(_ text: String) -> EditReadback { restorationReads.removeFirst() }
    func restore(_ text: String, ifCurrent: () -> Bool) -> Bool {
        beforeMutation?("restore")
        guard ifCurrent() else { return false }
        restores += 1
        return true
    }

    func requestSelection(ifCurrent: () -> Bool) -> Bool {
        beforeMutation?("select")
        guard ifCurrent() else { return false }
        selections += 1
        return selectionResult
    }

    func cancelSelection(ifValid: () -> Bool, ifCurrent: () -> Bool) {
        guard ifValid() else { return }
        let prior = CFRange(location: 0, length: 4)
        EditorCaret.collapseOwnedSelection(prior, selection: {
            duringCleanup?()
            return ownsRange ? prior : CFRange(location: 1, length: 2)
        }, ifCurrent: ifCurrent) { cancellations += 1 }
    }

    func postUnicode(_ text: String, ifCurrent: () -> Bool) -> Bool {
        beforeMutation?("post")
        guard ifCurrent() else { return false }
        postedText.append(text)
        return unicodeResult
    }
}
