// A disposable browser and one local page. CDP is confined to child pipes.
import { spawn } from 'node:child_process'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { createInterface } from 'node:readline'
import { once } from 'node:events'
import { setTimeout as wait } from 'node:timers/promises'

const profile = mkdtempSync(join(tmpdir(), 'typeclaw-chromium-'))
const chrome = spawn(process.env.TYPECLAW_TEST_CHROME, [
    '--user-data-dir=' + profile, '--no-first-run', '--no-default-browser-check',
    '--disable-background-networking', '--disable-sync', '--disable-extensions',
    '--force-renderer-accessibility', '--remote-debugging-pipe', 'about:blank'
], { stdio: ['ignore', 'ignore', 'ignore', 'pipe', 'pipe'] })
const closed = once(chrome, 'exit')
let id = 0, sessionId, buffer = ''
const replies = new Map()
chrome.stdio[4].setEncoding('utf8').on('data', chunk => {
    const pieces = (buffer + chunk).split('\0')
    buffer = pieces.pop()
    for (const piece of pieces) {
        const message = JSON.parse(piece)
        replies.get(message.id)?.(message)
    }
})
async function send(method, params = {}) {
    const key = ++id
    const reply = new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(Error(method + ' timed out')), 5000)
        replies.set(key, ({ result, error }) => {
            clearTimeout(timer)
            replies.delete(key)
            if (error) reject(Error(error.message))
            else resolve(result)
        })
    })
    chrome.stdio[3].write(JSON.stringify({ method, params, id: key, sessionId }) + '\0')
    return reply
}
async function evaluate(expression) {
    const value = await send('Runtime.evaluate', { expression, returnByValue: true })
    if (value.exceptionDetails) throw Error(value.exceptionDetails.exception.description)
    return value.result.value
}
try {
    const { targetId } = await send('Target.createTarget', { url: 'about:blank' })
    sessionId = (await send('Target.attachToTarget', { targetId, flatten: true })).sessionId
    await send('Page.bringToFront')
    await evaluate(`
        document.title = "TypeClaw isolated editor test"
        document.body.innerHTML = '<style>textarea,div{display:block;border:1px solid;padding:1em;width:400px;margin:1em}</style>'
        let a, b, plain
        function caret(field, offset) {
            field.focus()
            if (plain) field.setSelectionRange(offset, offset)
            else getSelection().collapse(field.firstChild, offset)
        }
        function reset(kind) {
            plain = kind === 'textarea'
            for (const field of [a,b]) field?.remove()
            const makeField = () => document.createElement(plain ? 'textarea' : 'div')
            a = makeField()
            b = makeField()
            for (const field of [a,b]) {
                if (plain) field.value = 'ghsdbn'
                else { field.contentEditable = 'true'; field.textContent = 'ghsdbn' }
                field.spellcheck = false
                document.body.append(field)
            }
            caret(a, 6)
        }
        function state() {
            const field = document.activeElement
            const bounds = plain ? [field.selectionStart, field.selectionEnd] :
                [getSelection().anchorOffset, getSelection().focusOffset]
            return [plain ? a.value : a.textContent, plain ? b.value : b.textContent,
                field === a ? 'a' : field === b ? 'b' : 'none', ...bounds].join(',')
        }
    `)
    await wait(500)
    console.log(chrome.pid)
    for await (const command of createInterface({ input: process.stdin })) {
        if (command === 'quit') break
        if (['textarea', 'contenteditable'].includes(command)) {
            await evaluate(`reset("${command}")`)
            await send('Page.bringToFront')
            for (const type of ['mousePressed', 'mouseReleased']) {
                await send('Input.dispatchMouseEvent', { type, x: 45, y: 34, button: 'left', clickCount: 1 })
            }
            await evaluate('caret(a,6)')
            await wait(180)
        } else if (command === 'offset') {
            await evaluate(`
                if (plain) a.value = 'left ghsdbn right'
                else a.textContent = 'left ghsdbn right'
                caret(a,11)
            `)
        } else if (command === 'rewrite') {
            await evaluate(`
                if (plain) a.setRangeText('planet', 0, 6, 'end')
                else {
                    a.firstChild.replaceData(0, 6, 'planet')
                    getSelection().collapse(a.firstChild, 6)
                }
            `)
        } else if (command === 'g') {
            const key = { code: 'KeyG', key: 'g', windowsVirtualKeyCode: 71, nativeVirtualKeyCode: 5 }
            await send('Input.dispatchKeyEvent', { ...key, type: 'keyDown', text: 'g' })
            await send('Input.dispatchKeyEvent', { ...key, type: 'keyUp' })
        } else if (command === 'other') await evaluate('caret(b,6)')
        else if (command === 'middle') await evaluate('caret(a,4)')
        else if (command === 'undo') await evaluate('document.execCommand("undo")')
        else if (command !== 'read') throw Error(command)
        console.log(await evaluate('state()'))
    }
} finally {
    chrome.stdio[3].end()
    chrome.kill('SIGTERM')
    await closed
    rmSync(profile, { recursive: true, force: true, maxRetries: 5 })
}
