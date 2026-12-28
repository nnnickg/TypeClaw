# Host Test Matrix

Run this after `make -C macos install-user` has installed and started the
agent. This is intentionally manual because host/editor behavior is outside the
Rust unit suite.

Assumptions:

- TypeClaw is running as a background agent.
- Real English and secondary keyboard input sources are installed. Configure
  `[macos].english_input_source_id` and `[macos].secondary_input_source_id` if
  auto-detection picks the wrong ones.
- The tested app is not listed in `apps.disable_bundle_ids` or
  `apps.disable_auto_bundle_ids`, except for explicit policy checks.

Run the [shared keyboard checks](layouts.md#one-pass-on-a-physical-keyboard)
in each applicable field below. Verify the exact source in the input menu.
Also check these literal and punctuation cases with the embedded pack.

| Input | Expected visible text | Purpose |
| --- | --- | --- |
| `[fnf` | secondary candidate when valid, otherwise unchanged | punctuation-position keys stay engine-owned, not ad hoc text parsing |
| `hello ghsdbn` | `hello ` plus replaced secondary word | space resets observed token before next replacement |
| `http` | `http` | English technical token remains untouched |
| `user@example.com` | `user@example.com` | punctuation boundaries pass through normally |
| `arn:aws:iam::000000000000:role/ExampleRole` | unchanged | infrastructure identifier stays untouched |

App/field matrix:

| App | Fields |
| --- | --- |
| TextEdit | plain text document, rich text document |
| Notes | note title, note body |
| Mail | subject, message body |
| Slack | message composer, thread reply, edit-message field |
| ChatGPT Desktop | blank unsent composer, clear after testing |
| Safari or Chrome | normal textarea, contenteditable editor, address/search field |
| Any browser | password field |
| Terminal.app / iTerm2 | shell prompt |
| Editor with embedded terminal | editor buffer, embedded terminal pane |

Expected host behavior:

- Normal fields should feel exactly like app-native typing: no underline, no
  inline ownership UI, no overlay.
- When Rust returns `SwitchFutureLayout`, TypeClaw replaces the current token
  once and changes the real macOS keyboard source for future keys.
- TypeClaw uses a range write where supported, or verifies an Accessibility
  selection before sending Unicode. If focus changes before dispatch, TypeClaw
  must cancel the edit. Check both fields after dispatch because the provider
  can still apply a previously accepted write. Treat any wrong-field edit,
  stale overwrite, dropped character or incorrect Undo as a release blocker.
- Password fields bypass TypeClaw observation.
- Apps in `apps.disable_auto_bundle_ids` disable automatic layout switching but
  still allow standalone Option in normal non-secure fields.
- Apps in `apps.disable_bundle_ids` bypass both automatic observation behavior
  and standalone Option switching.
- Terminal-like surfaces bypass both automatic behavior and standalone Option
  switching even when the app is not listed in config.
- Embedded terminal-pane detection depends on macOS Accessibility metadata from
  the focused element and its parent containers. If TypeClaw is not
  Accessibility-trusted, terminal apps are still blocked by bundle id but
  embedded terminal panes may look like normal editor text.

## Chrome cold start

Start TypeClaw before launching a fresh Chrome process. With
`TYPECLAW_STAGE_LOG=1` and debug logging enabled, check for
`AXObserverAddNotification` returning `-25204`. A successful retry logs
`observerReady`. Verify subsequent `AXFocusedUIElementChanged` notifications
when the page replaces the focused editor without a mouse click.

Use a fresh textarea for each gesture, then repeat with contenteditable.
With ABC and the Russian pack, type `ghbdtn` and press Space. Expect
`привет` followed by one space. Reset to ABC, type `port` and tap Option.
Expect `зщке`. Both cases should leave Russian active. Record first attempts
separately. A second attempt in the same field can hide a missing observer.

Repeat by clicking inside an existing word and tapping Option once as soon
as the caret appears. Verify the entire word and the original caret offset.
Repeat with a native control focused first and a web editor focused second.
Run these checks without forcing renderer accessibility.

Independently run the [accepted-write races](automatic-acceptance.md).
Restoring notifications cannot revoke a range replacement Chrome already accepted.
