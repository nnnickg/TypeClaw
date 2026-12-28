import AppKit

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let window = NSWindow(
    contentRect: NSRect(x: 150, y: 150, width: 440, height: 120), styleMask: [.titled, .closable],
    backing: .buffered, defer: false)
window.title = "TypeClaw isolated selection test"
let editor = NSTextView(frame: NSRect(x: 0, y: 0, width: 440, height: 60))
let second = NSTextView(frame: NSRect(x: 0, y: 60, width: 440, height: 60))
second.string = "ghsdbn"
window.contentView!.addSubview(second)
window.contentView!.addSubview(editor)
editor.isRichText = false
editor.allowsUndo = true
editor.string = "ghsdbn"
editor.setSelectedRange(NSRange(location: 6, length: 0))
window.makeKeyAndOrderFront(nil)
window.makeFirstResponder(editor)
app.activate(ignoringOtherApps: true)
func output(_ text: String) { FileHandle.standardOutput.write(Data((text + "\n").utf8)) }
DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { output("ready") }
var typed = false
DispatchQueue.global().async {
    while let line = readLine() {
        if line == "typed" || line == "word" {
            DispatchQueue.main.sync {
                typed = true
                window.makeFirstResponder(editor)
                editor.string = ""
                editor.setSelectedRange(NSRange(location: 0, length: 0))
                second.string = line == "word" ? "ghsdbn" : "ghsdbn "
                second.setSelectedRange(NSRange(location: second.string.utf16.count, length: 0))
                editor.breakUndoCoalescing()
                editor.undoManager?.removeAllActions()
            }
        }
        if line == "g" || line == "typed" || line == "word" {
            let keys = line == "typed" ? "ghsdbn " : line == "word" ? "ghsdbn" : "g"
            for (char, code) in zip(keys, [5, 4, 1, 2, 11, 45, 49] as [UInt16]) {
                DispatchQueue.main.sync {
                    let key = NSEvent.keyEvent(
                        with: .keyDown, location: .zero, modifierFlags: [],
                        timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                        context: nil, characters: String(char), charactersIgnoringModifiers: String(char),
                        isARepeat: false, keyCode: code)!
                    window.sendEvent(key)
                }
                if line == "typed" || line == "word" { Thread.sleep(forTimeInterval: 0.025) }
            }
        }
        DispatchQueue.main.sync {
            if line == "formatted" || line == "formatted-space" {
                window.makeFirstResponder(editor)
                editor.isRichText = true
                editor.string = line == "formatted" ? "left ghsdbn right" : "left ghsdbn  right"
                let n = editor.string.utf16.count
                editor.textStorage?.addAttribute(.foregroundColor, value: NSColor.red, range: NSRange(location: 0, length: 4))
                editor.textStorage?.addAttribute(.foregroundColor, value: NSColor.blue, range: NSRange(location: n-5, length: 5))
                editor.setSelectedRange(NSRange(location: n-6, length: 0))
            }
            if line == "styles" {
                let n = editor.string.utf16.count
                func color(_ i: Int) -> NSColor? {
                    editor.textStorage?.attribute(.foregroundColor, at: i, effectiveRange: nil) as? NSColor
                }
                output((0..<4).allSatisfy { color($0) == .red } && ((n-5)..<n).allSatisfy { color($0) == .blue }
                       ? editor.string : "lost formatting")
                return
            }
            if line == "reset" {
                window.makeFirstResponder(editor)
                editor.string = "ghsdbn"
                editor.setSelectedRange(NSRange(location: 6, length: 0))
            }
            if ["unicode-edges", "unicode-left-changed", "unicode-right-changed"].contains(line) {
                window.makeFirstResponder(editor)
                let left = line == "unicode-left-changed" ? "💥" : "💡"
                let right = line == "unicode-right-changed" ? "🥳" : "😀"
                let padding = String(repeating: " ", count: 126)
                editor.string = "a\(left)\(padding)port\(padding)\(right)z"
                editor.setSelectedRange(NSRange(location: 131, length: 0))
            }
            if line == "rewrite" {
                guard window.firstResponder === editor else {
                    output("focus changed")
                    return
                }
                editor.textStorage?.replaceCharacters(in: NSRange(location: 0, length: 6), with: "planet")
                editor.setSelectedRange(NSRange(location: editor.string.utf16.count, length: 0))
            }
            if line == "other" { window.makeFirstResponder(second) }
            if line == "first" { window.makeFirstResponder(editor) }
            if line == "middle" { editor.setSelectedRange(NSRange(location: 4, length: 0)) }
            if line == "second" {
                output(second.string)
                return
            }
            if line == "end" { editor.setSelectedRange(NSRange(location: 6, length: 0)) }
            if line == "undo" { editor.undoManager?.undo() }
            if typed {
                let active = window.firstResponder as? NSTextView
                let range = active?.selectedRange() ?? NSRange()
                let field = active === editor ? "a" : active === second ? "b" : "none"
                output("\(editor.string),\(second.string),\(field),\(range.location),\(NSMaxRange(range))")
                return
            }
            let range = editor.selectedRange()
            output("\(editor.string),\(range.location),\(range.length)")
        }
    }
    exit(0)
}
DispatchQueue.main.asyncAfter(deadline: .now() + 45) { exit(2) }
app.run()
