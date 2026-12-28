# Operator Runbook

## Logs

TypeClaw logs through macOS unified logging.

```sh
log stream --predicate 'subsystem == "io.github.nnnickg.typeclaw.agent"' --style compact
log show --last 10m --predicate 'subsystem == "io.github.nnnickg.typeclaw.agent"' --style compact
```

Performance logging uses category `Performance`. Slow calls are logged by
default. To log every measured path:

```sh
TYPECLAW_PERF_LOG_ALL=1 "$HOME/Applications/TypeClaw.app/Contents/MacOS/TypeClaw"
```

Run a single agent during the diagnostic. `input.queueWait` measures delivery
from the listener to main. `processKey` covers the main handler. `ffi.observe`
measures its engine call. `accessibilitySnapshot.refresh` and
`replacement.confirmed` describe separate editor operations. Full logging changes
the workload. For key-to-visible comparisons, measure the first real letter
in a fresh, unsent composer with the agent off, enabled normally, and with the
app in `disable_bundle_ids`. On ChatGPT Desktop 26.1218.51550 the bundle ID is
`com.openai.codex`. Check the installed bundle ID if the app version differs.
Compare first letters after switching into the app with subsequent letters
in the same field. Make the layout and composer state identical for each run.

### Focus lookup on macOS

Quit the other copy first. From the directory containing the diagnostic app,
run the following command, then reproduce in a disposable empty editor.

```sh
TYPECLAW_STAGE_LOG=1 ./TypeClaw.app/Contents/MacOS/TypeClaw
```

In a second terminal, inspect the last two minutes of layout decisions.

```sh
/usr/bin/log show --last 2m --style compact --predicate 'subsystem == "io.github.nnnickg.typeclaw.agent" AND category == "Layout"'
```

This opt-in trace includes the foreground PID, bundle identifier, AX query PID
and system candidate PID. Zero denotes an unavailable PID. Repeated identical
results are suppressed. It excludes document text and key codes.

Only `app_ax=no_value` can trigger a system lookup. `system_ax=verified`
requires two consistent observations of the same focused editor, the
foreground PID, a non-secure field and a matching field policy. Recovery
requires a writable selection range. Only when the editor reports
`AXEnabled` as unsupported can a writable `AXSelectedText` establish
editability. An explicit disabled state or a failed read blocks recovery.
`field_policy_pending` waits for fresh policy information and drops the
current request. A second `lookup_failed` includes the system AX status.
A verified lookup permits input-source binding. It does not prove a write
or a source change. Verify the next character in the same field.

TypeClaw starts focus discovery on activation even when the app cannot send
focus notifications. If neither focus API reports a focused element, it
checks for writable `AXManualAccessibility`. If both focus APIs still
report `-25212`, TypeClaw checks for `ChromiumBaseVersion` or both exported
Chromium file types (`org.chromium.extension` and `org.chromium.shortcut`)
before requesting `AXEnhancedUserInterface`. If a native control appeared
first, a missing page editor can trigger that check once in the same
foreground app. Both flags require readback. TypeClaw checks
for delayed focus in the background for about four seconds and cancels
pending checks when you switch apps. Fresh input can still discover a
field later. A recovered field must pass two focus reads and the normal
field policy and range checks. Input during initialization is never replayed.

## Config

Dump the effective merged CLI/host config:

```sh
typeclaw config show
typeclaw --config /path/to/config.toml config show
```

Check the active model source and secondary language metadata:

```sh
typeclaw model
typeclaw pack list
typeclaw pack inspect uk
typeclaw pack inspect "$(typeclaw config show | sed -n 's/^secondary = "\(.*\)"/\1/p')"
```

The embedded default secondary language is Ukrainian, and
`typeclaw pack inspect uk` reports its embedded metadata. The final command
inspects the active secondary side when it is an installed local pack.

## Permissions

The app needs both Accessibility and Input Monitoring.

Programmatic checks from a local build:

```sh
log show --last 10m --predicate 'subsystem == "io.github.nnnickg.typeclaw.agent" && eventMessage CONTAINS "input monitoring"' --style compact
log show --last 10m --predicate 'subsystem == "io.github.nnnickg.typeclaw.agent" && eventMessage CONTAINS "accessibility"' --style compact
```

Runtime behavior:

- If Input Monitoring is missing at startup, TypeClaw exits after showing an
  alert.
- If Input Monitoring is revoked while TypeClaw is running, the agent disables
  event processing and posts a local notification.
- If Accessibility is missing, TypeClaw keeps bundle-id policy but cannot refine
  embedded terminal surfaces through AX metadata.

## App Lifecycle

Install for the current user:

```sh
make -C macos install-user CARGO_TARGET_DIR="$PWD/target"
```

`install-user` stops any running TypeClaw process before replacing the app
bundle, then opens the installed copy.

Release builds are ad-hoc signed. There is intentionally no hardened-runtime or
notarization path in the release artifact.
