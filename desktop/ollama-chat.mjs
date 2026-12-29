// Only a fresh provider comparison may open a chat. The worker owns the
// conversation and rotates its one-use ID after every completed turn.
const chatTicket = id => typeof id === 'string' &&
  /^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(id)
const chatEncoder = new TextEncoder()

export function canChatOllama(p, inquiry, offline) {
  return offline === false && p?.engine === 'ollama' && p.weight_match === true &&
    p.installation_checked === true && p.tested_cli_version === '0.35.1' && p.import_approved === false &&
    chatTicket(inquiry?.id) && inquiry.address === '127.0.0.1:11434'
}

export function ollamaMemoryPhrase(action) {
  if (action === 'load') return 'LOAD 127.0.0.1:11434'
  if (action === 'unload') return 'UNLOAD 127.0.0.1:11434'
  return null
}

function renewedOllamaReview(data, {id, drive, model, context}) {
  const next = data?.inquiry
  return chatTicket(id) && data?.id === id && data.history === false &&
    !!drive && data.vault_id === drive && !!model && data.model_id === model &&
    Number.isSafeInteger(context) && context > 0 && data.context === context &&
    chatTicket(next?.id) && next.id !== id && next.address === '127.0.0.1:11434' &&
    Object.keys(next).length === 2
}

export function ollamaMemoryMatches(data, fields) {
  return renewedOllamaReview(data, fields) && Object.keys(data).length === 8 &&
    ollamaMemoryPhrase(fields.action) !== null && data.loaded === (fields.action === 'load') &&
    typeof data.changed === 'boolean'
}

export function ollamaEndMatches(data, fields, seen) {
  return renewedOllamaReview(data, fields) && Object.keys(data).length === 6 &&
    seen.has(fields.id) && !seen.has(data.inquiry.id)
}

export function ollamaSessionMatches(data, {drive, model, context, turn}, seen) {
  return chatTicket(data?.id) && !seen.has(data.id) && Object.keys(data).length === 6 &&
    data.vault_id === drive && data.model_id === model && data.history === false &&
    data.context === context && Number.isSafeInteger(context) && context > 0 &&
    data.turn === turn && Number.isInteger(turn) && turn >= 0 && turn <= 16
}

export function ollamaPromptValid(text) {
  return typeof text === 'string' && text.length <= 8192 && !!text.trim() &&
    !/[\u0000-\u0008\u000b-\u001f\u007f-\u009f\p{Cs}]/u.test(text) &&
    chatEncoder.encode(text).length <= 8192
}

export function ollamaStream(id, append) {
  let frames = 0, size = 0, valid = true
  return {
    accept(event) {
      if (!valid || event?.id !== id || Object.keys(event).length !== 2 ||
        typeof event.text !== 'string' || !event.text || event.text.length > 1048576 ||
        ++frames > 65536 || (size += chatEncoder.encode(event.text).length) > 1048576) {
        valid = false
        return false
      }
      append(event.text)
      return true
    },
    complete: () => valid && frames > 0,
  }
}

const askLabels = {
  list_models:'askListModels', list_drives:'askListDrives', check_fit:'askCheckFit',
  plan_check:'askPlanCheck', plan_remove:'askPlanRemove', plan_set:'askPlanSet', plan_shrink:'askPlanShrink',
}

export function ollamaAskPhrase(scope) {
  if (scope === 'question') return 'ASK 127.0.0.1:11434'
  if (scope === 'inventory') return 'INVENTORY 127.0.0.1:11434'
  return null
}

// Match clean_field's scalar bound and display controls without truncating.
export function ollamaAskValid(text) {
  return typeof text === 'string' && text.length <= 4000 && !!text.trim() &&
    !/[\p{Cc}\p{Cs}\u061c\u200e\u200f\u2028-\u202e\u2066-\u2069]/u.test(text) &&
    Array.from(text).length <= 2000
}

function askSummaryMatches(summary, completed) {
  if (!summary || Object.keys(summary).length !== 5 || summary.completed_inspections !== completed) return false
  const {rejected_replies:rejected, approval_previews:approval, blocked_previews:blocked, unresolved} = summary
  if (![rejected,approval,blocked].every(n => Number.isSafeInteger(n) && n >= 0) ||
    rejected > 1 || completed + rejected !== 6 || approval + blocked > completed) return false
  const expected = ['no_final_reply']
  if (approval) expected.push('approval_required')
  if (blocked) expected.push('blocked_previews')
  return Array.isArray(unresolved) && unresolved.length === expected.length &&
    expected.every((reason,i) => unresolved[i] === reason)
}

export function ollamaAskMatches(data, fields) {
  if (!renewedOllamaReview(data, fields) || data.scope !== fields.scope || !ollamaAskPhrase(fields.scope) ||
    !Array.isArray(data.inspections) || data.inspections.length > (fields.scope === 'inventory' ? 6 : 0) ||
    !data.inspections.every(a => typeof a === 'string' && Object.hasOwn(askLabels,a))) return false
  if (data.kind === 'limit') return Object.keys(data).length === 11 && data.text === '' &&
    askSummaryMatches(data.summary, data.inspections.length)
  return Object.keys(data).length === 10 && ['answer','question'].includes(data.kind) && ollamaAskValid(data.text)
}

// Escape stops either pending provider request via the dialog's dismiss handler.
let interruptOllamaMemory

function ollamaMemoryReview(model, candidate, context, inquiry, cancel) {
  const drive = active
  const details = () => el('div', '', modelInfo(model), fact(w.ollamaFolder, candidate.folder),
    fact(w.item, candidate.item), fact(w.providerAddress, inquiry.address), fact(w.fitContext, context))
  const typed = el('input', 'rename ollamaMemoryConfirmation')
  typed.autocomplete = 'off'
  typed.spellcheck = false
  typed.disabled = true
  const instruction = el('span', '', w.ollamaChooseAction)
  const back = button(w.cancel, cancel, 'ollamaMemoryCancel')
  const apply = primary(w.ollamaApply, async () => {
    const action = selected()
    if (busy || !reviewing || apply.disabled || !apply.isConnected || !action ||
      typed.value !== ollamaMemoryPhrase(action)) return
    if (offline || active !== drive) return cancel()
    reviewing = false
    apply.disabled = true
    const fields = {id:inquiry.id, drive:drive.id, model:model.id, action, confirmation:typed.value}
    typed.value = ''
    const result = await ollamaRequest('ollamamemory', fields, context, drive)
    if (!result) return
    // The result is another short-lived review. Neither a new memory change
    // nor a chat inherits consent from the operation that just finished.
    reviewing = true
    const next = result.inquiry
    sheet(w.ollamaManage, el('div', 'ollamaMemoryResult',
      el('strong', result.loaded ? 'ollamaLoaded' : 'ollamaUnloaded',
        result.loaded ? w.ollamaLoaded : w.ollamaUnloaded),
      el('p', result.changed ? 'ollamaChanged' : 'ollamaUnchanged',
        result.changed ? w.ollamaChanged : w.ollamaUnchanged), details()),
      el('p', 'muted', w.providerAdvisory), actions(close(),
        button(w.ollamaManage, () => ollamaMemoryReview(model, candidate, context, next, cancel), 'ollamaMemoryManage'),
        result.loaded ? ollamaAskButton(model, candidate, context, next, cancel) : null,
        result.loaded ? button(w.ollamaChatTitle, () => ollamaChatReview(model, candidate, context, next, cancel),
          'ollamaChat') : null))
  })
  apply.classList.add('ollamaMemoryApply')
  apply.disabled = true
  function choice(cls, title, hint) {
    const radio = el('input', cls)
    radio.type = 'radio'
    radio.name = 'ollama-memory-action'
    radio.autocomplete = 'off'
    radio.onchange = () => {
      typed.value = ''
      typed.disabled = false
      apply.disabled = true
      instruction.textContent = format('ollamaMemoryType', {phrase:ollamaMemoryPhrase(selected())})
    }
    return {radio, label:el('label', 'option', radio,
      el('div', '', el('strong', '', title), el('div', 'muted', hint)))}
  }
  const load = choice('ollamaLoad', w.ollamaLoad, w.ollamaLoadHint)
  const unload = choice('ollamaUnload', w.ollamaUnload, w.ollamaUnloadHint)
  const selected = () => load.radio.checked ? 'load' : unload.radio.checked ? 'unload' : null
  typed.oninput = () => { apply.disabled = typed.value !== ollamaMemoryPhrase(selected()) }
  sheet(w.ollamaManage, el('div', 'ollamaMemoryReview', details(),
    el('p', '', w.ollamaMemoryScope), load.label, unload.label, warning(w.ollamaMemoryDisclosure),
    el('label', '', instruction, typed)), actions(back, apply))
  back.focus({preventScroll:true})
}

async function ollamaRequest(op, fields, context, drive) {
  const bridge = window.webkit.messageHandlers.library
  const ask = op === 'ollamaask'
  const matches = ask ? ollamaAskMatches : ollamaMemoryMatches
  let interrupted = false, interrupt
  const stop = button(w.ollamaStopMemory, () => {
    if (interrupted || !stop.isConnected) return
    interrupted = true
    stop.disabled = true
    stop.textContent = w.stopping
    interrupt = bridge.postMessage({op:'interrupt'}).catch(() => {})
  }, ask ? 'ollamaAskStop' : 'ollamaMemoryStop')
  interruptOllamaMemory = () => stop.click()
  busy = true
  sheet(ask ? w.ollamaAsking : fields.action === 'load' ? w.ollamaLoading : w.ollamaUnloading,
    fact(w.providerAddress, ollamaAddress), el('progress', ''), actions(stop))
  try {
    const reply = await bridge.postMessage({op, ...fields})
    if (!interrupted && !offline && active === drive && reply && Object.keys(reply).length === 1 &&
      matches(reply.result, {...fields, context})) return reply.result
  } catch {
    // Losing the reply cannot prove whether the provider applied a change.
  } finally {
    interruptOllamaMemory = null
    if (interrupt) await interrupt
    busy = false
  }
  await request('cancel', {}, null)
  if (ask) return sheet(w.ollamaAsk, el('p', 'error ollamaAskError',
    interrupted ? w.ollamaAskInterrupted : w.ollamaAskFailed), actions(close()))
  sheet(w.ollamaManage, el('p', 'error ollamaMemoryError',
    interrupted ? w.ollamaMemoryInterrupted : w.ollamaMemoryFailed),
    warning(w.ollamaCheckState), actions(close()))
}

function ollamaAskButton(model, candidate, context, inquiry, cancel) {
  return button(w.ollamaAsk, () => ollamaAskReview(model, candidate, context, inquiry, cancel), 'ollamaAsk')
}

function ollamaAskReview(model, candidate, context, inquiry, cancel) {
  const drive = active
  const prompt = el('textarea', 'ollamaAskPrompt')
  prompt.rows = 3
  prompt.setAttribute('aria-describedby', 'askInvalid')
  const error = el('p', 'error ollamaAskInvalid')
  error.id = 'askInvalid'
  error.role = 'alert'
  const inventory = el('input', 'ollamaAskInventory')
  inventory.type = 'checkbox'
  inventory.autocomplete = 'off'
  const scope = () => inventory.checked ? 'inventory' : 'question'
  const instruction = el('span', '')
  const typed = el('input', 'rename ollamaAskConfirmation')
  for (const field of [prompt,typed]) {
    field.autocomplete = 'off'
    field.autocapitalize = 'off'
    field.setAttribute('autocorrect', 'off')
    field.spellcheck = false
  }
  const clear = () => {
    prompt.value = typed.value = ''
    dialog.removeEventListener('close', clear)
  }
  const back = button(w.cancel, () => { clear(); return cancel() }, 'ollamaAskCancel')
  const valid = () => ollamaAskValid(prompt.value) && typed.value === ollamaAskPhrase(scope())
  const send = primary(w.ollamaAskSend, async () => {
    if (busy || !reviewing || !send.isConnected || send.disabled || !valid()) return
    if (offline || active !== drive) return back.click()
    reviewing = false
    send.disabled = true
    const fields = {id:inquiry.id, drive:drive.id, model:model.id, prompt:prompt.value,
      scope:scope(), confirmation:typed.value}
    clear()
    const result = await ollamaRequest('ollamaask', fields, context, drive)
    if (result) ollamaAskResult(model, candidate, context, result, cancel)
  })
  send.classList.add('ollamaAskSend')
  function validate() {
    const invalid = !!prompt.value && !ollamaAskValid(prompt.value)
    error.textContent = invalid ? w.ollamaAskInvalid : ''
    prompt.setAttribute('aria-invalid', String(invalid))
    send.disabled = !valid()
  }
  prompt.oninput = typed.oninput = validate
  inventory.onchange = () => {
    typed.value = ''
    instruction.textContent = format('ollamaMemoryType', {phrase:ollamaAskPhrase(scope())})
    validate()
  }
  inventory.onchange()
  dialog.addEventListener('close', clear, {once:true})
  sheet(w.ollamaAsk, el('div', 'ollamaAskReview', modelInfo(model),
    fact(w.ollamaFolder, candidate.folder), fact(w.item, candidate.item),
    fact(w.providerAddress, inquiry.address), fact(w.fitContext, context),
    el('p', '', w.ollamaAskScope), el('label', '', w.ollamaAskPrompt, prompt), error,
    el('label', 'option', inventory, el('div', '', el('strong', '', w.ollamaAskInventory),
      el('div', 'muted', w.ollamaAskPermissions))),
    warning(w.ollamaAskPrivacy), el('label', '', instruction, typed)), actions(back, send))
  back.focus({preventScroll:true})
}

function ollamaAskSummary(summary) {
  return el('section', 'workItem ollamaAskSummary', el('h3', '', w.askSummaryTitle),
    fact(w.askCompleted, summary.completed_inspections), fact(w.askRejected, summary.rejected_replies),
    fact(w.askApproval, summary.approval_previews), fact(w.askBlocked, summary.blocked_previews),
    summary.approval_previews ? el('p', '', w.askReviewPreview) : null,
    summary.blocked_previews ? el('p', '', w.askBlockedPreview) : null,
    el('p', '', w.askNarrow))
}

function ollamaAskResult(model, candidate, context, result, cancel) {
  reviewing = true
  const next = result.inquiry
  const answer = el('p', 'ollamaAskText', result.kind === 'limit' ? w.ollamaAskLimit : result.text)
  answer.dir = 'auto'
  const title = result.kind === 'question' ? w.ollamaAskQuestion :
    result.kind === 'limit' ? w.ollamaAsk : w.ollamaAskAnswer
  const inspections = result.inspections.map(a => el('li', 'ollamaAskInspection', w[askLabels[a]]))
  const panel = el('div', 'ollamaAskResult', modelInfo(model), fact(w.providerAddress, next.address),
    el('section', 'workItem', answer, result.kind === 'limit' ? ollamaAskSummary(result.summary)
      : el('p', 'muted', w.ollamaAskAdvisory)),
    el('section', 'workItem', el('h3', '', w.ollamaAskChecks),
      inspections.length ? el('ol', '', ...inspections) : el('p', 'muted', w.ollamaAskNone)))
  // A dismissed native dialog otherwise retains its contents while hidden.
  function clear() {
    panel.replaceChildren()
    dialog.removeEventListener('close', clear)
  }
  function proceed(review) {
    if (busy || !reviewing || !panel.isConnected) return
    clear()
    review(model, candidate, context, next, cancel)
  }
  dialog.addEventListener('close', clear, {once:true})
  sheet(title, panel, actions(close(),
    button(w.ollamaAskAgain, () => proceed(ollamaAskReview), 'ollamaAskAgain'),
    button(w.ollamaManage, () => proceed(ollamaMemoryReview), 'ollamaMemoryManage'),
    button(w.ollamaChatTitle, () => proceed(ollamaChatReview), 'ollamaChat')))
}

function ollamaChatReview(model, candidate, context, inquiry, cancel) {
  const drive = active
  const field = el('input', 'rename ollamaChatConfirmation')
  field.autocomplete = 'off'
  field.spellcheck = false
  const back = button(w.cancel, cancel, 'ollamaChatCancel')
  const start = primary(w.ollamaChatStart, () => {
    if (busy || !reviewing || start.disabled || !start.isConnected || field.value !== inquiry.address) return
    if (offline || active !== drive) return cancel()
    reviewing = false
    start.disabled = true
    openOllamaChat(drive, model, context, inquiry, candidate)
  })
  start.classList.add('ollamaChatStart')
  start.disabled = true
  field.oninput = () => { start.disabled = field.value !== inquiry.address }
  sheet(w.ollamaChatTitle, el('div', 'ollamaChatReview', modelInfo(model),
    fact(w.ollamaFolder, candidate.folder), fact(w.item, candidate.item),
    fact(w.providerAddress, inquiry.address), fact(w.fitContext, context),
    el('p', '', w.ollamaChatScope), warning(w.ollamaChatDisclosure), el('p', '', w.ollamaChatPrivacy),
    el('label', '', w.ollamaChatConfirm, field)), actions(back, start))
  back.focus({preventScroll:true})
}

let currentOllamaChat

function openOllamaChat(drive, model, context, inquiry, candidate) {
  const bridge = window.webkit.messageHandlers.library
  const fields = {drive:drive.id, model:model.id}
  const seen = new Set([inquiry.id])
  const deadline = Date.now() + 3600000
  const timer = setTimeout(() => end(w.ollamaExpired), 3600000)
  let id = inquiry.id, turn = 0, stream, pending = false, ending, closing = false, interrupt
  const status = el('span', 'ollamaProgress', w.ollamaConnecting)
  status.role = 'status'
  const log = el('div', 'ollamaTranscript')
  log.role = 'log'
  log.tabIndex = 0
  log.setAttribute('aria-label', w.ollamaTranscript)
  log.dataset.empty = w.ollamaEmpty
  const prompt = el('textarea', 'ollamaPrompt')
  prompt.rows = 3
  prompt.placeholder = w.ollamaPrompt
  prompt.setAttribute('aria-label', w.ollamaPrompt)
  prompt.setAttribute('aria-describedby', 'ollamaPromptError')
  prompt.autocomplete = 'off'
  prompt.autocapitalize = 'off'
  prompt.setAttribute('autocorrect', 'off')
  prompt.spellcheck = false
  const error = el('div', 'error ollamaChatError')
  error.id = 'ollamaPromptError'
  error.role = 'alert'
  const stop = button(w.ollamaStop, () => end(w.ollamaStopped), 'danger ollamaStop')
  const forget = button(w.ollamaClose, () => end(w.ollamaStopped, true), 'ollamaClose')
  const manage = button(w.ollamaEndMemory, endForMemory, 'ollamaEndMemory')
  const send = primary(w.ollamaSend, () => {
    if (pending || ending || turn >= 16 || !send.isConnected || !ollamaPromptValid(prompt.value)) return
    if (offline || active !== drive || Date.now() >= deadline) return end(w.ollamaExpired)
    const text = prompt.value
    prompt.value = ''
    log.setAttribute('aria-busy', 'true')
    bubble('ollamaUser', w.ollamaYou).textContent = text
    const response = bubble('ollamaAssistant', w.ollama)
    const content = document.createTextNode('')
    response.append(content)
    log.scrollTop = log.scrollHeight
    stream = ollamaStream(id, delta => {
      const follow = log.scrollHeight - log.clientHeight - log.scrollTop < 48
      content.appendData(delta)
      if (follow) log.scrollTop = log.scrollHeight
    })
    exchange({op:'ollamaturn', id, ...fields, prompt:text}, turn + 1)
  })
  send.classList.add('ollamaSend')
  prompt.oninput = () => {
    const invalid = !!prompt.value && !ollamaPromptValid(prompt.value)
    error.textContent = invalid ? w.ollamaInvalidPrompt : ''
    prompt.setAttribute('aria-invalid', String(invalid))
    send.disabled = pending || !!ending || invalid || !prompt.value
  }
  prompt.onkeydown = event => {
    if ((event.metaKey || event.ctrlKey) && event.key === 'Enter' && !event.isComposing) {
      event.preventDefault()
      send.click()
    }
  }
  const panel = el('div', 'ollamaOpening',
    el('div', 'ollamaMeta', el('strong', '', safe(model.name)), status),
    el('div', 'muted', w.ollamaMemory), log, prompt, error, actions(forget, manage, stop, send))
  sheet(w.ollamaChatTitle, panel)
  currentOllamaChat = {
    close: () => end(w.ollamaStopped, true),
    delta(event) {
      if (ending) return true
      if (pending && stream?.accept(event)) return true
      end(w.ollamaChatFailed)
      return false
    },
  }
  exchange({op:'ollamachat', id, ...fields, confirmation:inquiry.address}, 0)

  function bubble(cls, label) {
    const body = el('div', cls)
    body.dir = 'auto'
    log.append(el('section', 'ollamaMessage', el('strong', 'muted', label), body))
    return body
  }

  async function exchange(message, next) {
    pending = busy = true
    prompt.disabled = send.disabled = true
    stop.hidden = false
    manage.hidden = send.hidden = true
    if (next) status.textContent = w.ollamaResponding
    let reply
    try {
      reply = await bridge.postMessage(message)
    } catch {
      // Never echo transport errors, prompts or untrusted service messages.
    }
    pending = false
    if (ending) return finish()
    if (offline || active !== drive || Date.now() >= deadline || reply?.error ||
      !ollamaSessionMatches(reply?.result, {...fields, context, turn:next}, seen) ||
      (next && !stream.complete())) return end(w.ollamaChatFailed)
    stream = null
    log.setAttribute('aria-busy', 'false')
    id = reply.result.id
    seen.add(id)
    turn = next
    busy = false
    panel.className = 'ollamaConversation'
    stop.hidden = true
    manage.hidden = false
    status.textContent = turn === 16 ? w.ollamaLimit : format('ollamaTurns', {turn})
    prompt.hidden = send.hidden = turn === 16
    if (turn < 16) {
      prompt.disabled = false
      prompt.focus({preventScroll:true})
    } else forget.focus({preventScroll:true})
  }

  function clearChat(reason) {
    ending = reason
    clearTimeout(timer)
    stream = null
    prompt.value = ''
    log.replaceChildren()
    error.textContent = ''
    prompt.disabled = stop.disabled = send.disabled = manage.disabled = true
    status.textContent = w.stopping
  }

  async function endForMemory() {
    if (busy || pending || ending || manage.hidden || !manage.isConnected) return
    if (offline || active !== drive || Date.now() >= deadline) return end(w.ollamaExpired)
    clearChat(w.ollamaEndFailed)
    busy = true
    let reply
    try {
      reply = await bridge.postMessage({op:'ollamaend', id, ...fields})
    } catch {
      return finish()
    }
    // Close or Escape can supersede the review while the worker retires the chat.
    if (closing || offline || active !== drive || Date.now() >= deadline ||
      !ollamaEndMatches(reply?.result, {id, ...fields, context}, seen) || Object.keys(reply).length !== 1)
      return finish()
    currentOllamaChat = null
    busy = false
    reviewing = true
    ollamaMemoryReview(model, candidate, context, reply.result.inquiry, dismiss)
  }

  function end(reason, close = false) {
    closing ||= close
    if (ending) return
    clearChat(reason)
    if (!pending) return finish()
    // The bridge accepts interrupt during a turn. Cancel must wait for its reply.
    interrupt = bridge.postMessage({op:'interrupt'}).catch(() => {})
  }

  async function finish() {
    busy = true
    await interrupt
    try {
      await bridge.postMessage({op:'cancel'})
    } catch {
      ending = w.ollamaChatFailed
    }
    currentOllamaChat = null
    busy = false
    if (closing) {
      dialog.replaceChildren()
      return dismiss()
    }
    sheet(w.ollamaChatTitle, el('p', 'ollamaChatEnded', ending), actions(button(w.close, dismiss, 'ollamaClose')))
  }
}
