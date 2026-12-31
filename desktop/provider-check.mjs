// Discovery paths stay in the picker. Import needs a separate, native folder choice.
const ollamaAddress = '127.0.0.1:11434'
const ollamaBuild = '0.35.1'

// A validated estimate can seed a new local check, never a provider grant.
export function ollamaCopyLookup(data, {drive,model,engine,mode,context,index}) {
  const {inputs,provider} = data?.report || {}
  if (engine !== 'ollama' || mode !== 'copy' || index !== undefined ||
    data?.vault_id !== drive || data?.report?.model_id !== model || !drive || !model ||
    data.engine !== engine || data.mode !== mode || data.index !== null || 'inquiry' in data ||
    provider?.engine !== engine || provider.weight_match !== null || provider.import_approved !== false ||
    inputs?.weight_files !== 1 || !Number.isSafeInteger(inputs.context) || inputs.context < 1 ||
    inputs.context > 4294967295 || (context !== undefined && context !== String(inputs.context))) return null
  return {drive,model,engine,mode,context:String(inputs.context)}
}

export function canImportOllama(provider, offline) {
  return offline === false && provider?.engine === 'ollama' && !('lmstudio' in provider) && provider.weight_match === null &&
    provider.installation_checked === true && provider.tested_cli_version === ollamaBuild &&
    provider.import_approved === false && provider.requires_drive === false &&
    Number.isSafeInteger(provider.weight_copy_bytes) && provider.weight_copy_bytes > 0
}

export function ollamaImportMatches(p, {drive, model, context, version, weightBytes}) {
  const digest = value => typeof value === 'string' && /^[a-f0-9]{64}$/.test(value)
  const input = p?.input
  if (!drive || !model || version !== ollamaBuild || input?.action !== 'import_ollama' ||
    input.model !== model || input.version !== version || input.store_probe_bytes !== 32 ||
    !Number.isSafeInteger(input.context) || input.context < 1 || input.context > 4294967295 ||
    String(input.context) !== context ||
    input.port !== 11434 || !digest(input.folder_digest) || Object.keys(input).length !== 7 ||
    p.version !== 1 || p.caller !== 'desktop' || p.vault_id !== drive || p.effect !== 'costly' ||
    p.permanent !== false || p.trust_change !== false || p.offline !== false || p.network !== true ||
    p.execution !== true || p.disclosure !== true || p.download_bytes !== 0 || !digest(p.plan_hash) ||
    typeof p.plan_id !== 'string' || !/^[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(p.plan_id) ||
    p.destination !== ollamaAddress + '/reliquary/' + p.plan_id ||
    ![weightBytes,p.peak_bytes,p.free_bytes,p.created_at,p.expires_at].every(n => Number.isSafeInteger(n) && n > 0) ||
    p.expires_at !== p.created_at + 1800 || p.copy_bytes !== weightBytes ||
    p.peak_bytes < 2 * (weightBytes + 64 * 2 ** 20) || p.free_bytes - p.peak_bytes < 2 ** 31 ||
    !Array.isArray(p.files) || p.files.length !== 1 ||
    ['remote','backup','batch','kit','pack_items','engine_damage','deletions','removal','inverse',
      'web_retry_bytes','removal_history','vault_contents','adoption','evidence_storage'].some(k => k in p))
    return false
  const [file] = p.files
  return file?.path === 'weights.gguf' && file.size === weightBytes && digest(file.sha256)
}

export function ollamaReceiptMatches(receipt, plan) {
  return receipt?.operation_id === plan.plan_id && receipt.vault_id === plan.vault_id &&
    receipt.model_id === plan.input.model && receipt.ollama_tag === 'reliquary/' + plan.plan_id &&
    (!('continuation' in receipt) || receipt.continuation === true) &&
    Object.keys(receipt).length === (receipt.continuation === true ? 5 : 4)
}

// Cancelled downloads can be resumed, but a provider import cannot. A
// missing receipt also cannot establish whether Ollama created the tag.
export function ollamaImportFailureKey(code) {
  if (code === 'CANCELLED') return 'ollamaImportInterrupted'
  if (code === 'WORKER_STOPPED') return 'WORKER_STOPPED'
  return 'ollamaImportUncertain'
}

// An import receipt or an uncertain transport failure cannot grant this check.
// The host asks for the folder again. No path, approval or service ticket is reused.
export function ollamaRecoveryFields(reply, plan, {drive, model}) {
  const attempt = plan?.plan_id
  if (reply?.recoverable !== true || Object.keys(reply).length !== 2 ||
      typeof reply.error !== 'string' || !/^[A-Z][A-Z0-9_]*$/.test(reply.error) ||
      reply.error === 'WORKER_STOPPED' || ![drive,model,attempt].every(inventoryUUID) ||
      plan.vault_id !== drive || plan.input?.action !== 'import_ollama' || plan.input.model !== model ||
      plan.destination !== ollamaAddress + '/reliquary/' + attempt) return null
  return {drive,model,attempt}
}

export function ollamaRecoveryMatches(result, {drive, model, attempt}) {
  return result?.matched === true && Object.keys(result).length === 4 &&
    result.drive === drive && result.model === model && result.attempt === attempt
}

// The native picker supplies the only path. No library index or service authority
// crosses the bridge with this request.
export function lmstudioFolderFields({drive, model, engine, mode, context}) {
  if (engine !== 'lmstudio' || !['copy','connected'].includes(mode)) return null
  return context === undefined ? {drive, model, mode} : {drive, model, mode, context}
}

function providerForm(model, bound = null, initialContext = bound?.context) {
  const drive = active
  const option = (value, text) => {
    const item = el('option', '', text)
    item.value = value
    return item
  }
  const engine = el('select', 'rename providerEngine', option('ollama', w.ollama), option('lmstudio', w.lmstudio))
  const connected = option('connected', w.providerConnected)
  const mode = el('select', 'rename providerMode', option('copy', w.providerCopy), connected)
  if (bound?.engine === 'lmstudio') {
    engine.value = 'lmstudio'
    mode.value = bound.mode
  }
  const hint = el('p', 'muted', w.providerLinkHint)
  const tokens = el('input', 'rename providerTokens')
  tokens.type = 'number'
  tokens.min = '1'
  tokens.max = '4294967295'
  tokens.step = '1'
  tokens.placeholder = w.autoContext
  if (initialContext !== undefined) tokens.value = String(initialContext)
  const quick = button(w.providerQuickVerify, () => {
    if (quick.isConnected && dialog.open && !busy && !reviewing && engine.value === 'ollama')
      return start('verify')
  }, 'providerQuickVerify')
  const shortcut = el('div', 'workItem', quick, el('p', 'muted', w.providerQuickScope))
  const exact = button(w.providerExactFolder, () => {
    if (exact.isConnected && dialog.open && !busy && !reviewing && engine.value === 'lmstudio')
      return start('exact')
  }, 'providerExactFolder')
  const single = el('div', 'workItem', exact, el('p', 'muted', w.providerExactScope))
  const error = el('p', 'error providerError')
  error.role = 'alert'
  function refresh() {
    error.textContent = ''
    tokens.removeAttribute('aria-invalid')
    connected.disabled = mode.disabled = engine.value !== 'lmstudio'
    if (connected.disabled) mode.value = 'copy'
    hint.hidden = mode.value !== 'connected'
    shortcut.hidden = engine.value !== 'ollama'
    single.hidden = engine.value !== 'lmstudio'
  }
  engine.onchange = mode.onchange = tokens.oninput = refresh
  refresh()
  const estimate = primary(w.providerEstimate, () => start('estimate'))
  estimate.classList.add('providerSubmit')
  const show = () => sheet(w.providerCheck, modelInfo(model), el('p', '', w.providerScope),
    el('label', '', w.providerEngine, engine), el('label', '', w.providerMode, mode), hint,
    el('label', '', w.fitContext, tokens), error, actions(close(), estimate),
    el('h3', '', w.providerCompare), shortcut, single, el('p', 'muted', w.providerLibrary),
    actions(button(w.scanLocal, () => start('local'), 'providerLocal'),
      button(w.customRoot, () => start('folder'), 'providerFolder')))
  function invalid(text) {
    show()
    error.textContent = text
    tokens.setAttribute('aria-invalid', 'true')
    tokens.focus()
  }
  function failed(reply) {
    if (reply.context_exceeded) return invalid(format('contextOver', reply.context_exceeded))
    show()
    const cause = reply.error === 'UNSUPPORTED' ? w.providerUnsupported :
      reply.error === 'INVALID_INPUT' ? w.providerFailed : w[reply.error] || w.providerFailed
    error.textContent = cause + ' · ' + safe(reply.error)
  }
  async function start(action) {
    if (active !== drive) return problem('PLAN_CHANGED')
    if (!tokens.validity.valid || (tokens.value && !Number.isSafeInteger(tokens.valueAsNumber)))
      return invalid(w.invalidTokens)
    error.textContent = ''
    const fields = {drive:drive.id, model:model.id, engine:engine.value, mode:mode.value}
    if (tokens.value) fields.context = String(tokens.valueAsNumber)
    if (action === 'estimate') return check(fields)
    if (action === 'exact') {
      const packet = lmstudioFolderFields(fields)
      if (!packet) return problem('INVALID_INPUT')
      const data = await request('lmstudiofolder', packet, w.drillWorking, failed)
      if (data === false) return show()
      return present(data, {...fields, index:'0'}, {source:'lmstudio', item:null})
    }
    return discover(fields, action === 'folder' || action === 'verify', null, action === 'verify')
  }
  async function discover(fields, custom, estimate = null, verify = false) {
    if (busy || reviewing || active !== drive) return
    if (custom && !(await request('choose', {}, null))) return
    if (active !== drive) return problem('PLAN_CHANGED')
    const data = await request(custom ? 'discoverfolder' : 'discover', {kind:fields.engine}, w.scanning, failed)
    if (!data) return
    if (active !== drive || !Array.isArray(data.candidates) || !Array.isArray(data.unavailable) ||
      !data.candidates.every(c => c?.source === fields.engine && c.verified === false &&
        typeof c.folder === 'string' && c.folder && (fields.engine === 'ollama'
          ? typeof c.item === 'string' && c.item : c.item === null))) return problem('CHECK_INCOMPLETE')
    const hasModels = data.candidates.length > 0
    const canSuggest = fields.engine === 'ollama' && data.candidates.some(receiptTag)
    const suggest = async (compare = false) => {
      if (busy || active !== drive) return
      const reply = await request('ollamahints', {drive:drive.id, model:model.id}, w.scanning, failed)
      if (!reply) return
      const order = providerHintOrder(reply,fields,data.candidates)
      if (active !== drive || !order) return problem('CHECK_INCOMPLETE')
      if (compare === true) {
        const index = providerHintSelection(reply, fields, data)
        if (index !== null) return check({...fields, index}, data.candidates[index], estimate)
      }
      display({order,indices:new Set(reply.indices),partial:reply.partial})
    }
    function display(hints = null) {
      const suggestions = !canSuggest ? null : hints
        ? el('div', '', el('p', '', hints.indices.size
            ? format('providerHintCount',{count:hints.indices.size}) : w.providerHintNone),
          hints.partial ? el('p', 'muted', w.providerHintPartial) : null)
        : el('div', '', button(w.providerHints, () => suggest(), 'providerHints link'),
          el('p', 'muted', w.providerHintScope))
      sheet(w[fields.engine], el('p', '', hasModels ? w.providerSelect :
        data.unavailable.length && !custom ? w.providerUnavailable : w.noCandidates),
        suggestions,
        hasModels ? localLibraryPicker(data.candidates, (candidate, index) =>
          check({...fields, index}, candidate, estimate), 'providerCandidate', hints) : null,
        actions(close(), button(w.adjust, show, 'providerAdjust'),
          button(w.customRoot, () => discover(fields, true, estimate), 'providerFolder')))
    }
    if (verify && canSuggest) return suggest(true)
    display()
  }
  async function check(fields, candidate, estimate = null) {
    if (active !== drive) return problem('PLAN_CHANGED')
    const data = await request('providercheck', fields, w.drillWorking, failed)
    return present(data, fields, candidate, estimate)
  }
  async function present(data, fields, candidate, estimate = null) {
    if (!data) return
    if (active !== drive || !providerMatches(data, {...fields, offline})) {
      if (data.inquiry) await request('cancel', {}, null)
      return problem('CHECK_INCOMPLETE')
    }
    if ((bound && data.report.inputs && !sameProviderInputs(bound, fields, data.report.inputs)) ||
      (estimate && !sameProviderInputs(estimate, fields, data.report.inputs))) {
      if (data.inquiry) await request('cancel', {}, null)
      return problem('PLAN_CHANGED')
    }
    const lookup = ollamaCopyLookup(data, fields)
    const find = lookup && (() => discover(lookup, true, {...data.report.inputs, ...lookup}, true))
    showProviderReport(model, data, candidate, show, find, providerFitHint(data,fields,model))
  }
  show()
}

function lmstudioReview(section, p) {
  const {repository, mode, source_sha256, compared_sha256} = p.lmstudio
  if (p.weight_match !== true) {
    section.append(el('section', 'workItem lmstudioPlacement', el('h3', '', w.lmstudioPlacement),
      fact(w.lmstudioRepository, repository),
      el('p', '', mode === 'connected' ? w.lmstudioLinked : w.lmstudioSeparate)))
  }
  section.append(el('details', 'lmstudioHashes', el('summary', '', w.lmstudioHashes),
    fact(w.lmstudioSourceHash, source_sha256),
    fact(w.lmstudioComparedHash, compared_sha256 ??
      (p.weight_match === null ? w.lmstudioNotCompared : w.lmstudioNoCandidate))))
}

function showProviderReport(model, {engine, mode, report, inquiry, can_ask_lm, vault_id}, candidate, edit, find, fit) {
  const {inputs, provider:p} = report
  const lm = engine === 'lmstudio'
  const status = !p ? w['drill_' + report.status] : p.weight_match === null ? w.providerEstimateOnly :
    p.weight_match ? w.providerMatch : lm && p.lmstudio.compared_sha256 === null ? w.lmstudioNoCandidate : w.providerMismatch
  const section = el('div', 'providerResults',
    el('strong', 'providerStatus' + (!candidate || !p ? '' : p.weight_match ? ' providerMatch' : ' providerMismatch'), status),
    lm ? el('h3', '', safe(model.name)) : modelInfo(model), fact(w.providerEngine, w[engine]),
    lm && p?.weight_match ? null : fact(w.providerMode, mode === 'connected' ? w.providerConnected : w.providerCopy),
    candidate && !lm ? fact(w.source, candidate.folder) : null, candidate?.item ? fact(w.item, candidate.item) : null)
  if (fit) {
    const drive = active
    const estimate = button(w.memoryFit, () => {
      if (busy || reviewing || currentChat || !estimate.isConnected || !dialog.open) return
      if (active !== drive || report.model_id !== model.id ||
          !fitCopyMatches(drive,model,active,savedModel(rows,model.id))) return problem('PLAN_CHANGED')
      memoryReview(model,false,fit)
    }, 'providerMemoryFit')
    section.append(el('p','',w.providerShortContext),actions(estimate))
  } else if (!p) section.append(el('p', '', w.providerNoCheck))
  else {
    const amount = fact(w.providerCopyBytes, bytes(p.weight_copy_bytes))
    amount.classList.add('providerCopyBytes')
    section.append(amount, el('p', 'muted', w.providerOverhead))
    if (p.requires_drive) section.append(el('p', 'providerRequiresDrive', w.providerRequiresDrive))
    section.append(fact(w.fitContext, inputs.context), fact(w.modelFilesSize, bytes(inputs.weight_bytes)),
      el('p', '', p.installation_checked ?
        format('providerTested', {version:p.tested_cli_version}) : w.providerUnknown))
    if (lm) lmstudioReview(section, p)
  }
  // Closing or adjusting either sheet must retire the one-use worker selection.
  reviewing = !!inquiry
  async function adjust() {
    if (busy) return
    if (inquiry) {
      reviewing = false
      if (await request('cancel', {}, null) === undefined) return
    }
    edit()
  }
  const chat = candidate && engine === 'ollama' && canChatOllama(p, inquiry, offline)
  const askLM = can_ask_lm === true && engine === 'lmstudio' && candidate && inquiry && !offline
  const review = () => providerInquiry(model, engine, mode, inputs, inquiry, adjust, edit, chat ? candidate : null)
  const offer = !candidate && !inquiry && canImportOllama(p, offline)
  if (find) {
    const lookup = button(w.providerFindCopy, () => {
      if (lookup.isConnected && dialog.open) return find()
    }, 'providerFindCopy link')
    section.append(el('p', 'muted', w.providerQuickScope), lookup)
  }
  sheet(w.providerCheck, section, warning(w.providerLimit), lm ? null : raw(w.technical, report),
    inquiry ? el('p', 'muted providerWindow', w.providerWindow) : null,
    offer ? el('p', 'muted', w.ollamaChooseHint) : null,
    actions(close(), button(w.adjust, adjust, 'providerAdjust'),
      offer ? button(w.ollamaImport, () => planOllama(model, report, edit), 'ollamaImport') : null,
      inquiry ? button(w.providerLoaded, review, 'providerLoaded') : null,
      askLM ? button(w.lmstudioAsk, () => providerAskReview(model, candidate, inputs.context,
        inquiry, adjust, 'lmstudio', lmstudioRecheckFields({drive:vault_id,model:report.model_id},mode,inputs)),
        'lmstudioAsk') : null,
      ...(chat ? ollamaReviewButtons(model, candidate, inputs.context, inquiry, adjust) : [])))
}

function ollamaReviewButtons(model, candidate, context, inquiry, cancel) {
  return [
    button(w.ollamaManage, () => ollamaMemoryReview(model, candidate, context, inquiry, cancel), 'ollamaMemoryManage'),
    ollamaAskButton(model, candidate, context, inquiry, cancel),
    button(w.ollamaChatTitle, () => ollamaChatReview(model, candidate, context, inquiry, cancel), 'ollamaChat'),
  ]
}

async function planOllama(model, {provider, inputs}, edit, refreshed = false) {
  if (busy || !canImportOllama(provider, offline)) return
  if (!Number.isSafeInteger(inputs?.context) || inputs.context < 1 || inputs.context > 4294967295)
    return problem('PLAN_CHANGED')
  const drive = active
  // A search can also precede import without an intervening download.
  if (sourceWorkerUsed) {
    return reload(drive.id, 'models', model.id, model.content_id, copy => {
      if (sourceWorkerUsed || offline || !fitCopyMatches(drive,model,active,copy) ||
          copy.total_bytes !== model.total_bytes) return problem('PLAN_CHANGED')
      return planOllama(copy, {provider, inputs}, () => providerForm(copy, null, inputs.context), true)
    })
  }
  const fields = {drive:drive.id, model:model.id, context:String(inputs.context)}
  const folder = await request('ollamafolder', fields, null)
  if (folder === undefined) return
  // Refresh replaced the estimate with a loading sheet. On an explicit
  // picker dismissal, offer the same context without repeating a request.
  if (folder === '') return refreshed ? edit() : undefined
  if (active !== drive || offline || typeof folder !== 'string' || !folder.startsWith('/')) {
    await request('cancel', {}, null)
    return problem('PLAN_CHANGED')
  }
  const plan = await request('ollamaimport', fields, w.pending, reply => {
    sheet(w.ollamaImport, warning(w.ollamaUnavailable), fact(w.ollamaFolder, folder),
      el('p', 'muted', safe(reply.error)), actions(close(), button(w.adjust, edit, 'providerAdjust')))
  })
  if (plan === undefined) return
  if (offline || active !== drive || !ollamaImportMatches(plan, {...fields,
    version:provider.tested_cli_version, weightBytes:provider.weight_copy_bytes})) {
    await request('cancel', {}, null)
    return problem('PLAN_CHANGED')
  }
  reviewing = true
  const typed = el('input', 'rename ollamaConfirmation')
  typed.autocomplete = 'off'
  typed.spellcheck = false
  const cancel = button(w.cancel, async () => {
    if (busy || !reviewing || !cancel.isConnected) return
    reviewing = false
    if (await request('cancel', {}, null) !== undefined) edit()
  }, 'ollamaCancel')
  const tag = 'reliquary/' + plan.plan_id
  const destination = () => el('div', '', fact(w.ollamaFolder, folder),
    fact(w.providerAddress, ollamaAddress), fact(w.ollamaTag, tag), fact(w.fitContext, plan.input.context))
  const expired = () => Date.now() >= plan.expires_at * 1000
  const approve = primary(w.ollamaApprove, async () => {
    if (busy || !reviewing || !approve.isConnected || approve.disabled || expired() ||
      typed.value !== ollamaAddress) return
    if (offline || active !== drive) return cancel.click()
    reviewing = false
    approve.disabled = true
    sequence = -1
    operation = {id:plan.plan_id, online:true, ollama:true, summary:destination()}
    const failure = (reply, uncertain = false) => {
      const {error} = reply
      const key = ollamaImportFailureKey(error)
      const known = typeof error === 'string' && /^[A-Z][A-Z0-9_]*$/.test(error) && Object.hasOwn(w,error)
      const check = known && !uncertain && active === drive && ollamaRecoveryFields(reply, plan, fields)
      reviewing = !!check
      const recover = check ? button(w.ollamaRecover, async () => {
        if (busy || !reviewing || !dialog.open || !recover.isConnected || recover.disabled ||
            active !== drive || drive.id !== check.drive || model.id !== check.model) return
        recover.disabled = true
        reviewing = false
        const result = await request('ollamarecover', check, w.ollamaRecoveryChecking)
        if (!dialog.open) return
        const current = active === drive && drive.id === check.drive && model.id === check.model
        if (current && result === false) return failure(reply)
        const matched = current && ollamaRecoveryMatches(result, check)
        sheet(w.ollamaRecover, matched ? el('div', 'ollamaRecoveryMatch', success(w.ollamaRecoveryMatch)) :
          el('p', 'error ollamaRecoveryUnknown', w.ollamaRecoveryUnknown),
          result === undefined ? el('p', 'error workerStopped', w.WORKER_STOPPED) : null,
          destination(), fact(w.ollamaWeightHash, plan.files[0].sha256),
          el('p', 'muted', w.ollamaRecoveryScope), actions(close()))
      }, 'ollamaRecover') : null
      sheet(w.failed, el('p', 'error ollamaImportError' + (key === 'WORKER_STOPPED' ? ' workerStopped' : ''), w[key]),
        warning(w.ollamaRemnants), destination(), uncertain ? warning(w.providerStopUncertain) : null,
        known && key === 'ollamaImportUncertain' && error !== 'CHECK_INCOMPLETE' ? el('p', '', w[error]) : null,
        known ? el('p', 'muted', error) : null, check ? el('p', '', w.ollamaRecoveryHint) : null,
        actions(close(), recover))
    }
    const confirmation = typed.value
    typed.value = ''
    const out = await request('approve', {hash:plan.plan_hash, confirmation},
      w.ollamaWorking, failure)
    operation = null
    if (out === undefined) return
    if (!ollamaReceiptMatches(out, plan)) {
      const bridge = window.webkit.messageHandlers.library
      busy = true
      try {
        const status = await providerCleanup(message => bridge.postMessage(message))
        return failure({error:status === 'workerStopped' ? 'WORKER_STOPPED' : 'CHECK_INCOMPLETE'}, status === 'uncertain')
      } finally {
        busy = false
      }
    }
    reviewing = out.continuation === true
    const next = reviewing && !offline && active === drive
    sheet(w.ollamaImported, el('div', 'ollamaImported', success(out.ollama_tag)),
      fact(w.identity, out.model_id), fact(w.receipt, out.operation_id), fact(w.ollamaFolder, folder),
      fact(w.fitContext, plan.input.context),
      el('p', '', w.ollamaChecked), next ? el('p', 'muted', w.ollamaContinueHint) : null,
      actions(close(), next ? button(w.ollamaManage,
        () => reviewImportedOllama(drive, model, folder, out.ollama_tag, inputs, edit),
        'ollamaMemoryManage ollamaContinue') : null))
  })
  approve.classList.add('ollamaApprove')
  approve.disabled = true
  typed.oninput = () => { approve.disabled = typed.value !== ollamaAddress || expired() }
  sheet(w.ollamaTitle, el('div', 'ollamaReview', modelInfo(model), destination(),
    fact(w.ollamaBuild, plan.input.version), fact(w.ollamaWeightHash, plan.files[0].sha256),
    fact(w.bytes, bytes(plan.copy_bytes)), fact(w.peak, bytes(plan.peak_bytes)),
    fact(w.available, bytes(plan.free_bytes)), el('p', 'muted', w.ollamaCosts + ' ' + w.reserve),
    el('p', '', w.ollamaCommand), el('p', '', w.ollamaProbe), warning(w.ollamaDisclosure),
    el('p', '', w.ollamaRemnants), fact(w.expiry, new Date(plan.expires_at * 1000).toLocaleString('en-GB'))),
    raw(w.technical, plan), el('label', '', w.ollamaConfirm, typed), actions(cancel, approve))
  expireReview(approve, plan.expires_at)
  cancel.focus({preventScroll:true})
}

async function reviewImportedOllama(drive, model, folder, tag, inputs, edit) {
  if (busy || !reviewing) return
  reviewing = false
  const fields = {drive:drive.id, model:model.id, engine:'ollama', mode:'copy',
    context:String(inputs.context), index:'0'}
  // The worker supplies the sole candidate. The folder and tag are display-only.
  let issue
  const data = active === drive && !offline ?
    await request('providercheck', fields, w.drillWorking, reply => { issue = reply.error }) : null
  if (offline || active !== drive || !ollamaContinuationMatches(data, fields, inputs)) {
    if (data === undefined && !issue) return
    if (await request('cancel', {}, null) === undefined) return
    return sheet(w.ollamaImported, fact(w.ollamaTag, tag), el('p', 'error ollamaContinueError', w.ollamaContinueFailed),
      issue ? el('p', 'muted', safe(issue)) : null, actions(close()))
  }
  reviewing = true
  const candidate = {folder, item:'manifests/registry.ollama.ai/' + tag + '/latest'}
  ollamaMemoryReview(model, candidate, inputs.context, data.inquiry, async () => {
    if (busy || !reviewing) return
    reviewing = false
    if (await request('cancel', {}, null) !== undefined) edit()
  })
}

// A different reported context is only a suggestion for local comparison.
// Never accept a continuation ticket, service text or any other extra fields.
const inventoryUUID = s => typeof s === 'string' &&
  /^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(s)

function unmatchedInventory(reply, fields) {
  const {id, drive, model, context, engine, followup, confirmation} = fields
  const valid = n => Number.isSafeInteger(n) && n > 0 && n <= 4294967295
  const approved = engine === 'ollama' ? followup === engine && confirmation === ollamaAddress :
    engine === 'lmstudio' && !('followup' in fields) && confirmation === '127.0.0.1:1234'
  return approved && [id,drive,model].every(inventoryUUID) && new Set([id,drive,model]).size === 3 &&
    valid(context) && reply?.id === id && reply.vault_id === drive && reply.model_id === model &&
    reply.engine === engine && reply.context === context && reply.inventory_match === false &&
    reply.execution === false && reply.history === false
}

export function providerObservedContext(reply, fields) {
  const observed = reply?.observed_context
  return unmatchedInventory(reply, fields) && Object.keys(reply).length === 9 &&
    Number.isSafeInteger(observed) && observed > 0 && observed <= 4294967295 &&
    observed !== fields.context ? observed : null
}

export function providerLoadOffer(reply, fields) {
  const offer = reply?.load_review
  if (fields.engine !== 'ollama' || !unmatchedInventory(reply, fields) ||
    Object.keys(reply).length !== 10 || reply.loaded !== false ||
    !inventoryUUID(offer?.id) ||
    [fields.id, fields.drive, fields.model].includes(offer.id) || offer.address !== ollamaAddress ||
    Object.keys(offer).length !== 2) return null
  return offer
}

function providerInquiry(model, engine, mode, inputs, {id, address}, cancel, edit, candidate) {
  const {context} = inputs
  const drive = active
  const endpoint = engine === 'ollama' ? '/api/ps' : '/api/v1/models'
  const details = () => el('div', '', modelInfo(model), fact(w.providerEngine, w[engine]),
    fact(w.fitContext, context), fact(w.providerAddress, address))
  const field = el('input', 'rename providerConfirmation')
  field.autocomplete = 'off'
  field.spellcheck = false
  const back = button(w.cancel, cancel, 'providerCancel')
  const submit = primary(w.providerConfirm, async () => {
    if (busy || !reviewing || !submit.isConnected || submit.disabled || field.value !== address) return
    if (offline || active !== drive) return cancel()
    reviewing = false
    submit.disabled = true
    const fields = {id, drive:drive.id, model:model.id, engine, confirmation:field.value}
    field.value = ''
    if (candidate) fields.followup = 'ollama'
    let rejected = false
    const reply = await request('providerloaded', fields, w.providerWorking, failure => {
      rejected = true
      sheet(w.providerLoaded, warning(w.providerInventoryFailed), el('p', 'muted', safe(failure.error)),
        actions(close(), button(w.adjust, edit, 'providerAdjust')))
    })
    if (rejected || reply === undefined) return
    if (reply === expiredInquiry) return retireExpiredInquiry(drive, model, engine === 'lmstudio' ?
      lmstudioRecheckFields(fields,mode,inputs) : {drive:fields.drive, model:fields.model, context})
    const offer = providerLoadOffer(reply, {...fields, context})
    if (!offline && active === drive && offer) {
      reviewing = true
      const load = button(w.providerReviewLoad, () => {
        if (busy || !reviewing || !load.isConnected || !dialog.open) return
        if (offline || active !== drive) return cancel()
        ollamaMemoryReview(model, candidate, context, offer, cancel, true)
      }, 'providerReviewLoad')
      const back = button(w.cancel, cancel, 'providerCancel')
      sheet(w.providerLoaded, el('section', 'providerNotLoaded',
        el('strong', '', w.providerNotLoaded), details(),
        el('p', '', w.providerLoadNotice)), warning(w.providerAdvisory), actions(back, load))
      back.focus({preventScroll:true})
      return
    }
    const observed = providerObservedContext(reply, {...fields, context})
    if (!offline && active === drive && observed !== null) {
      const adjust = button(w.providerUseObserved, () => {
        if (busy || reviewing || !adjust.isConnected || !dialog.open) return
        if (offline || active !== drive || drive.id !== fields.drive || model.id !== fields.model ||
            model.confirmed !== true) return problem('PLAN_CHANGED')
        const {weight_files,weight_bytes,inputs_sha256,template_sha256} = inputs
        providerForm(model, {drive:drive.id, model:model.id, context:observed, engine, mode,
          weight_files, weight_bytes, inputs_sha256, template_sha256})
      }, 'providerUseObserved')
      return sheet(w.providerLoaded, el('section', 'providerContextMismatch',
        el('strong', '', engine === 'lmstudio' ? w.lmstudioContextMismatch : w.providerContextMismatch),
        details(), fact(w.providerReportedContext, observed),
        el('p', '', w.providerRecheckContext)), warning(w.providerAdvisory), actions(close(), adjust))
    }
    if (offline || active !== drive || !providerLoadedMatches(reply, {...fields, context})) {
      await request('cancel', {}, null)
      return problem('CHECK_INCOMPLETE')
    }
    // The inventory approval is spent. Only the renewed inquiry can open
    // another review, and the user must confirm the new operation separately.
    reviewing = !!reply.inquiry
    sheet(w.providerLoaded, el('strong', 'providerInventoryMatch', w.providerInventoryMatch), details(),
      warning(w.providerAdvisory), el('p', 'muted', w.providerNoChat),
      reviewing ? el('p', 'providerFollowup', w.providerFollowup) : null,
      actions(close(), button(w.adjust, reviewing ? cancel : edit, 'providerAdjust'),
        ...(reviewing ? ollamaReviewButtons(model, candidate, context, reply.inquiry, cancel) : [])))
  })
  submit.classList.add('providerConfirm')
  submit.disabled = true
  field.oninput = () => { submit.disabled = field.value !== address }
  sheet(w.providerInquiry, el('div', 'providerInquiry', details(),
    el('p', 'muted providerWindow', w.providerWindow),
    fact(w.providerRequest, 'GET ' + endpoint), el('p', '', w.providerDisclosure),
    warning(w.providerAdvisory), el('label', '', w.providerTypeAddress, field)), actions(back, submit))
  back.focus({preventScroll:true})
}
