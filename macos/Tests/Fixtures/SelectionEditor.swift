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
DispatchQueue.global().async {
    while let line = readLine() {
        DispatchQueue.main.sync {
            if line == "reset" {
                window.makeFirstResponder(editor)
                editor.string = "ghsdbn"
                editor.setSelectedRange(NSRange(location: 6, length: 0))
            }
            if line == "rewrite" {
                guard window.firstResponder === editor else {
                    output("focus changed")
                    return
                }
                editor.textStorage?.replaceCharacters(in: NSRange(location: 0, length: 6), with: "planet")
                editor.setSelectedRange(NSRange(location: 6, length: 0))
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
            if line == "g" {
                let key = NSEvent.keyEvent(
                    with: .keyDown, location: .zero, modifierFlags: [],
                    timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                    context: nil, characters: "g", charactersIgnoringModifiers: "g", isARepeat: false, keyCode: 5)!
                window.sendEvent(key)
            }
            let range = editor.selectedRange()
            output("\(editor.string),\(range.location),\(range.length)")
        }
    }
    exit(0)
}
DispatchQueue.main.asyncAfter(deadline: .now() + 15) { exit(2) }
app.run()
