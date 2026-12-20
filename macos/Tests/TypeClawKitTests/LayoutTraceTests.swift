import XCTest
@testable import TypeClawKit

final class LayoutTraceTests: XCTestCase {
    func testFocusFailureSkipsBindingAndDoesNotMasqueradeAsNoPair() {
        var lines: [String] = []
        let trace = LayoutTrace { lines.append($0) }
        trace.record(.automatic, .focusFailed(.lookup(-25204)))
        trace.record(.manual, .focusFailed(.secureField))
        trace.record(.manual, .focused(.noPair))
        XCTAssertEqual(lines, [
            "path=automatic ax=lookup_failed ax_status=-25204 bind=skipped",
            "path=manual ax=secure_field bind=skipped",
            "path=manual ax=ready bind=no_safe_pair",
        ])
    }

    func testBindingOutcomes() {
        typealias Binding = LayoutTrace.Binding
        XCTAssertEqual(Binding.outcome(hasCurrent: false, active: 0, mapped: false, target: 0), .unavailable)
        XCTAssertEqual(Binding.outcome(hasCurrent: true, active: 0, mapped: false, target: 0), .unknown)
        XCTAssertEqual(Binding.outcome(hasCurrent: true, active: 1, mapped: false, target: 0), .missingMap)
        XCTAssertEqual(Binding.outcome(hasCurrent: true, active: 1, mapped: true, target: 0), .noPair)
        XCTAssertEqual(Binding.outcome(hasCurrent: true, active: 1, mapped: true, target: 2), .ready)
    }

    func testFastCallsAreReportedOncePerPathUntilStateChanges() {
        var lines: [String] = []
        let trace = LayoutTrace { lines.append($0) }
        for _ in 0..<50 {
            trace.record(.automatic, .cached)
            trace.engineEntry(.automatic)
        }
        trace.record(.manual, .focused(.unchanged))
        trace.engineEntry(.manual)
        trace.record(.automatic, .refreshing)
        trace.record(.automatic, .focused(.ready))
        trace.engineEntry(.automatic)
        XCTAssertEqual(lines, [
            "path=automatic ax=cached bind=cached", "path=automatic ffi=observe",
            "path=manual ax=ready bind=unchanged", "path=manual ffi=forceSwitchLayout",
            "path=automatic policy=context_pending ax=skipped bind=skipped",
            "path=automatic ax=ready bind=ready", "path=automatic ffi=observe",
        ])
        trace.reset()
        trace.record(.automatic, .focused(.ready))
        XCTAssertEqual(lines.count, 8)
    }
}
