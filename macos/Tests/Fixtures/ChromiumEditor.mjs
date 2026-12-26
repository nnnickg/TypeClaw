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
    ...(process.env.TYPECLAW_TEST_TEXT_OPERATION === '1' ? ['--enable-features=MacAccessibilityTextOperation'] : []),
    '--force-renderer-accessibility', '--remote-debugging-pipe', 'about:blank'
], { stdio: ['ignore', 'ignore', 'ignore', 'pipe', 'pipe'] })
const closed = once(chrome, 'exit')
let id = 0, sessionId, buffer = ''
const replies = new Map()
let onHold, held, task
chrome.stdio[4].setEncoding('utf8').on('data', chunk => {
    const pieces = (buffer + chunk).split('\0')
    buffer = pieces.pop()
    for (const piece of pieces) {
        const message = JSON.parse(piece)
        if (message.method === 'Fetch.requestPaused') {
            const { request, requestId } = message.params
            if (request.url === 'https://typeclaw.invalid/hold') onHold({ requestId, state: request.postData })
            else send('Fetch.fulfillRequest', {
                requestId, responseCode: 200, responseHeaders: [{ name: 'Content-Type', value: 'text/html' }],
                body: Buffer.from('<!DOCTYPE html><body></body>').toString('base64')
            })
        }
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
// A JS breakpoint still permits native edits. Hold one renderer task on
// synchronous requests intercepted by the private DevTools session.
function nextHold() {
    return new Promise(resolve => { onHold = resolve })
}
function release() {
    return send('Fetch.fulfillRequest', { requestId: held.requestId, responseCode: 200, body: '' })
}
try {
    const { targetId } = await send('Target.createTarget', { url: 'about:blank' })
    sessionId = (await send('Target.attachToTarget', { targetId, flatten: true })).sessionId
    if (process.env.TYPECLAW_TEST_AX_CANCEL === '1') {
        await send('Fetch.enable', { patterns: [{ urlPattern: 'https://typeclaw.invalid/*' }] })
        await send('Page.navigate', { url: 'https://typeclaw.invalid/' })
        const deadline = Date.now() + 5000
        while (!await evaluate('document.body !== null && location.hostname === "typeclaw.invalid"')) {
            if (Date.now() > deadline) throw Error('fixture navigation timed out')
            await wait(10)
        }
    }
    await send('Page.bringToFront')
    await evaluate(`
        document.title = "TypeClaw isolated editor test"
        document.body.innerHTML = '<style>textarea,div{display:block;border:1px solid;padding:1em;width:400px;margin:1em}</style>'
        let a, b, plain
        const events = []
        for (const name of ['focusin', 'beforeinput', 'input']) {
            document.addEventListener(name, event => {
                events.push([name, event.target.id, event.inputType, document.activeElement.id].join('/'))
            })
        }
        function caret(field, offset) {
            field.focus()
            if (plain) field.setSelectionRange(offset, offset)
            else getSelection().collapse(field.firstChild, offset)
        }
        function rewrite() {
            if (plain) {
                const pos = a.selectionEnd
                a.setRangeText('planet', 0, 6)
                caret(a, pos)
            } else {
                a.firstChild.replaceData(0, 6, 'planet')
                getSelection().collapse(a.firstChild, a.firstChild.length)
            }
        }
        function reset(kind) {
            plain = kind === 'textarea'
            for (const field of [a,b]) field?.remove()
            const makeField = () => document.createElement(plain ? 'textarea' : 'div')
            a = makeField()
            b = makeField()
            a.id = 'A'
            b.id = 'B'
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
        } else if (command === 'formatted' || command === 'formatted-space') {
            await evaluate(`
                if (plain) {
                    a.value = 'left ghsdbn right'
                    caret(a, 11)
                } else {
                    a.innerHTML = '<b>left </b>ghsdbn<i> right</i>'
                    getSelection().collapse(a.childNodes[1], 6)
                }
            `)
            if (command === 'formatted-space') await send('Input.insertText', { text: ' ' })
        } else if (command === 'styles') {
            console.log(await evaluate(`plain ? a.value : a.innerHTML.replaceAll('&nbsp;', ' ')`))
            continue
        } else if (command === 'offset') {
            await evaluate(`
                if (plain) a.value = 'left ghsdbn right'
                else a.textContent = 'left ghsdbn right'
                caret(a,11)
            `)
        } else if (command === 'typed' || command === 'word') {
            await evaluate(`
                if (plain) a.value = ''
                else a.firstChild.data = ''
                caret(a,0)
            `)
            for (const key of command === 'word' ? 'ghsdbn' : 'ghsdbn ') {
                const code = key === ' ' ? 'Space' : 'Key' + key.toUpperCase()
                const event = { code, key, windowsVirtualKeyCode: key.toUpperCase().charCodeAt(0) }
                await send('Input.dispatchKeyEvent', { ...event, type: 'keyDown', text: key })
                await send('Input.dispatchKeyEvent', { ...event, type: 'keyUp' })
            }
            await evaluate('if (plain) b.value = a.value; else b.textContent = a.textContent')
            await evaluate('events.length = 0')
        } else if (['pause', 'pause-append', 'pause-rewrite', 'pause-key'].includes(command)) {
            const ready = nextHold()
            task = evaluate(`
                (() => {
                    function hold(value) {
                        const request = new XMLHttpRequest()
                        request.open('POST', '/hold', false)
                        request.send(value)
                    }
                    hold(state())
                    if (${command === 'pause-append'}) document.execCommand('insertText', false, 'g')
                    const before = state() + '|' + JSON.stringify(events)
                    if (${command === 'pause-rewrite'}) rewrite()
                    else if (${command === 'pause-key'}) document.execCommand('insertText', false, 'g')
                    else caret(b, plain ? b.value.length : b.textContent.length)
                    hold(before + ' -> ' + state() + '|' + JSON.stringify(events))
                })()
            `)
            held = await ready
            console.log(held.state)
            continue
        } else if (command === 'paused-other') {
            const ready = nextHold()
            await release()
            held = await ready
            console.log(held.state)
            continue
        } else if (command === 'resume') {
            await release()
            await task
            console.log('resumed')
            continue
        } else if (command === 'trace') {
            console.log(await evaluate('JSON.stringify(events)'))
            continue
        } else if (command === 'rewrite') {
            await evaluate('rewrite()')
        } else if (command === 'g') {
            const key = { code: 'KeyG', key: 'g', windowsVirtualKeyCode: 71, nativeVirtualKeyCode: 5 }
            await send('Input.dispatchKeyEvent', { ...key, type: 'keyDown', text: 'g' })
            await send('Input.dispatchKeyEvent', { ...key, type: 'keyUp' })
        } else if (command === 'other') await evaluate('caret(b,plain ? b.value.length : b.textContent.length)')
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
