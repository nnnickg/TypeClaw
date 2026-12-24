import ApplicationServices
import XCTest
@testable import TypeClawKit

final class FocusLookupTests: XCTestCase {
    typealias Failure = LayoutTrace.FocusFailure
    typealias Reading = Result<Int, Failure>
    private let missing = Reading.failure(.lookup(AXError.noValue.rawValue))
    private let busy = Reading.failure(.lookup(AXError.cannotComplete.rawValue))

    private func resolve(
        _ primary: Reading, recovering: Bool = false, reread: Reading? = nil,
        system: [Reading] = [], owner: pid_t? = 42,
        foreground: [Bool] = [true, true], invalid: Failure? = nil
    ) -> Reading {
        var reads = system.makeIterator()
        var checks = foreground.makeIterator()
        var comparisons = 0
        let result = FocusLookup.resolve(
            app: primary, pid: 42, recovering: recovering,
            rereadApp: {
                XCTAssertTrue(recovering)
                XCTAssertNotEqual(primary, missing)
                return reread ?? primary
            },
            system: {
                guard let read = reads.next() else {
                    XCTFail("Unexpected system focus lookup")
                    return .failure(.invalidElement)
                }
                return read
            },
            owner: { _ in owner }, same: { $0 == $1 },
            foreground: { checks.next() ?? false },
            validate: { _ in
                XCTAssertEqual(owner, 42)
                return invalid
            },
            report: { status, _, _ in
                XCTAssertEqual(primary, .failure(.lookup(status)))
                comparisons += 1
            }
        )
        XCTAssertNil(reads.next())
        XCTAssertEqual(comparisons, primary == missing || primary == busy ? 1 : 0)
        return result
    }

    func testUnsupportedEnabledRequiresWritableSelectedText() {
        XCTAssertTrue(FocusLookup.acceptsEnabledState(.attributeUnsupported, value: nil, canReplaceSelection: true))
        XCTAssertFalse(FocusLookup.acceptsEnabledState(.attributeUnsupported, value: nil, canReplaceSelection: false))
        XCTAssertFalse(FocusLookup.acceptsEnabledState(.attributeUnsupported, value: kCFBooleanFalse,
                                                       canReplaceSelection: true))
    }

    func testWritableTextCannotOverrideDisabledOrIndeterminateState() {
        func unexpectedProbe() -> Bool {
            XCTFail("Only an unsupported AXEnabled may probe selected text")
            return true
        }
        XCTAssertTrue(FocusLookup.acceptsEnabledState(.success, value: kCFBooleanTrue,
                                                      canReplaceSelection: unexpectedProbe()))
        for (status, raw) in [
            (AXError.success, kCFBooleanFalse), (.success, nil), (.success, NSNumber(value: 1)),
            (.noValue, nil), (.cannotComplete, nil), (.invalidUIElement, nil)
        ] as [(AXError, CFTypeRef?)] {
            XCTAssertFalse(FocusLookup.acceptsEnabledState(status, value: raw,
                                                           canReplaceSelection: unexpectedProbe()))
        }
    }

    func testNewlyExposedPrimaryFocusRequiresCurrentPolicy() {
        XCTAssertEqual(resolve(.success(7), recovering: true, invalid: .policyPending), .failure(.policyPending))
        XCTAssertEqual(resolve(.success(7), recovering: true, owner: 77), .failure(.wrongOwner))
        XCTAssertEqual(resolve(.success(7), recovering: true, foreground: [false]), .failure(.frontmostChanged))
        XCTAssertEqual(resolve(.success(7), recovering: true, invalid: .secureField), .failure(.secureField))
        XCTAssertEqual(resolve(.success(7), recovering: true), .success(7))
    }

    func testRecoveredPrimaryCannotChangeDuringValidationOrFallThroughToSystem() {
        XCTAssertEqual(resolve(.success(7), recovering: true, reread: .success(8)), .failure(.focusChanged))
        XCTAssertEqual(resolve(.success(7), recovering: true, reread: missing), missing)
        XCTAssertEqual(resolve(.success(7), recovering: true, foreground: [true, false]), .failure(.frontmostChanged))
        XCTAssertEqual(resolve(missing, recovering: true, system: [.success(7), .success(7)]), .success(7))
    }

    func testBusyConfirmationCanOnlyVerifyTheSameAlreadyValidatedField() {
        XCTAssertEqual(resolve(.success(7), recovering: true, reread: busy, system: [.success(7)]), .success(7))
        XCTAssertEqual(resolve(.success(7), recovering: true, reread: busy, system: [.success(8)]), .failure(.focusChanged))
        XCTAssertEqual(resolve(.success(7), recovering: true, reread: busy, system: [busy]), busy)
        XCTAssertEqual(resolve(.success(7), recovering: true, reread: busy, system: [.success(7)],
                               foreground: [true, false]), .failure(.frontmostChanged))
        XCTAssertEqual(resolve(.success(7), recovering: true, reread: busy, invalid: .secureField), .failure(.secureField))
        XCTAssertEqual(resolve(.success(7), recovering: true, reread: busy, invalid: .policyPending), .failure(.policyPending))
        XCTAssertEqual(resolve(missing, system: [.success(7), busy]), busy)
    }

    func testAccessibilityFlagRequiresReadbackAndNeverTogglesAnActiveFlag() {
        for (initial, writable, later, expectedWrites, ready) in [
            (nil, true, true, 0, false), (true, true, false, 0, true),
            (false, false, true, 0, false), (false, true, false, 1, false),
            (false, true, true, 1, true)
        ] as [(Bool?, Bool, Bool, Int, Bool)] {
            var writes = 0
            let result = AccessibilityActivation.requestFlag(
                read: { writes == 0 ? initial : later }, writable: { writable }, enable: { writes += 1 })
            XCTAssertEqual(result, ready)
            XCTAssertEqual(writes, expectedWrites)
        }
    }

    func testOnlyTransientAppLookupFailuresCanConsultSystemFocus() {
        XCTAssertEqual(resolve(.success(7)), .success(7))
        for failure in [Failure.lookup(AXError.apiDisabled.rawValue), .untrusted, .invalidElement,
                        .secureField, .secureInput, .subrole(AXError.noValue.rawValue)] {
            XCTAssertEqual(resolve(.failure(failure)), .failure(failure))
        }
        XCTAssertEqual(resolve(missing, system: [missing]), missing)
        XCTAssertEqual(resolve(missing, system: [.success(7), missing]), missing)
    }

    func testBusyAppCanRecoverOnlyTheSameVerifiedEditor() {
        let stable: [Reading] = [.success(7), .success(7)]
        XCTAssertEqual(resolve(busy, system: stable), .success(7))
        XCTAssertEqual(resolve(busy, recovering: true, system: stable), .success(7))
        XCTAssertEqual(resolve(busy, system: [busy]), busy)
        XCTAssertEqual(resolve(busy, system: [.success(7), missing]), missing)
        XCTAssertEqual(resolve(busy, system: [.success(7), .success(8)]), .failure(.focusChanged))
        XCTAssertEqual(resolve(busy, system: stable, foreground: [true, false]), .failure(.frontmostChanged))
        XCTAssertEqual(resolve(busy, system: [.success(7)], owner: 12), .failure(.wrongOwner))
        for failure in [Failure.policyPending, .notFocused, .noEditableRange, .secureInput,
                        .secureField, .subrole(AXError.cannotComplete.rawValue)] {
            XCTAssertEqual(resolve(busy, system: [.success(7)], invalid: failure), .failure(failure))
        }
    }

    func testRequiresStableForegroundOwnerAndIdentity() {
        let stable: [Reading] = [.success(7), .success(7)]
        XCTAssertEqual(resolve(missing, system: stable), .success(7))
        XCTAssertEqual(resolve(missing, foreground: [false]), .failure(.frontmostChanged))
        XCTAssertEqual(resolve(missing, system: stable, foreground: [true, false]), .failure(.frontmostChanged))
        XCTAssertEqual(resolve(missing, system: [.success(7), .success(8)]), .failure(.focusChanged))
        XCTAssertEqual(resolve(missing, system: [.success(7)], owner: 77), .failure(.wrongOwner))
        XCTAssertEqual(resolve(missing, system: [.success(7)], owner: nil), .failure(.wrongOwner))
    }

    func testUnsafeEditorsNeverAuthorizeRecovery() {
        for failure in [Failure.notFocused, .disabledEditor, .notEditor, .secureField, .noEditableRange,
                        .secureInput, .policyPending, .subrole(AXError.cannotComplete.rawValue)] {
            XCTAssertEqual(resolve(missing, system: [.success(7)], invalid: failure), .failure(failure))
        }
    }

    func testOptInComparisonLogStartsWithProcessIdentityAndReportsBothFailures() {
        var lines: [String] = []
        let trace = LayoutTrace { lines.append($0) }
        for _ in 0..<3 {
            trace.beginLookup(frontmost: 42, bundle: "org.example.Editor", queryPID: 42)
            trace.compareSystem(appStatus: AXError.noValue.rawValue, owner: nil, failure: .lookup(AXError.noValue.rawValue))
        }
        trace.compareSystem(appStatus: AXError.noValue.rawValue, owner: 42, failure: nil)
        trace.compareSystem(appStatus: AXError.cannotComplete.rawValue, owner: 42, failure: nil)
        trace.beginLookup(frontmost: 43, bundle: nil, queryPID: 42)
        XCTAssertEqual(lines, [
            "frontmost_pid=42 frontmost_bundle=org.example.Editor query_pid=42",
            "app_ax=no_value app_status=-25212 system_pid=0 system_ax=lookup_failed ax_status=-25212",
            "app_ax=no_value app_status=-25212 system_pid=42 system_ax=verified",
            "app_ax=cannot_complete app_status=-25204 system_pid=42 system_ax=verified",
            "frontmost_pid=43 frontmost_bundle=unknown query_pid=42",
        ])
    }
}
