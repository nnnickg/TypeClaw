import Carbon
import XCTest
@testable import TypeClawKit

final class AccessibilityRefreshTests: XCTestCase {
    func testInitialDiscoveryNeverRetriesRejectedFields() {
        XCTAssertTrue(AccessibilityRefresh.canDiscover(after: .notEditor))
        XCTAssertTrue(AccessibilityRefresh.canDiscover(after: .lookup(AXError.cannotComplete.rawValue)))
        XCTAssertTrue(AccessibilityRefresh.canDiscover(after: .lookup(AXError.noValue.rawValue)))
        for failure: LayoutTrace.FocusFailure in [.wrongOwner, .disabledEditor, .secureField,
            .secureInput, .notFocused, .focusChanged, .noEditableRange, .lookup(AXError.apiDisabled.rawValue)] {
            XCTAssertFalse(AccessibilityRefresh.canDiscover(after: failure))
        }
    }

    func testRediscoveryRequiresTheOriginalFieldAndSource() {
        let field = AXUIElementCreateApplication(getpid())
        let other = AXUIElementCreateSystemWide()
        let refresh = AccessibilityRefresh()
        defer { refresh.invalidate() }
        for (element, source, expected) in [(field, 1, true), (field, 2, false), (other, 1, false)] {
            refresh.request(after: 30, read: { true }, apply: { _ in XCTFail("stale refresh") })
            refresh.rememberPrefix([], field: field, source: 1)
            refresh.missedLetter(source: 1)
            let prefix = refresh.takePrefix(source: UInt64(source), field: element)
            XCTAssertEqual(prefix?.count, expected ? 1 : nil)
            XCTAssertNil(refresh.takePrefix(source: 1, field: field))
        }
    }

    func testStandaloneOptionPreservesOnlyThePendingLetterCount() {
        let refresh = AccessibilityRefresh()
        refresh.request(after: 30, read: { true }, apply: { _ in XCTFail("stale refresh") })
        defer { refresh.invalidate() }
        for key in [kVK_Option, kVK_RightOption] {
            let code = UInt16(key)
            refresh.missedLetter(source: 1)
            refresh.modifierChanged(TapInput(type: .flagsChanged, keyCode: code, flags: .maskAlternate))
            refresh.modifierChanged(TapInput(type: .flagsChanged, keyCode: code, flags: []))
            XCTAssertEqual(refresh.takePrefix(source: 1)?.count, 1)
            XCTAssertNil(refresh.takePrefix(source: 1))
            refresh.missedLetter(source: 1)
            refresh.modifierChanged(TapInput(type: .flagsChanged, keyCode: code, flags: [.maskAlternate, .maskCommand]))
            XCTAssertNil(refresh.takePrefix(source: 1))
        }
    }

    func testMissedLettersBelongToOneRefreshAndOneSource() {
        let refresh = AccessibilityRefresh()
        refresh.missedLetter(source: 1)
        XCTAssertNil(refresh.takePrefix(source: 1))
        refresh.request(after: 30, read: { true }, apply: { _ in XCTFail("stale refresh") })
        defer { refresh.invalidate() }
        refresh.missedLetter(source: 1)
        XCTAssertNil(refresh.takePrefix(source: 2))
        refresh.missedLetter(source: 1)
        refresh.missedLetter(source: 1)
        XCTAssertEqual(refresh.takePrefix(source: 1)?.count, 2)
        XCTAssertNil(refresh.takePrefix(source: 1))
        refresh.missedLetter(source: 1)
        refresh.discardPrefix()
        XCTAssertNil(refresh.takePrefix(source: 1))
        refresh.missedLetter(source: 1)
        refresh.invalidate()
        XCTAssertNil(refresh.takePrefix(source: 1))
    }

    func testMissedActivationOrLostContextRecoversWithoutAnotherAppSwitch() {
        for pending in [false, true] {
            XCTAssertTrue(AccessibilityRefresh.needsActivation(
                frontmost: 2, observed: 1, hasContext: true, refreshing: pending
            ))
            XCTAssertEqual(AccessibilityRefresh.needsActivation(
                frontmost: 2, observed: 2, hasContext: false, refreshing: pending
            ), !pending)
            // A resolved policy can deliberately exclude the current field.
            XCTAssertFalse(AccessibilityRefresh.needsActivation(
                frontmost: 2, observed: 2, hasContext: true, refreshing: pending
            ))
        }
    }

    func testSlowSnapshotsStillApplyAndTheNextFocusRefreshesImmediately() {
        let refresh = AccessibilityRefresh()
        for field in 1...4 {
            let installed = expectation(description: "current focus")
            refresh.request(after: 0) {
                XCTAssertFalse(Thread.isMainThread)
                if field <= 3 { Thread.sleep(forTimeInterval: 0.025) }
                return field
            } apply: { result in
                XCTAssertTrue(Thread.isMainThread)
                XCTAssertEqual(result, field)
                XCTAssertFalse(refresh.isPending)
                installed.fulfill()
            }
            XCTAssertTrue(refresh.isPending)
            wait(for: [installed], timeout: 2)
        }
    }

    func testFocusBurstDropsQueuedReadsAndIgnoresAnInFlightResult() {
        let refresh = AccessibilityRefresh()
        let started = expectation(description: "first read started")
        let release = DispatchSemaphore(value: 0)
        let installed = expectation(description: "latest focus installed")
        refresh.request(after: 0) {
            started.fulfill()
            _ = release.wait(timeout: .now() + 5)
        } apply: {
            XCTFail("stale snapshot installed")
        }
        wait(for: [started], timeout: 2)
        for _ in 0..<20 {
            refresh.request(after: 0) {
                XCTFail("superseded read reached the provider")
            } apply: {
                XCTFail("superseded snapshot installed")
            }
        }
        refresh.request(after: 0) { 42 } apply: { result in
            XCTAssertEqual(result, 42)
            installed.fulfill()
        }
        release.signal()
        wait(for: [installed], timeout: 2)
        XCTAssertFalse(refresh.isPending)
    }

    func testObserverTeardownDiscardsACompletedReadBeforeDelivery() {
        let refresh = AccessibilityRefresh()
        let read = DispatchSemaphore(value: 0)
        let delivered = expectation(description: "detached observer")
        delivered.isInverted = true
        refresh.request(after: 0) {
            read.signal()
        } apply: {
            delivered.fulfill()
        }
        XCTAssertEqual(read.wait(timeout: .now() + 2), .success)
        refresh.invalidate()
        XCTAssertFalse(refresh.isPending)
        wait(for: [delivered], timeout: 0.1)
    }
}
