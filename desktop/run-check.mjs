// This read-only report can never authorize a launch, even if a signed
// measurement exists for the selected model and runtime.
export function qualificationNotes(runtime) {
  const verdict = runtime?.qualification
  if (!['unqualified','mismatch','matched'].includes(verdict)) return null
  const notes = [verdict]
  if (verdict === 'matched') {
    if (!runtime.pinned) notes.push('version')
    if (!runtime.cache_verified) notes.push('cache')
    if (!runtime.cache_space_sufficient) notes.push('cacheSpace')
    else if (!runtime.local_space_sufficient) notes.push('space')
  }
  return notes
}

function qualificationView(runtime) {
  const notes = qualificationNotes(runtime)
  if (!notes) return warning(w.runFailed)
  return el('section', 'runtimeQualification',
    el('h3', '', w.releaseReview),
    ...notes.map(key => key === 'matched' ? el('p', '', w.releaseNotes[key]) : warning(w.releaseNotes[key])))
}

function validRunCandidate(r, version) {
  const digest = s => typeof s === 'string' && /^[a-f0-9]{64}$/.test(s)
  const count = n => Number.isSafeInteger(n) && n >= 0
  const flag = b => typeof b === 'boolean'
  if (!qualificationNotes(r) || r.pinned !== Boolean(version) ||
    (version && version !== r.version) || typeof r.version !== 'string' || !/^v(0|[1-9]\d*)(\.(0|[1-9]\d*)){2}$/.test(r.version) ||
    !['macos-arm64-metal','linux-x64-cpu','linux-arm64-cpu'].includes(r.target) ||
    typeof r.commit !== 'string' || !/^[a-f0-9]{40}$/.test(r.commit) || r.loader_verified !== false || r.launch_authorized !== false ||
    ![r.signer,r.server_sha256,r.source_manifest_sha256,r.manifest_sha256].every(digest) ||
    ![r.code_bytes,r.library_count,r.required_library_count,r.session_peak_bytes,
      r.cache_peak_bytes,r.cache_copy_bytes].every(count) || !r.code_bytes ||
    r.library_count < r.required_library_count || !r.session_peak_bytes ||
    ![r.local_space_sufficient,r.cache_space_sufficient,r.cache_verified].every(flag) ||
    r.cache_verified !== (r.cache_copy_bytes === 0) || r.cache_verified !== (r.cache_peak_bytes === 0) ||
    r.cache_peak_bytes < r.cache_copy_bytes || r.generated_text !== ('previous_generation' in r)) return false
  const old = r.previous_generation
  return !r.generated_text || Boolean(old && typeof old.date === 'string' && count(old.visible_tokens) &&
    count(old.measured_millitokens_per_second) && (!('chat_passed' in old) || flag(old.chat_passed)))
}

export function drillRuntimeMatches(report, fields) {
  return report?.offline === true && report.isolation_verified === false && report.capability_passes === 0 &&
    Array.isArray(report.outcomes) && report.outcomes.every(row => {
      if (row?.execution !== false || row.history !== false) return false
      if (row.status !== 'runtime_checks_pending') return !('runtime' in row)
      return !!fields.key && validRunCandidate(row.runtime, fields.version)
    })
}

export function runMatches(result, {drive, model, context, key, version, signer}) {
  const row = result?.report
  const count = n => Number.isSafeInteger(n) && n >= 0
  const digest = s => typeof s === 'string' && /^[a-f0-9]{64}$/.test(s)
  const flag = b => typeof b === 'boolean'
  if (result?.vault_id !== drive || row?.model_id !== model || row.execution !== false || row.history !== false ||
    (context !== undefined && (!count(context) || !context)) || (version && !key)) return false
  const {status, inputs, runtime:r, drive_read:read} = row
  if (['archive_only','incomplete','too_large','unsupported'].includes(status))
    return !('inputs' in row || 'runtime' in row || 'drive_read' in row)
  if (!['missing_runtime','runtime_checks_pending'].includes(status) ||
    !inputs || ![inputs.context, inputs.weight_files, inputs.weight_bytes].every(n => count(n) && n > 0) ||
    (context !== undefined && context !== inputs.context) || !digest(inputs.inputs_sha256) ||
    !digest(inputs.template_sha256)) return false
  if (status === 'missing_runtime') {
    if ('runtime' in row) return false
  } else {
    if (!key || !validRunCandidate(r, version) || r.signer !== signer) return false
  }
  if ('drive_read' in row) {
    const peak = r ? r.cache_peak_bytes + r.session_peak_bytes : undefined
    if (!read || ![read.bytes_per_second,read.copy_bytes,read.copy_peak_bytes,
      read.required_local_bytes,read.local_shortfall_bytes].every(count) ||
      read.sample_bytes !== 256 * 1024 * 1024 || read.below_threshold !== (read.bytes_per_second < 200000000) ||
      !flag(read.same_volume) || read.runtime_peak_bytes !== peak ||
      read.required_local_bytes !== read.copy_peak_bytes + (peak || 0) + 2 ** 31 ||
      read.local_space_sufficient !== (read.local_shortfall_bytes === 0)) return false
  }
  return true
}

function isInquiryId(id) {
  return typeof id === 'string' && /^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(id)
}

export function providerLoadedMatches(reply, {id, drive, model, engine, context}) {
  return isInquiryId(id) && reply?.id === id && Object.keys(reply).length === 8 &&
    !!drive && reply.vault_id === drive && !!model && reply.model_id === model &&
    ['ollama','lmstudio'].includes(engine) && reply.engine === engine &&
    Number.isSafeInteger(context) && context > 0 && reply.context === context &&
    reply.inventory_match === true && reply.execution === false && reply.history === false
}

// A library comparison binds one discovery index. An estimate has no match verdict.
export function providerMatches(result, {drive, model, engine, mode, context, index, offline}) {
  if (!['ollama','lmstudio'].includes(engine) || (mode !== 'copy' && !(mode === 'connected' && engine === 'lmstudio')) ||
    !drive || !model || result?.engine !== engine || result.mode !== mode ||
    (index !== undefined && (typeof index !== 'string' || !/^(0|[1-9]\d*)$/.test(index) || !Number.isSafeInteger(Number(index)))) ||
    result.index !== (index ?? null)) return false
  if (typeof context === 'string' && /^[1-9]\d*$/.test(context)) context = Number(context)
  if (!runMatches(result, {drive, model, context}) || context > 4294967295) return false
  const {status, inputs, provider:p} = result.report
  if ('inquiry' in result) {
    const offer = result.inquiry
    const address = engine === 'ollama' ? '127.0.0.1:11434' : '127.0.0.1:1234'
    if (offline || p?.weight_match !== true || !isInquiryId(offer?.id) ||
      offer.address !== address || Object.keys(offer).length !== 2) return false
  }
  if (status !== 'missing_runtime') return p === null
  if (inputs.weight_files !== 1 || p?.engine !== engine || p.import_approved !== false ||
    (index === undefined ? p.weight_match !== null : typeof p.weight_match !== 'boolean')) return false
  const needsCopy = !p.weight_match && mode === 'copy'
  if (p.weight_copy_bytes !== (needsCopy ? inputs.weight_bytes : 0) ||
      p.requires_drive !== (!p.weight_match && mode === 'connected')) return false
  if (p.installation_checked === false) return !('tested_cli_version' in p)
  return engine === 'ollama' && p.installation_checked === true &&
    typeof p.tested_cli_version === 'string' && /^\d+\.\d+\.\d+$/.test(p.tested_cli_version)
}

export function ollamaContinuationMatches(data, fields, estimate) {
  if (fields.engine !== 'ollama' || fields.mode !== 'copy' || fields.index !== '0' ||
    !providerMatches(data, fields) || !data.inquiry) return false
  const {inputs, provider} = data.report
  return provider.weight_match === true && provider.installation_checked === true &&
    provider.tested_cli_version === '0.35.1' &&
    ['context','weight_files','weight_bytes','inputs_sha256','template_sha256'].every(k => inputs[k] === estimate[k])
}

function runCheckForm(model) {
  const drive = active
  const tokens = el('input', 'rename runTokens')
  tokens.type = 'number'
  tokens.min = '1'
  tokens.step = '1'
  tokens.placeholder = w.autoContext
  const key = el('input', 'rename runKey')
  const version = el('input', 'rename runVersion')
  const error = el('p', 'error runError')
  error.role = 'alert'
  for (const field of [key, version, tokens]) {
    field.autocomplete = 'off'
    field.spellcheck = false
    field.oninput = () => {
      field.removeAttribute('aria-invalid')
      error.textContent = ''
    }
  }
  const options = el('details', 'runtimeOptions runRuntimeOptions', el('summary', '', w.drillOptional),
    el('p', 'muted', w.drillTrust), el('label', '', w.runtimeKey, key),
    el('label', '', w.runtimeVersion, version))
  const submit = primary(w.runSubmit, check)
  submit.classList.add('runSubmit')
  const show = () => sheet(w.runCheck, modelInfo(model), el('p', '', w.runScope),
    el('label', '', w.fitContext, tokens), options, error, actions(close(), submit))
  function invalid(field, text) {
    if (field !== tokens) options.open = true
    show()
    error.textContent = text
    field.setAttribute('aria-invalid','true')
    field.focus()
  }
  async function check() {
    if (active !== drive) return problem('PLAN_CHANGED')
    if (!tokens.validity.valid || (tokens.value && (!Number.isSafeInteger(tokens.valueAsNumber) ||
      tokens.valueAsNumber > 4294967295))) return invalid(tokens, w.invalidTokens)
    const fields = {drive:drive.id, model:model.id}
    const context = tokens.value ? tokens.valueAsNumber : undefined
    if (context) fields.context = String(context)
    if (key.value.trim() || version.value.trim()) {
      fields.key = kitPublicKey(key.value)
      if (!fields.key) return invalid(key, w.runtimeInvalid)
      const tag = version.value.trim()
      if (tag && (!stableRuntime(tag) || tag.slice(1).split('.').some(n => Number(n) > 4294967295)))
        return invalid(version, w.installVersionInvalid)
      if (tag) fields.version = tag
    }
    error.textContent = ''
    const response = await request('runcheck', fields, w.drillWorking, reply => {
      if (reply.context_exceeded) return invalid(tokens, format('contextOver', reply.context_exceeded))
      if (reply.error === 'INVALID_INPUT') return invalid(tokens, w.invalidTokens)
      if (reply.error === 'IDENTITY_UNCONFIRMED' && fields.key) return invalid(key, w.runIdentity)
      sheet(w.runCheck, modelInfo(model), warning(w[reply.error] || w.runFailed),
        el('p', '', w.runFailed), el('p', 'muted', safe(reply.error)), actions(close(), button(w.adjust, show)))
    })
    if (!response) return
    const data = fields.key ? response.check : response
    if (active !== drive || !runMatches(data, {...fields, context, signer:response.signer}))
      return problem('CHECK_INCOMPLETE')
    showRunCheck(drive, model, data.report, fields, show)
  }
  show()
}

function showRunCheck(drive, model, row, fields, edit) {
  const {runtime:r, inputs, drive_read:read, status} = row
  const section = el('div', 'runResults',
    el('strong', 'runStatus', w['drill_' + status]), modelInfo(model),
    warning(w.runLimits))
  if (inputs) section.append(el('section', 'workItem',
    fact(w.fitContext, inputs.context), fact(w.runWeights, inputs.weight_files),
    fact(w.modelFilesSize, bytes(inputs.weight_bytes)), fact(w.runSelection, inputs.inputs_sha256),
    fact(w.runTemplate, inputs.template_sha256)))
  if (status === 'missing_runtime') section.append(el('p', '', !fields.key ? w.drillSkipped :
    fields.version ? format('runNoPin', {version:fields.version}) : w.runNoMatch))
  if (r) {
    section.append(el('section', 'workItem',
      el('h3', '', r.version + ' · ' + r.target),
      el('p', '', r.pinned ? w.runExact : w.runAutomatic),
      qualificationView(r),
      fact(w.runtimeCommit, r.commit), fact(w.installSigner, r.signer),
      fact(w.runDependencies, r.required_library_count + ' / ' + r.library_count),
      fact(w.runCode, bytes(r.code_bytes)),
      r.cache_verified ? fact(w.runtimeCache, w.verified) : fact(w.runtimeCacheCost, bytes(r.cache_peak_bytes)),
      fact(w.runSession, bytes(r.session_peak_bytes)),
      !r.local_space_sufficient && r.qualification !== 'matched' ? warning(w.runSpace) : null))
    const previous = r.previous_generation
    if (previous) section.append(el('section', 'workItem',
      el('h3', '', w.runPrevious), el('p', 'muted', w.runHistorical),
      fact(w.runWhen, previous.date), fact(w.runVisible, previous.visible_tokens),
      fact(w.runRate, previous.measured_millitokens_per_second / 1000),
      fact(w.runArithmetic, previous.chat_passed == null ? w.unknown :
        previous.chat_passed ? w.runPassed : w.runNotPassed)))
  }
  if (read) section.append(el('section', 'workItem',
    fact(w.drillSpeed, bytes(read.bytes_per_second)),
    read.below_threshold ? el('div', '', el('p', '', w.runSlow),
      fact(w.localRequired, bytes(read.required_local_bytes)),
      !r ? el('p', 'muted', w.runCostUnknown) : null,
      read.same_volume ? warning(w.runSameVolume) : null,
      read.local_shortfall_bytes ? fact(w.shortfall, bytes(read.local_shortfall_bytes)) : null) : null))
  sheet(w.runCheck, section, raw(w.technical, row), actions(close(),
    button(w.adjust, edit, 'runAdjust'),
    ['too_large','unsupported'].includes(status) ? button(w.memoryFit, () => memoryReview(model)) : null,
    inputs ? button(w.runtimeInventory, () => runtimeInventory(drive)) : null))
}
