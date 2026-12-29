import Carbon
import XCTest
@testable import TypeClawKit

final class InputDeliveryTests: XCTestCase {
    private let key = TapInput(type: .keyDown, keyCode: 0, flags: [])

    func testOnlyOnePhysicalOptionKeyCanCompleteATap() {
        func option(_ key: Int, _ flags: CGEventFlags) -> TapInput {
            TapInput(type: .flagsChanged, keyCode: UInt16(key), flags: flags)
        }
        let left = kVK_Option
        let right = kVK_RightOption
        var tap = StandaloneOption()
        for (first, second) in [(left, right), (right, left)] {
            for (early, last) in [(first, second), (second, first)] {
                XCTAssertEqual(tap.observe(option(first, .maskAlternate)), .pressed)
                XCTAssertEqual(tap.observe(option(second, .maskAlternate)), .canceled)
                // Releasing the first key still leaves the aggregate flag set.
                XCTAssertEqual(tap.observe(option(early, .maskAlternate)), .canceled)
                XCTAssertEqual(tap.observe(option(last, [])), .canceled)
            }
            XCTAssertEqual(tap.observe(option(first, .maskAlternate)), .pressed)
            XCTAssertEqual(tap.observe(option(second, [])), .canceled)
            XCTAssertEqual(tap.observe(option(first, .maskAlternate)), .pressed)
            XCTAssertEqual(tap.observe(option(first, [])), .released)
        }
        XCTAssertEqual(tap.observe(option(left, [.maskAlternate, .maskShift])), .canceled)
        XCTAssertEqual(tap.observe(option(left, [])), .canceled)
    }

    func testFocusBoundaryDiscardsUndeliveredInputAndAllowsFreshEvents() {
        let input = InputDelivery()
        let old = input.revision
        input.submit(key) { _ in XCTFail("crossed focus boundary") }
        XCTAssertNil(input.revision)
        XCTAssertFalse(input.invalidate())
        XCTAssertNotEqual(old, input.revision)
        let done = expectation(description: "fresh input")
        input.submit(key) { event in
            XCTAssertTrue(Thread.isMainThread)
            XCTAssertNotNil(event)
            XCTAssertNotNil(input.revision)
            done.fulfill()
        }
        wait(for: [done], timeout: 2)
        XCTAssertTrue(input.invalidate())
    }

    func testOnlyTailOfBurstCanEditAndShiftDoesNotCancelIt() {
        let input = InputDelivery()
        let done = expectation(description: "ordered main-thread events")
        var seen = [UInt16]()
        for code: UInt16 in 1...5 {
            input.submit(TapInput(type: .keyDown, keyCode: code, flags: [])) { event in
                seen.append(event!.keyCode)
                XCTAssertEqual(input.revision != nil, code == 5)
            }
        }
        input.submit(TapInput(type: .flagsChanged, keyCode: UInt16(kVK_Shift), flags: .maskShift)) { _ in
            XCTAssertNotNil(input.revision)
            done.fulfill()
        }
        wait(for: [done], timeout: 2)
        XCTAssertEqual(seen, [1, 2, 3, 4, 5])
    }

    func testDeliveredKeysKeepTheirArrivalTimesWhenMainIsBacklogged() {
        let input = InputDelivery()
        let done = expectation(description: "both keys delivered")
        done.expectedFulfillmentCount = 2
        var times = [UInt64]()
        let start = DispatchTime.now().uptimeNanoseconds
        input.submit(key) { event in
            times.append(event!.receivedAt)
            done.fulfill()
        }
        let boundary = DispatchTime.now().uptimeNanoseconds
        input.submit(key) { event in
            times.append(event!.receivedAt)
            done.fulfill()
        }
        wait(for: [done], timeout: 1)
        XCTAssertGreaterThanOrEqual(times[0], start)
        XCTAssertLessThanOrEqual(times[0], boundary)
        XCTAssertGreaterThanOrEqual(times[1], boundary)
    }

    func testOverflowCancelsOldBurstOnceThenAcceptsNewInput() {
        let input = InputDelivery()
        let done = expectation(description: "reset")
        let old = input.revision
        for _ in 0..<100 {
            input.submit(key) { event in
                XCTAssertNil(event)
                XCTAssertNotEqual(input.revision, old)
                done.fulfill()
            }
        }
        wait(for: [done], timeout: 2)
        let fresh = expectation(description: "next input")
        input.submit(key) { event in
            XCTAssertNotNil(event)
            fresh.fulfill()
        }
        wait(for: [fresh], timeout: 2)
    }

    func testExpiredBurstDoesNotDiscardFreshInputBehindIt() {
        let input = InputDelivery()
        let done = expectation(description: "reset then two fresh observations")
        done.expectedFulfillmentCount = 3
        var delivered: [Bool] = []
        func enqueue() {
            input.submit(key) { event in
                delivered.append(event != nil)
                done.fulfill()
            }
        }
        enqueue()
        enqueue()
        Thread.sleep(forTimeInterval: 0.26)
        enqueue()
        enqueue()
        wait(for: [done], timeout: 1)
        XCTAssertEqual(delivered, [false, true, true])
        XCTAssertNotNil(input.revision)
    }

    func testFocusChangeSupersedesPendingOverflowReset() {
        let input = InputDelivery()
        for _ in 0...32 {
            input.submit(key) { _ in XCTFail("stale delivery crossed the focus boundary") }
        }
        XCTAssertFalse(input.invalidate())
        let done = expectation(description: "new field")
        input.submit(key) { event in
            XCTAssertNotNil(event)
            XCTAssertNotNil(input.revision)
            done.fulfill()
        }
        wait(for: [done], timeout: 1)
    }

    func testStalledMainThreadCannotReplayExpiredInput() {
        let input = InputDelivery()
        let reset = expectation(description: "one expiry boundary")
        for _ in 0..<3 {
            input.submit(key) { event in
                XCTAssertNil(event)
                reset.fulfill()
            }
        }
        Thread.sleep(forTimeInterval: 0.26)
        wait(for: [reset], timeout: 1)
        XCTAssertNotNil(input.revision)
    }

    func testNewInputWhileProviderIsBlockedCannotAuthorizeOldResult() {
        let input = InputDelivery()
        let worker = AccessibilityRefresh(qos: .userInitiated)
        let revision = input.revision
        let started = expectation(description: "worker started")
        let release = DispatchSemaphore(value: 0)
        let delivered = expectation(description: "keyboard still responsive")
        let returned = expectation(description: "provider returned")
        worker.request(after: 0, read: {
            XCTAssertFalse(Thread.isMainThread)
            started.fulfill()
            return release.wait(timeout: .now() + 2) == .success
        }, apply: { completed in
            XCTAssertTrue(completed)
            XCTAssertNotEqual(input.revision, revision)
            returned.fulfill()
        })
        wait(for: [started], timeout: 1)
        input.submit(key) { _ in
            delivered.fulfill()
            release.signal()
        }
        wait(for: [delivered, returned], timeout: 3, enforceOrder: true)
    }
}
