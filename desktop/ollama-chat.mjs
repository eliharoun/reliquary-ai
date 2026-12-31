// The worker owns the conversation and rotates its one-use ID after every
// completed turn. Native vault approval and Ollama consent stay separate.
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

function providerReceipt(data, {id, drive, model, context}) {
  return chatTicket(id) && data?.id === id && data.history === false &&
    !!drive && data.vault_id === drive && !!model && data.model_id === model &&
    Number.isSafeInteger(context) && context > 0 && data.context === context
}

function renewedOllamaReview(data, fields) {
  const next = data?.inquiry
  return providerReceipt(data, fields) &&
    chatTicket(next?.id) && next.id !== fields.id && next.address === '127.0.0.1:11434' &&
    Object.keys(next).length === 2
}

export function ollamaMemoryMatches(data, fields) {
  return renewedOllamaReview(data, fields) && Object.keys(data).length === 8 &&
    ollamaMemoryPhrase(fields.action) !== null && data.loaded === (fields.action === 'load') &&
    typeof data.changed === 'boolean'
}

export function ollamaEndMatches(data, fields, seen) {
  return renewedOllamaReview(data, fields) && Object.keys(data).length === 6 &&
    seen.has(fields.id) && !seen.has(data.inquiry.id) &&
    data.inquiry.id !== fields.drive && data.inquiry.id !== fields.model
}

export function ollamaSessionMatches(data, {drive, model, context, turn}, seen) {
  return chatTicket(data?.id) && !seen.has(data.id) && Object.keys(data).length === 6 &&
    data.vault_id === drive && data.model_id === model && data.history === false &&
    data.context === context && Number.isSafeInteger(context) && context > 0 &&
    data.turn === turn && Number.isInteger(turn) && turn >= 0 && turn <= 16
}

export function vaultSessionMatches(data, fields, seen) {
  if (data?.engine !== 'llama.cpp' || !chatTicket(fields.drive) || !chatTicket(fields.model) ||
      new Set([data.id, fields.drive, fields.model]).size !== 3) return false
  const {engine, ...session} = data
  return ollamaSessionMatches(session, fields, seen)
}

// A resolved bridge promise can still contain a worker error. Cancel drops
// the worker's conversation without a ticket, even after a turn rotated it.
async function providerCleanup(post) {
  try {
    const receipt = await post({op:'cancel'})
    if (receipt?.error === 'WORKER_STOPPED') return 'workerStopped'
    if (receipt?.result === null && Object.keys(receipt).length === 1 && Object.hasOwn(receipt,'result'))
      return 'cleared'
  } catch {
    // A lost response cannot confirm cleanup.
  }
  return 'uncertain'
}

export async function retireProviderSession(post) {
  return await providerCleanup(post) === 'cleared'
}

export function providerInterruptConfirmed(reply) {
  return reply?.result === true && Object.keys(reply).length === 1 && Object.hasOwn(reply,'result')
}

// A successful result containing error-like text cannot stand in for a worker error.
const expiredInquiry = Symbol()
function providerReviewExpired(reply) {
  return reply?.error === 'PLAN_EXPIRED' && Object.keys(reply).length === 1 && Object.hasOwn(reply,'error')
}

// A Stop acknowledgement means the host signalled the worker. It says
// nothing about what the service already received or applied. Retire the
// selection once before allowing even a new, local-only comparison.
export async function providerActionRecovery(post, reply, interrupted, interruptReply) {
  if (reply?.error === 'WORKER_STOPPED' || interruptReply?.error === 'WORKER_STOPPED')
    return 'workerStopped'
  const cleanup = await providerCleanup(post)
  if (cleanup !== 'cleared') return cleanup
  if (interrupted === false && providerReviewExpired(reply)) return 'expired'
  if (interrupted && !providerInterruptConfirmed(interruptReply)) return 'uncertain'
  if (interrupted === true && reply && Object.keys(reply).length === 1 &&
      typeof reply.error === 'string' && /^[A-Z][A-Z0-9_]*$/.test(reply.error)) return 'interrupted'
  return 'failed'
}

// Stopping a reply discards the worker's library selection and all consent.
// Only a token count can cross into the new local comparison form.
export function ollamaRecheckContext(original, {drive, model, cleared, stopped, acknowledged, offline}) {
  const n = original.context
  return cleared === true && stopped === true && acknowledged === true && offline === false &&
    chatTicket(drive) && chatTicket(model) && drive !== model &&
    drive === original.drive && model === original.model &&
    Number.isSafeInteger(n) && n > 0 && n <= 4294967295 ? n : null
}

// LM Studio issues no follow-up inquiry. Bind the next comparison only to
// the original model evidence and editable placement and context settings.
export function lmstudioRecheckFields({drive, model}, mode, inputs) {
  const {context, weight_files, weight_bytes, inputs_sha256, template_sha256} = inputs || {}
  if (!chatTicket(drive) || !chatTicket(model) || drive === model || !['copy','connected'].includes(mode) ||
      !Number.isSafeInteger(context) || context < 1 || context > 4294967295 || weight_files !== 1 ||
      !Number.isSafeInteger(weight_bytes) || weight_bytes < 1 ||
      ![inputs_sha256,template_sha256].every(s => typeof s === 'string' && /^[0-9a-f]{64}$/.test(s))) return null
  return {drive,model,engine:'lmstudio',mode,context,weight_files,weight_bytes,inputs_sha256,template_sha256}
}

function providerRecheckButton(drive, model, original, clear) {
  if (!original) return null
  const lm = original.engine === 'lmstudio'
  const current = () => {
    const copy = savedModel(rows, original.model)
    return !offline && active === drive && collection?.id === original.drive &&
      drive.id === original.drive && model.id === original.model &&
      fitCopyMatches(drive,model,active,copy) ? copy : null
  }
  const recheck = button(lm ? w.lmstudioRecheck : w.ollamaRecheck, () => {
    if (busy || reviewing || currentChat || !dialog.open || !recheck.isConnected) return
    const copy = current()
    clear?.()
    if (!copy) return problem('PLAN_CHANGED')
    providerForm(copy, lm ? original : null, original.context)
  }, lm ? 'lmstudioRecheck' : 'ollamaRecheck')
  return current() ? recheck : null
}

function stoppedOllamaReview(drive, model, original, notice) {
  sheet(w.ollamaChatTitle, notice, el('p','muted',w.ollamaRecheckHint),
    actions(button(w.close, dismiss, 'ollamaClose'), providerRecheckButton(drive,model,original)))
}

function expiredProviderSheet(recheck, memory = false) {
  sheet(w.PLAN_EXPIRED, el('p','providerExpired',w.providerExpired),
    memory ? warning(w.ollamaCheckState) : null, actions(close(), recheck))
}

async function retireExpiredInquiry(drive, model, selection) {
  reviewing = false
  busy = true
  const bridge = window.webkit.messageHandlers.library
  const state = await providerCleanup(message => bridge.postMessage(message))
  busy = false
  if (state !== 'cleared') return sheet(w.failed,
    state === 'workerStopped' ? el('p','error workerStopped',w.WORKER_STOPPED) : warning(w.providerStopUncertain),
    actions(close()))
  expiredProviderSheet(providerRecheckButton(drive, model, selection))
}

// An interrupted turn can race a ticket rotation. Retire the session without
// replaying that ticket, and only claim success on a positive vaultend receipt.
export async function retireVaultChat(post, {drive, model}, id) {
  if (chatTicket(id) && chatTicket(drive) && chatTicket(model) && new Set([id, drive, model]).size === 3) {
    try {
      const reply = await post({op:'vaultend', drive, model, id})
      if (reply?.result === true && Object.keys(reply).length === 1) return true
    } catch {}
  }
  try { await post({op:'cancel'}) } catch {}
  return false
}

// Allow LF in both directions and tabs only in prompts. The worker
// replaces display controls in replies before sending text to the view.
const unsafeChatText = /[\u0000-\u0008\u000b-\u001f\u007f-\u009f\p{Cs}\u061c\u200e\u200f\u2028-\u202e\u2066-\u2069]/u

export function ollamaPromptValid(text) {
  return typeof text === 'string' && text.length <= 8192 && !!text.trim() &&
    !unsafeChatText.test(text) && chatEncoder.encode(text).length <= 8192
}

export function vaultPromptValid(text) {
  return ollamaPromptValid(text)
}

export function chatHistoryLimit(turn, bytes) {
  if (turn >= 16) return 'ollamaLimit'
  return bytes > 524288 ? 'chatHistoryLimit' : null
}

export function ollamaStream(id, append) {
  // A valid bridge frame is provisional. Only a final, rotated session ticket
  // can commit this turn to the visible transcript and accessibility tree.
  const chunks = []
  let size = 0, replyBytes = 0, valid = true, visible = false
  const complete = () => valid && visible
  return {
    accept(event) {
      if (!valid || event?.id !== id || Object.keys(event).length !== 2 ||
        typeof event.text !== 'string' || !event.text || event.text.length > 1048576 ||
        unsafeChatText.test(event.text) || event.text.includes('\t') ||
        chunks.length >= 65536 || (size += chatEncoder.encode(event.text).length) > 1048576) {
        valid = false
        chunks.length = 0
        return false
      }
      // Count JSON-escaped UTF-8 without retaining a second copy of the reply.
      replyBytes += chatEncoder.encode(JSON.stringify(event.text)).length - 2
      visible ||= /\P{White_Space}/u.test(event.text)
      chunks.push(event.text)
      return true
    },
    complete,
    publish() {
      const ready = complete()
      valid = false
      if (ready) append(chunks.join(''))
      chunks.length = 0
      return ready
    },
    historyBytes(previous, prompt) {
      // Both workers check the compact array of completed [prompt, reply] pairs.
      const separator = previous === 2 ? 0 : 1
      return previous + separator + chatEncoder.encode(JSON.stringify([prompt, ''])).length + replyBytes
    },
  }
}

const askLabels = {
  list_models:'askListModels', list_drives:'askListDrives', check_fit:'askCheckFit',
  plan_check:'askPlanCheck', plan_remove:'askPlanRemove', plan_set:'askPlanSet', plan_shrink:'askPlanShrink',
}

const lmAskAddress = '127.0.0.1:1234'

function estimatePlanID(scope) {
  if (typeof scope !== 'string' || scope.length !== 110) return null
  const [prefix,id,digest] = scope.split(':')
  return prefix === 'estimate' && chatTicket(id) && /^[a-f0-9]{64}$/.test(digest) ? id : null
}

export function askEstimatePageMatches(data, {id,drive,model,engine,offset}, now = Date.now()) {
  const start = Number(offset)
  if (![id,drive,model].every(chatTicket) || new Set([id,drive,model]).size !== 3 ||
      !['ollama','lmstudio'].includes(engine) || String(start) !== offset ||
      !Number.isSafeInteger(start) || start < 0 || start % 32 ||
      data?.id !== id || data.drive !== drive || data.model !== model || data.engine !== engine ||
      Object.keys(data).length !== 7 || data.offset !== start || !Array.isArray(data.estimates) ||
      data.estimates.length > 32 || (data.next_offset !== null &&
        (!Number.isSafeInteger(data.next_offset) || data.next_offset !== start + 32))) return false
  const ids = new Set([id,drive,model])
  for (const row of data.estimates) {
    if (!chatTicket(row?.plan_id) || ids.has(row.plan_id) || Object.keys(row).length !== 6 ||
        estimatePlanID(row.scope) !== row.plan_id || typeof row.repo !== 'string' ||
        !/^[\w.-]{1,128}\/[\w.-]{1,128}$/.test(row.repo) || row.repo.split('/').some(s => s === '.' || s === '..') ||
        typeof row.revision !== 'string' || !/^[a-f0-9]{40}$/.test(row.revision) ||
        !Number.isSafeInteger(row.expires_at) || row.expires_at > 8640000000000 || row.expires_at*1000 <= now ||
        !Number.isSafeInteger(row.download_bytes) || row.download_bytes < 0) return false
    ids.add(row.plan_id)
  }
  return true
}

export function ollamaAskPhrase(scope, engine = 'ollama') {
  if (engine !== 'ollama' && engine !== 'lmstudio') return null
  const address = engine === 'lmstudio' ? lmAskAddress : '127.0.0.1:11434'
  if (scope === 'question') return 'ASK ' + address
  if (scope === 'models') return 'MODELS ' + address
  if (scope === 'drives') return 'DRIVES ' + address
  if (scope === 'inventory') return 'INVENTORY ' + address
  if (estimatePlanID(scope)) return 'ESTIMATE ' + address
  return null
}

// Match clean_field's scalar bound and display controls without truncating.
export function ollamaAskValid(text) {
  return typeof text === 'string' && text.length <= 4000 && !!text.trim() &&
    !/[\p{Cc}\p{Cs}\u061c\u200e\u200f\u2028-\u202e\u2066-\u2069]/u.test(text) &&
    Array.from(text).length <= 2000
}

function askAllowed(action, scope) {
  if (estimatePlanID(scope)) return action === 'plan_save'
  return typeof action === 'string' && Object.hasOwn(askLabels, action) &&
    (scope === 'inventory' || (scope === 'models' && action === 'list_models') ||
      (scope === 'drives' && action === 'list_drives'))
}

export function askPreviewMatches(data, {id, drive, model, engine, prompt, scope}) {
  if (![id,drive,model].every(chatTicket) || new Set([id,drive,model]).size !== 3 ||
      !['ollama','lmstudio'].includes(engine) || !ollamaAskPhrase(scope,engine) || !ollamaAskValid(prompt) ||
      data?.id !== id || data.drive !== drive || data.model !== model || data.engine !== engine ||
      data.scope !== scope || Object.keys(data).length !== 6 || !Array.isArray(data.actions)) return false
  const {actions} = data
  return actions.length <= Object.keys(askLabels).length && new Set(actions).size === actions.length &&
    (scope === 'inventory' || actions.length === (scope === 'question' ? 0 : 1)) &&
    actions.every(action => askAllowed(action,scope))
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
  return renewedOllamaReview(data, fields) && askReplyMatches(data, fields, 10)
}

// LM Studio consumes the comparison. A response can never issue another grant.
export function lmstudioAskMatches(data, fields) {
  return providerReceipt(data, fields) && !('inquiry' in data) && askReplyMatches(data, fields, 9)
}

function askReplyMatches(data, fields, count) {
  const {scope} = fields
  if (data.scope !== scope || !ollamaAskPhrase(scope) ||
    !Array.isArray(data.inspections) || data.inspections.length > 6 ||
    !data.inspections.every(a => askAllowed(a,scope))) return false
  if (data.kind === 'limit') return Object.keys(data).length === count + 1 && data.text === '' &&
    (scope === 'inventory' || (data.summary?.blocked_previews === 0 &&
      data.summary.approval_previews === (estimatePlanID(scope) ? data.inspections.length : 0))) &&
    askSummaryMatches(data.summary, data.inspections.length)
  return Object.keys(data).length === count && ['answer','question'].includes(data.kind) && ollamaAskValid(data.text)
}

// Escape stops either pending provider request via the dialog's dismiss handler.
let interruptOllamaMemory

function ollamaMemoryReview(model, candidate, context, inquiry, cancel, loadOnly = false) {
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
    const result = await providerActionRequest('ollamamemory', fields, context, drive, model)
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
  const unload = loadOnly ? null : choice('ollamaUnload', w.ollamaUnload, w.ollamaUnloadHint)
  const selected = () => load.radio.checked ? 'load' : unload?.radio.checked ? 'unload' : null
  typed.oninput = () => { apply.disabled = typed.value !== ollamaMemoryPhrase(selected()) }
  sheet(w.ollamaManage, el('div', 'ollamaMemoryReview', details(),
    el('p', 'muted providerWindow', w.providerWindow),
    el('p', '', w.ollamaMemoryScope), load.label, unload?.label ?? null, warning(w.ollamaMemoryDisclosure),
    el('label', '', instruction, typed)), actions(back, apply))
  back.focus({preventScroll:true})
}

async function providerActionRequest(op, fields, context, drive, model, lmRecheck) {
  const bridge = window.webkit.messageHandlers.library
  const lm = op === 'lmstudioask'
  const ask = lm || op === 'ollamaask'
  const matches = lm ? lmstudioAskMatches : ask ? ollamaAskMatches : ollamaMemoryMatches
  let interrupted = false, interrupt, reply, recovery
  const stop = button(w.ollamaStopMemory, () => {
    if (interrupted || !stop.isConnected) return
    interrupted = true
    stop.disabled = true
    stop.textContent = w.stopping
    try { interrupt = bridge.postMessage({op:'interrupt'}).catch(() => {}) } catch {}
  }, ask ? 'ollamaAskStop' : 'ollamaMemoryStop')
  interruptOllamaMemory = () => stop.click()
  busy = true
  sheet(lm ? w.lmstudioAsking : ask ? w.ollamaAsking : fields.action === 'load' ? w.ollamaLoading : w.ollamaUnloading,
    fact(w.providerAddress, lm ? lmAskAddress : ollamaAddress), el('progress', ''), actions(stop))
  try {
    try {
      reply = await bridge.postMessage({op, ...fields})
      if (!interrupted && !offline && active === drive && reply && Object.keys(reply).length === 1 &&
        matches(reply.result, {...fields, context})) return reply.result
    } catch {
      // Losing the reply cannot prove whether the provider applied a change.
    }
    stop.disabled = true
    recovery = await providerActionRecovery(message => bridge.postMessage(message), reply, interrupted, await interrupt)
  } finally {
    interruptOllamaMemory = null
    busy = false
  }
  const stopped = recovery === 'interrupted'
  const retry = (stopped || recovery === 'expired') && active === drive && !offline ?
    (lm ? lmRecheck?.() : providerRecheckButton(drive,model,{drive:fields.drive,model:fields.model,context})) : null
  if (recovery === 'expired') return expiredProviderSheet(retry, !ask)
  const message = lm ? (stopped ? w.lmstudioAskInterrupted : w.lmstudioAskFailed) :
    ask ? (stopped ? w.ollamaAskInterrupted : w.ollamaAskFailed) :
    (stopped ? w.ollamaMemoryInterrupted : w.ollamaMemoryFailed)
  const notice = el('p', 'error ' + (lm ? 'ollamaAskError lmstudioAskError' :
    ask ? 'ollamaAskError' : 'ollamaMemoryError'), message)
  notice.role = 'alert'
  sheet(lm ? w.lmstudioAsk : ask ? w.ollamaAsk : w.ollamaManage, notice,
    ask ? null : warning(w.ollamaCheckState),
    recovery === 'workerStopped' ? el('p', 'workerStopped', w.WORKER_STOPPED) :
      recovery === 'uncertain' ? warning(w.providerStopUncertain) : null,
    actions(close(), retry))
}

function ollamaAskButton(model, candidate, context, inquiry, cancel) {
  return button(w.ollamaAsk, () => providerAskReview(model, candidate, context, inquiry, cancel), 'ollamaAsk')
}

function providerAskReview(model, candidate, context, inquiry, cancel, engine = 'ollama', lmSelection) {
  const drive = active
  const lm = engine === 'lmstudio'
  if (busy || !reviewing || offline || !drive || !chatTicket(inquiry?.id) ||
      inquiry.address !== (lm ? lmAskAddress : ollamaAddress)) return cancel()
  const binding = {id:inquiry.id, drive:drive.id, model:model.id}
  const current = () => !offline && active === drive && drive.id === binding.drive &&
    model.id === binding.model && inquiry.id === binding.id
  const prompt = el('textarea', 'ollamaAskPrompt')
  prompt.rows = 3
  prompt.setAttribute('aria-describedby', 'askInvalid')
  const error = el('p', 'error ollamaAskInvalid')
  error.id = 'askInvalid'
  error.role = 'alert'
  const permissions = el('fieldset', 'spaceUses ollamaAskScopes', el('legend', '', w.ollamaAskAccess))
  const hint = el('p', 'muted ollamaAskHint')
  hint.id = 'askScopeHint'
  hint.setAttribute('aria-live', 'polite')
  permissions.setAttribute('aria-describedby', hint.id)
  const choices = [
    ['question','ollamaAskQuestionScope',w.ollamaAskQuestionHint],
    ['models','ollamaAskModels',w.ollamaAskModelsHint],
    ['drives','ollamaAskDrives',w.ollamaAskDrivesHint],
    ['estimate','ollamaAskEstimate',w.ollamaAskEstimateHint],
    ['inventory','ollamaAskInventory',w.ollamaAskPermissions],
  ].map(([value,label,description]) => {
    const radio = el('input', label)
    radio.type = 'radio'
    radio.name = 'askScope'
    radio.value = value
    radio.autocomplete = 'off'
    radio.checked = value === 'question'
    permissions.append(el('label', 'option', radio, el('strong', '', w[label])))
    return {radio,value,description}
  })
  const selected = () => choices.find(choice => choice.radio.checked)
  const estimates = el('div', 'askEstimates')
  const estimateStatus = el('p', 'muted')
  estimateStatus.role = 'status'
  let choice = null, expiry
  function scope() {
    if (selected()?.value !== 'estimate') return selected()?.value
    if (choice?.radio.checked && choice.radio.isConnected && choice.prompt === prompt.value &&
        choice.row.expires_at * 1000 > Date.now()) return choice.row.scope
    return null
  }
  const instruction = el('span', '')
  const typed = el('input', 'rename ollamaAskConfirmation')
  for (const field of [prompt,typed]) {
    field.autocomplete = 'off'
    field.autocapitalize = 'off'
    field.setAttribute('autocorrect', 'off')
    field.spellcheck = false
  }
  const previewResult = el('div', '')
  previewResult.role = 'status'
  let revision = 0, pending = false
  const reset = () => {
    revision++
    clearTimeout(expiry)
    if (choice) choice.radio.checked = false
    choice = null
    typed.value = ''
    previewResult.replaceChildren()
  }
  const clear = () => {
    reset()
    estimates.replaceChildren()
    prompt.value = ''
    for (const {radio,value} of choices) radio.checked = value === 'question'
    instruction.textContent = ''
    dialog.removeEventListener('close', clear)
  }
  const back = button(w.cancel, () => {
    if (pending || busy || !back.isConnected) return
    clear()
    return cancel()
  }, 'ollamaAskCancel')
  function wait(waiting) {
    pending = prompt.disabled = typed.disabled = permissions.disabled = back.disabled = waiting
    for (const field of estimates.querySelectorAll('button,input')) field.disabled = waiting
    validate()
  }
  async function invalidate(data) {
    clear()
    if (data === expiredInquiry) return retireExpiredInquiry(drive, model,
      lm ? lmSelection : {drive:binding.drive,model:binding.model,context})
    reviewing = false
    if (await request('cancel', {}, null) === undefined) return
    problem('CHECK_INCOMPLETE')
  }
  async function listEstimates(start) {
    if (busy || pending || !reviewing || !dialog.open || !estimates.isConnected ||
        selected()?.value !== 'estimate') return
    if (!current()) return back.click()
    reset()
    const submitted = revision
    const fields = {...binding, engine, offset:String(start)}
    estimates.replaceChildren()
    estimateStatus.textContent = w.askPreviewWorking
    wait(true)
    const data = await request('askestimates', fields, null)
    wait(false)
    if (!estimates.isConnected || !dialog.open || !reviewing) return clear()
    if (!current() || submitted !== revision || selected()?.value !== 'estimate' ||
        !askEstimatePageMatches(data,fields)) return invalidate(data)
    estimateStatus.textContent = ''
    if (!data.estimates.length) estimates.append(el('p','askEstimateEmpty',w.askEstimateEmpty))
    for (const row of data.estimates) {
      const radio = el('input','askEstimateChoice')
      radio.type = 'radio'
      radio.name = 'cachedEstimate'
      radio.autocomplete = 'off'
      radio.onchange = () => {
        if (busy || pending || !reviewing || !radio.isConnected || !radio.checked ||
            !dialog.open || selected()?.value !== 'estimate') return
        reset()
        radio.checked = true
        choice = {row,radio,prompt:prompt.value}
        function checkExpiry() {
          const remaining = row.expires_at * 1000 - Date.now()
          if (remaining > 0) {
            expiry = setTimeout(checkExpiry, Math.min(remaining, 2147483647))
          } else {
            reset()
            estimateStatus.textContent = w.approvalExpired
            validate()
          }
        }
        estimateStatus.textContent = ''
        checkExpiry()
        validate()
      }
      estimates.append(el('section','workItem askEstimateRow',
        el('label','option',radio,el('strong','',row.repo)),
        fact(w.revision,row.revision),fact(w.planID,row.plan_id),fact(w.downloadSize,bytes(row.download_bytes)),
        fact(w.expiry,new Date(row.expires_at * 1000).toLocaleString('en-GB'))))
    }
    const page = (label,cls,offset) => {
      const control = button(label, () => control.isConnected && listEstimates(offset), cls)
      return control
    }
    if (start || data.next_offset !== null) estimates.append(actions(
      start ? page(w.savedPrevious,'askEstimatePrevious',start-32) : null,
      data.next_offset !== null ? page(w.savedNext,'askEstimateNext',data.next_offset) : null))
  }
  const preview = button(w.askPreview, async () => {
    if (busy || pending || !reviewing || !preview.isConnected || preview.disabled || !dialog.open ||
        !ollamaAskValid(prompt.value) || !scope()) return
    if (!current()) return back.click()
    const fields = {...binding,engine,prompt:prompt.value,scope:scope()}
    const submitted = revision
    wait(true)
    previewResult.replaceChildren(w.askPreviewWorking)
    const data = await request('askpreview', fields, null)
    wait(false)
    if (!preview.isConnected || !dialog.open || !reviewing) return clear()
    if (!current() || !askPreviewMatches(data, fields)) return invalidate(data)
    if (submitted !== revision || fields.prompt !== prompt.value || fields.scope !== scope()) return invalidate()
    previewResult.replaceChildren(el('section', 'workItem askPreviewResult',
      el('h3', '', w.askPreviewFirst),
      data.actions.length ? el('ul', '', ...data.actions.map(a =>
        el('li', 'askPreviewAction', a === 'plan_save' ? w.askPreviewEstimate : w.disclosureTools[a]))) : el('p', 'askPreviewNone', w.askPreviewNone),
      data.scope === 'inventory' && data.actions.includes('list_models') ? el('p', '', w.askPreviewLater) : null))
    validate()
  }, 'askPreview')
  const valid = () => ollamaAskValid(prompt.value) && typed.value === ollamaAskPhrase(scope(), engine)
  const send = primary(w.ollamaAskSend, async () => {
    if (busy || pending || !reviewing || !send.isConnected || send.disabled || !valid()) return
    if (!current()) return back.click()
    reviewing = false
    send.disabled = true
    const fields = {id:inquiry.id, drive:drive.id, model:model.id, prompt:prompt.value,
      scope:scope(), confirmation:typed.value}
    clear()
    const recheck = lm ? clearResult => providerRecheckButton(drive,model,lmSelection,clearResult) : null
    const result = await providerActionRequest(lm ? 'lmstudioask' : 'ollamaask', fields, context, drive, model, recheck)
    if (result) providerAskResult(model, candidate, context, result, cancel, lm, recheck)
  })
  send.classList.add('ollamaAskSend')
  function validate() {
    const invalid = !!prompt.value && !ollamaAskValid(prompt.value)
    error.textContent = invalid ? w.ollamaAskInvalid : ''
    prompt.setAttribute('aria-invalid', String(invalid))
    send.disabled = pending || !valid()
    const phrase = ollamaAskPhrase(scope(),engine)
    typed.disabled = pending || !phrase
    instruction.textContent = phrase ? format('ollamaMemoryType', {phrase}) : w.askEstimateSelect
    preview.disabled = pending || !phrase || !ollamaAskValid(prompt.value)
  }
  prompt.oninput = () => { reset(); validate() }
  typed.oninput = () => {
    if (pending) typed.value = ''
    validate()
  }
  function changeScope() {
    reset()
    const choice = selected()
    hint.textContent = choice?.description ?? ''
    estimates.replaceChildren()
    estimateStatus.textContent = ''
    validate()
    if (choice?.value === 'estimate') listEstimates(0)
  }
  for (const {radio} of choices) radio.onchange = changeScope
  changeScope()
  dialog.addEventListener('close', clear, {once:true})
  sheet(lm ? w.lmstudioAsk : w.ollamaAsk, el('div', lm ? 'ollamaAskReview lmstudioAskReview' : 'ollamaAskReview', modelInfo(model),
    lm ? fact(w.source, candidate.folder || w.providerSelectedFolder) : fact(w.ollamaFolder, candidate.folder),
    lm ? null : fact(w.item, candidate.item),
    fact(w.providerAddress, inquiry.address), fact(w.fitContext, context),
    el('p', 'muted providerWindow', w.providerWindow),
    el('p', '', lm ? w.lmstudioAskScope : w.ollamaAskScope), el('label', '', w.ollamaAskPrompt, prompt), error,
    permissions, hint, estimates, estimateStatus, actions(preview), el('p', 'muted', w.askPreviewLocal), previewResult,
    warning(lm ? w.lmstudioAskPrivacy : w.ollamaAskPrivacy), el('label', '', instruction, typed)), actions(back, send))
  back.focus({preventScroll:true})
}

function ollamaAskSummary(summary, lm, scope) {
  return el('section', 'workItem ollamaAskSummary', el('h3', '', w.askSummaryTitle),
    fact(w.askCompleted, summary.completed_inspections), fact(w.askRejected, summary.rejected_replies),
    fact(w.askApproval, summary.approval_previews), fact(w.askBlocked, summary.blocked_previews),
    summary.approval_previews ? el('p', '', estimatePlanID(scope) ? w.askEstimateReminder : w.askReviewPreview) : null,
    summary.blocked_previews ? el('p', '', w.askBlockedPreview) : null,
    el('p', '', lm ? w.lmstudioAskFresh : w.askNarrow))
}

function providerAskResult(model, candidate, context, result, cancel, lm, recheck) {
  reviewing = !lm
  const next = result.inquiry
  const answer = el('p', 'ollamaAskText', result.kind === 'limit' ?
    (lm ? w.lmstudioAskLimit : w.ollamaAskLimit) : result.text)
  answer.dir = 'auto'
  const title = result.kind === 'question' ? (lm ? w.lmstudioAskQuestion : w.ollamaAskQuestion) :
    result.kind === 'limit' ? (lm ? w.lmstudioAsk : w.ollamaAsk) : (lm ? w.lmstudioAskAnswer : w.ollamaAskAnswer)
  const inspections = result.inspections.map(a => el('li', 'ollamaAskInspection',
    a === 'plan_save' ? w.askReadEstimate : w[askLabels[a]]))
  const panel = el('div', lm ? 'ollamaAskResult lmstudioAskResult' : 'ollamaAskResult',
    modelInfo(model), fact(w.providerAddress, lm ? lmAskAddress : next.address),
    el('section', 'workItem', answer, result.kind === 'limit' ? ollamaAskSummary(result.summary, lm, result.scope)
      : el('p', 'muted', lm ? w.lmstudioAskAdvisory : w.ollamaAskAdvisory)),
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
  if (lm) return sheet(title, panel, actions(close(), recheck(clear)))
  sheet(title, panel, actions(close(),
    button(w.ollamaAskAgain, () => proceed(providerAskReview), 'ollamaAskAgain'),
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
    openChat(drive, model, context, {vault:false, inquiry, candidate})
  })
  start.classList.add('ollamaChatStart')
  start.disabled = true
  field.oninput = () => { start.disabled = field.value !== inquiry.address }
  sheet(w.ollamaChatTitle, el('div', 'ollamaChatReview', modelInfo(model),
    fact(w.ollamaFolder, candidate.folder), fact(w.item, candidate.item),
    fact(w.providerAddress, inquiry.address), fact(w.fitContext, context),
    el('p', 'muted providerWindow', w.providerWindow),
    el('p', '', w.ollamaChatScope), warning(w.ollamaChatDisclosure), el('p', '', w.ollamaChatPrivacy),
    el('label', '', w.ollamaChatConfirm, field)), actions(back, start))
  back.focus({preventScroll:true})
}

let currentChat

function openChat(drive, model, context, {vault, launch, back, inquiry, candidate}) {
  const bridge = window.webkit.messageHandlers.library
  const fields = {drive:drive.id, model:model.id}
  const seen = new Set(vault ? [] : [inquiry.id])
  const title = vault ? w.vaultChatTitle : w.ollamaChatTitle
  const failed = vault ? w.vaultChatUncertain : w.ollamaChatFailed
  const expired = vault ? w.vaultChatExpired : w.ollamaExpired
  const valid = vault ? vaultPromptValid : ollamaPromptValid
  const matches = vault ? vaultSessionMatches : ollamaSessionMatches
  const stale = () => offline !== vault || active !== drive || drive.id !== fields.drive ||
    model.id !== fields.model || Date.now() >= deadline
  const deadline = Date.now() + 3600000
  const timer = setTimeout(() => end(expired), 3600000)
  let id = inquiry?.id, turn = 0, stream, pending = false, ending, closing = false, interrupt, idleTicket
  let historyBytes = 2 // []
  const limit = () => chatHistoryLimit(turn, historyBytes)
  const status = el('span', 'ollamaProgress', vault ? w.vaultChatStarting : w.ollamaConnecting)
  status.role = 'status'
  const log = el('div', 'ollamaTranscript')
  log.role = 'log'
  log.tabIndex = 0
  log.setAttribute('aria-label', vault ? w.vaultChatTranscript : w.ollamaTranscript)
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
  let stoppedByUser = false
  const stop = button(w.ollamaStop, () => {
    if (!pending || ending || !stop.isConnected || stop.hidden) return
    stoppedByUser = true
    end(w.ollamaStopped)
  }, 'danger ollamaStop')
  const forget = button(vault ? w.vaultChatEnd : w.ollamaClose, () => end(w.ollamaStopped, true),
    vault ? 'vaultChatEnd' : 'ollamaClose')
  const manage = button(w.ollamaEndMemory, () => endForReview(manage, ollamaMemoryReview, w.ollamaEndFailed), 'ollamaEndMemory')
  const restart = button(w.ollamaNewChat, () => endForReview(restart, ollamaChatReview, w.ollamaRestartFailed), 'ollamaNewChat')
  const ask = button(w.ollamaEndAsk, () => endForReview(ask, providerAskReview, w.ollamaEndAskFailed), 'ollamaEndAsk')
  const send = primary(w.ollamaSend, () => {
    if (pending || ending || limit() || !send.isConnected || !valid(prompt.value)) return
    if (stale()) return end(expired)
    const text = prompt.value
    prompt.value = ''
    log.setAttribute('aria-busy', 'true')
    bubble('ollamaUser', w.ollamaYou).textContent = text
    const response = bubble('ollamaAssistant', vault ? safe(model.name) : w.ollama)
    const content = document.createTextNode('')
    response.append(content)
    log.scrollTop = log.scrollHeight
    stream = ollamaStream(id, text => {
      const follow = log.scrollHeight - log.clientHeight - log.scrollTop < 48
      content.appendData(text)
      if (follow) log.scrollTop = log.scrollHeight
    })
    exchange({op:vault ? 'vaultturn' : 'ollamaturn', id, ...fields, prompt:text}, turn + 1)
  })
  send.classList.add('ollamaSend')
  prompt.oninput = () => {
    const invalid = !!prompt.value && !valid(prompt.value)
    error.textContent = invalid ? (vault ? w.vaultChatInvalid : w.ollamaInvalidPrompt) : ''
    prompt.setAttribute('aria-invalid', String(invalid))
    send.disabled = pending || !!ending || !!limit() || invalid || !prompt.value
  }
  prompt.onkeydown = event => {
    if ((event.metaKey || event.ctrlKey) && event.key === 'Enter' && !event.isComposing) {
      event.preventDefault()
      send.click()
    }
  }
  const panel = el('div', 'ollamaOpening',
    el('div', 'ollamaMeta', el('strong', '', safe(model.name)), status, vault ? null : restart),
    el('div', 'muted', vault ? w.vaultChatMemory : w.ollamaMemory), log, prompt, error,
    actions(forget, vault ? null : manage, vault ? null : ask, stop, send))
  sheet(title, panel)
  currentChat = {
    close: () => end(w.ollamaStopped, true),
    delta(event) {
      if (ending) return true
      if (!stale() && pending && stream?.accept(event)) return true
      end(failed)
      return false
    },
  }
  exchange(vault ? {op:'vaultchat', ...launch} : {op:'ollamachat', id, ...fields, confirmation:inquiry.address}, 0)

  function bubble(cls, label) {
    const body = el('div', cls)
    body.dir = 'auto'
    log.append(el('section', 'ollamaMessage', el('strong', 'muted', label), body))
    return body
  }

  async function exchange(message, next) {
    pending = busy = true
    idleTicket = null
    prompt.disabled = send.disabled = true
    stop.hidden = false
    restart.hidden = manage.hidden = ask.hidden = send.hidden = true
    if (vault) forget.hidden = true
    if (next) status.textContent = vault ? w.vaultChatResponding : w.ollamaResponding
    let reply
    try {
      reply = await bridge.postMessage(message)
    } catch {
      // Never echo transport errors, prompts or untrusted service messages.
    }
    pending = false
    if (ending) return finish()
    if (!vault && !next && !stale() && providerReviewExpired(reply)) {
      clearChat(w.PLAN_EXPIRED)
      currentChat = null
      return retireExpiredInquiry(drive, model, {...fields, context})
    }
    if (vault && !next && !stale() && reply?.result === false && Object.keys(reply).length === 1) {
      clearChat(w.cancel)
      currentChat = null
      busy = false
      return back()
    }
    if (stale() || !reply || Object.keys(reply).length !== 1 ||
      !matches(reply.result, {...fields, context, turn:next}, seen) ||
      (next && !stream.publish())) return end(next && !vault ? w.ollamaReplyFailed : failed)
    if (next) historyBytes = stream.historyBytes(historyBytes, message.prompt)
    stream = null
    log.setAttribute('aria-busy', 'false')
    id = reply.result.id
    idleTicket = id
    seen.add(id)
    turn = next
    busy = false
    panel.className = vault ? 'vaultChat ollamaConversation' : 'ollamaConversation'
    stop.hidden = true
    forget.hidden = false
    restart.hidden = vault || turn === 0
    manage.hidden = ask.hidden = vault
    const full = limit()
    status.textContent = full ? w[full] : format('ollamaTurns', {turn})
    prompt.hidden = send.hidden = !!full
    if (!full) {
      prompt.disabled = false
      prompt.focus({preventScroll:true})
    } else log.focus({preventScroll:true})
  }

  function clearChat(reason) {
    ending = reason
    clearTimeout(timer)
    stream = null
    prompt.value = ''
    log.replaceChildren()
    error.textContent = ''
    prompt.disabled = stop.disabled = send.disabled = manage.disabled = ask.disabled = restart.disabled = true
    status.textContent = w.stopping
  }

  async function endForReview(control, review, failure) {
    if (vault || busy || pending || ending || closing || !dialog.open ||
        !chatTicket(id) || idleTicket !== id || control.hidden || control.disabled ||
        !control.isConnected || (control === restart && !turn)) return
    if (stale()) return end(w.ollamaExpired)
    clearChat(failure)
    busy = true
    let reply
    try {
      reply = await bridge.postMessage({op:'ollamaend', id, ...fields})
    } catch {
      return finish()
    }
    // Close or Escape can supersede the review while the worker retires the chat.
    if (closing || stale() ||
      !ollamaEndMatches(reply?.result, {id, ...fields, context}, seen) || Object.keys(reply).length !== 1)
      return finish()
    currentChat = null
    busy = false
    reviewing = true
    review(model, candidate, context, reply.result.inquiry, dismiss)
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
    const acknowledged = providerInterruptConfirmed(await interrupt)
    if (vault) {
      const stopped = await retireVaultChat(message => bridge.postMessage(message), fields, idleTicket)
      if (!stopped) ending = failed
      currentChat = null
      busy = false
      if (closing && stopped) {
        dialog.replaceChildren()
        return dismiss()
      }
      return sheet(title, el('p', stopped ? 'vaultChatEnded' : 'error vaultChatUncertain', ending), actions(close()))
    }
    const cleared = await retireProviderSession(message => bridge.postMessage(message))
    currentChat = null
    busy = false
    if (closing && cleared) {
      dialog.replaceChildren()
      return dismiss()
    }
    const notice = cleared ? el('p', 'ollamaChatEnded', ending) :
      el('p', 'error ollamaChatUncertain', w.ollamaChatUncertain)
    const tokens = ollamaRecheckContext({...fields, context},
      {drive:active?.id, model:model.id, cleared, stopped:stoppedByUser, acknowledged, offline})
    if (tokens !== null) return stoppedOllamaReview(drive,model,{...fields,context:tokens},notice)
    sheet(w.ollamaChatTitle, notice, actions(button(w.close, dismiss, 'ollamaClose')))
  }
}
