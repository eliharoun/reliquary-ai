// Read-only previews. Discovery paths stay in the picker and never become request fields.
function providerForm(model) {
  const drive = active
  const option = (value, text) => {
    const item = el('option', '', text)
    item.value = value
    return item
  }
  const engine = el('select', 'rename providerEngine', option('ollama', w.ollama), option('lmstudio', w.lmstudio))
  const connected = option('connected', w.providerConnected)
  const mode = el('select', 'rename providerMode', option('copy', w.providerCopy), connected)
  const hint = el('p', 'muted', w.providerLinkHint)
  const tokens = el('input', 'rename providerTokens')
  tokens.type = 'number'
  tokens.min = '1'
  tokens.max = '4294967295'
  tokens.step = '1'
  tokens.placeholder = w.autoContext
  const error = el('p', 'error providerError')
  error.role = 'alert'
  function refresh() {
    error.textContent = ''
    tokens.removeAttribute('aria-invalid')
    connected.disabled = mode.disabled = engine.value !== 'lmstudio'
    if (connected.disabled) mode.value = 'copy'
    hint.hidden = mode.value !== 'connected'
  }
  engine.onchange = mode.onchange = tokens.oninput = refresh
  refresh()
  const estimate = primary(w.providerEstimate, () => start('estimate'))
  estimate.classList.add('providerSubmit')
  const show = () => sheet(w.providerCheck, modelInfo(model), el('p', '', w.providerScope),
    el('label', '', w.providerEngine, engine), el('label', '', w.providerMode, mode), hint,
    el('label', '', w.fitContext, tokens), error, actions(close(), estimate),
    el('h3', '', w.providerCompare), el('p', 'muted', w.providerLibrary),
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
    const custom = action === 'folder'
    if (custom && !(await request('choose', {}, null))) return
    const data = await request(custom ? 'discoverfolder' : 'discover', {kind:fields.engine}, w.scanning, failed)
    if (!data) return
    if (active !== drive || !Array.isArray(data.candidates) || !Array.isArray(data.unavailable) ||
      !data.candidates.every(c => c?.source === fields.engine && c.verified === false &&
        typeof c.folder === 'string' && c.folder && (fields.engine === 'ollama'
          ? typeof c.item === 'string' && c.item : c.item === null))) return problem('CHECK_INCOMPLETE')
    const choices = data.candidates.map((c, i) =>
      button(el('span', '', el('bdi', '', safe(c.item || c.folder.split('/').pop())),
        el('span', 'muted', safe(c.folder))),
      () => check({...fields, index:String(i)}, c), 'candidate providerCandidate'))
    sheet(w[fields.engine], el('p', '', choices.length ? w.providerSelect :
      data.unavailable.length && !custom ? w.providerUnavailable : w.noCandidates),
      ...choices, actions(close(), button(w.adjust, show, 'providerAdjust'),
        button(w.customRoot, () => start('folder'), 'providerFolder')))
  }
  async function check(fields, candidate) {
    if (active !== drive) return problem('PLAN_CHANGED')
    const data = await request('providercheck', fields, w.drillWorking, failed)
    if (!data) return
    if (active !== drive || !providerMatches(data, fields)) return problem('CHECK_INCOMPLETE')
    showProviderReport(model, data, candidate, show)
  }
  show()
}

function showProviderReport(model, {engine, mode, report}, candidate, edit) {
  const {inputs, provider:p} = report
  const status = !p ? w['drill_' + report.status] : p.weight_match === null ? w.providerEstimateOnly :
    p.weight_match ? w.providerMatch : w.providerMismatch
  const section = el('div', 'providerResults',
    el('strong', 'providerStatus' + (!candidate || !p ? '' : p.weight_match ? ' providerMatch' : ' providerMismatch'), status),
    modelInfo(model), fact(w.providerEngine, w[engine]),
    fact(w.providerMode, mode === 'connected' ? w.providerConnected : w.providerCopy),
    candidate ? fact(w.source, candidate.folder) : null, candidate?.item ? fact(w.item, candidate.item) : null)
  if (!p) section.append(el('p', '', w.providerNoCheck))
  else {
    const amount = fact(w.providerCopyBytes, bytes(p.weight_copy_bytes))
    amount.classList.add('providerCopyBytes')
    section.append(amount, el('p', 'muted', w.providerOverhead))
    if (p.requires_drive) section.append(el('p', 'providerRequiresDrive', w.providerRequiresDrive))
    section.append(fact(w.fitContext, inputs.context), fact(w.modelFilesSize, bytes(inputs.weight_bytes)),
      el('p', '', p.installation_checked ?
        format('providerTested', {version:p.tested_cli_version}) : w.providerUnknown))
  }
  sheet(w.providerCheck, section, warning(w.providerLimit), raw(w.technical, report),
    actions(close(), button(w.adjust, edit, 'providerAdjust')))
}
