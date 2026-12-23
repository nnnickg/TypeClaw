import ApplicationServices
import XCTest
@testable import TypeClawKit

final class AccessibilityActivationTests: XCTestCase {
    typealias Activation = AccessibilityActivation
    typealias Reading = Result<pid_t?, LayoutTrace.FocusFailure>
    private let missing = Reading.failure(.lookup(AXError.noValue.rawValue))

    private func probe(_ step: Activation.Step, _ readings: [Reading], framework: Bool = true,
                       flags: [String] = []) -> Activation.Outcome {
        var reads = readings.makeIterator()
        var requests: [String] = []
        var scopes: [Bool] = []
        let result = Activation.probe(step, focus: { system in
            scopes.append(system)
            return reads.next() ?? .failure(.invalidElement)
        }, supportsEnhanced: { framework }, request: {
            requests.append($0)
            return true
        }, pid: 42)
        XCTAssertEqual(scopes, Array([false, true].prefix(readings.count)))
        XCTAssertEqual(requests, flags)
        return result
    }

    func testDelayedTreeRequestsEachFlagOnceThenOnlyReadsFocus() {
        let check = Activation.Step.enhanced(manualEnabled: true)
        XCTAssertEqual(probe(.manual, [], flags: ["AXManualAccessibility"]), .next(check))
        XCTAssertEqual(probe(check, [missing, missing], flags: ["AXEnhancedUserInterface"]), .next(.poll))
        XCTAssertEqual(probe(.poll, [missing, missing]), .next(.poll))
        XCTAssertEqual(probe(.poll, [missing, .success(42)]), .refresh)
        XCTAssertEqual(probe(.poll, [.success(42)]), .refresh)
    }

    func testNeverRequestEnhancedForVisibleTransientForeignOrUnqualifiedFocus() {
        let check = Activation.Step.enhanced(manualEnabled: false)
        XCTAssertEqual(probe(check, [.success(42)]), .refresh)
        XCTAssertEqual(probe(check, [missing, .success(42)]), .refresh)
        XCTAssertEqual(probe(check, [missing, .success(9)]), .next(check))
        let busy = Reading.failure(.lookup(AXError.cannotComplete.rawValue))
        XCTAssertEqual(probe(check, [busy, .success(42)]), .refresh)
        XCTAssertEqual(probe(check, [busy, .success(9)]), .next(check))
        XCTAssertEqual(probe(check, [busy, missing]), .next(check))
        XCTAssertEqual(probe(check, [busy, busy]), .next(check))
        XCTAssertEqual(probe(check, [missing, busy]), .next(check))
        XCTAssertEqual(probe(check, [missing, .failure(.invalidElement)]), .stop)
        XCTAssertEqual(probe(check, [missing, missing], framework: false), .stop)
        XCTAssertEqual(probe(.enhanced(manualEnabled: true), [missing, missing], framework: false), .next(.poll))
    }

    func testSystemFallbackRequiresVerificationForTheRestOfTheActivation() {
        let activation = Activation()
        XCTAssertFalse(activation.requiresVerifiedFocus)
        activation.recordFallback()
        activation.stopProbing()
        XCTAssertTrue(activation.requiresVerifiedFocus)
        activation.reset()
        XCTAssertFalse(activation.requiresVerifiedFocus)
    }

    func testLateFocusWithoutObserverRefreshesOnceOnMainThread() {
        let activation = Activation()
        let ready = expectation(description: "editor published silently")
        let steps = [Activation.Step.manual, .enhanced(manualEnabled: true), .poll, .poll]
        var index = 0
        activation.run(delays: [0, 0, 0, 0], probe: { step in
            XCTAssertFalse(Thread.isMainThread)
            XCTAssertEqual(step, steps[index])
            index += 1
            return index == steps.count ? .refresh : .next(steps[index])
        }, refresh: {
            XCTAssertTrue(Thread.isMainThread)
            ready.fulfill()
        })
        wait(for: [ready], timeout: 2)
        // No event-tap lookup saw noValue. The worker detected it independently.
        XCTAssertTrue(activation.requiresVerifiedFocus)
    }

    func testMissingProviderStopsAfterBudget() {
        let activation = Activation()
        let last = expectation(description: "last allowed probe")
        let extra = expectation(description: "unbounded polling")
        extra.isInverted = true
        var count = 0
        activation.run(delays: [0, 0], probe: { _ in
            count += 1
            if count == 2 { last.fulfill() }
            if count > 2 { extra.fulfill() }
            return .next(.poll)
        }, refresh: { XCTFail("missing field cannot be ready") })
        wait(for: [last], timeout: 2)
        wait(for: [extra], timeout: 0.1)
    }

    func testCancelledActivationCannotRefreshPreviousApp() {
        let activation = Activation()
        let started = expectation(description: "in flight")
        let release = DispatchSemaphore(value: 0)
        let current = expectation(description: "new activation")
        activation.run(delays: [0], probe: { _ in
            started.fulfill()
            _ = release.wait(timeout: .now() + 3)
            return .refresh
        }, refresh: { XCTFail("delivered stale focus") })
        wait(for: [started], timeout: 2)
        activation.reset()
        release.signal()
        activation.run(delays: [0], probe: { _ in .refresh }, refresh: { current.fulfill() })
        wait(for: [current], timeout: 2)
    }
}
