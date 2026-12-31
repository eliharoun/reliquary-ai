// This read-only report can never authorize a launch, even if a signed
// measurement exists for the selected model and runtime.
const releaseCapabilities = ['chat','comparison','codex','claude_code']

export function qualificationNotes(runtime) {
  const verdict = runtime?.qualification
  if (!['unqualified','mismatch','matched'].includes(verdict)) return null
  const flags = runtime.capabilities
  if (!flags || Object.keys(flags).length !== releaseCapabilities.length ||
      !releaseCapabilities.every(key => Object.hasOwn(flags,key) && typeof flags[key] === 'boolean' &&
        (verdict === 'matched' || !flags[key]))) return null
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
    ...notes.map(key => key === 'matched' ? el('p', '', w.releaseNotes[key]) : warning(w.releaseNotes[key])),
    el('div', 'runtimeCapabilities',
      fact(w.runtimeUses.diagnostic, runtime.qualification === 'matched' ? w.releaseApproved : w.releaseBlocked),
      ...releaseCapabilities.map(key => fact(w.runtimeUses[key],
        runtime.capabilities[key] ? w.releaseApproved : w.releaseBlocked))))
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
      if (row?.execution !== false || row.history !== false || 'measurement' in row ||
          ['chat_passed','chat_failed'].includes(row.status)) return false
      if (row.status !== 'runtime_checks_pending') return !('runtime' in row)
      return !!fields.key && validRunCandidate(row.runtime, fields.version)
    })
}

// A diagnostic tests a fixed question. Interactive chat and its capability
// grant are separate. Automatic selection is pinned by each native review.
function drillCandidate(row, fields) {
  const runtime = row?.runtime
  return isInquiryId(row?.model_id) && row.model_id !== fields.drive &&
    runtime?.target === 'macos-arm64-metal' && runtime.qualification === 'matched' &&
    runtime.cache_verified && runtime.local_space_sufficient &&
    runMatches({vault_id:fields.drive,report:row},
      {...fields,model:row.model_id,signer:runtime.signer})
}

export function drillChatFields(scan, fields, collection) {
  if (collection?.native_drill !== true || !isInquiryId(collection.id) ||
      typeof fields?.key !== 'string' || !/^ed25519:[A-Za-z0-9+/]{42}[AEIMQUYcgkosw048]=$/.test(fields.key) ||
      !drillRuntimeMatches(scan,fields)) return null
  const selected = {drive:collection.id,key:fields.key}
  if (fields.version != null) selected.version = fields.version
  return scan.outcomes.some(row => drillCandidate(row,selected)) ? selected : null
}

export function drillChatMatches(result, fields, scan) {
  const report = result?.report
  if (!isInquiryId(fields?.drive) || result?.vault_id !== fields.drive ||
      !drillRuntimeMatches(scan,fields) || report?.offline !== true ||
      !Array.isArray(report.outcomes) || report.outcomes.length !== scan.outcomes.length) return false
  const seen = new Set()
  let passed = 0
  for (const [index,row] of report.outcomes.entries()) {
    const prior = scan.outcomes[index]
    if (!row || row.model_id !== prior.model_id || row.history !== false) return false
    if (!['chat_passed','chat_failed'].includes(row.status)) {
      if (row.execution !== false || 'measurement' in row || (row.status === 'runtime_checks_pending'
        ? !validRunCandidate(row.runtime,fields.version) : 'runtime' in row)) return false
      continue
    }
    const {measurement, ...candidate} = row
    if (row.execution !== true || !validMeasurement(measurement) ||
        Object.keys(measurement).length !== 2 || seen.has(row.model_id) || !drillCandidate(prior,fields) ||
        !drillCandidate({...candidate,status:'runtime_checks_pending',execution:false},fields) ||
        !['context','inputs_sha256','template_sha256','weight_files','weight_bytes']
          .every(k => row.inputs[k] === prior.inputs[k]) ||
        !['version','signer','manifest_sha256','server_sha256','source_manifest_sha256','commit']
          .every(k => row.runtime[k] === prior.runtime[k])) return false
    seen.add(row.model_id)
    if (row.status === 'chat_passed') passed++
  }
  if (report.capability_passes !== passed || report.isolation_verified !== (seen.size > 0)) return false
  const evidence = report.isolation
  if (!seen.size) return report.protection === 'missing' && evidence?.method === 'none'
  return report.protection === 'enforced' && evidence?.application_offline === true &&
    evidence.method === 'mac_sandbox' && evidence.private_ipc === true &&
    ['tcp4','tcp6','udp4','udp6','inherited','dns','resolver_socket','unrelated_ipc']
      .every(channel => evidence[channel] === 'blocked')
}

function validClientPreview(preview, model, inputs) {
  if (!preview || !inputs || Object.keys(preview).length !== 9 ||
    !Number.isInteger(preview.port) || preview.port < 1 || preview.port > 65535) return false
  const origin = 'http://127.0.0.1:' + preview.port
  return preview.model_id === model && preview.inputs_sha256 === inputs.inputs_sha256 &&
    preview.context === inputs.context && preview.context_warning === (inputs.context < 64000) &&
    preview.codex === origin + '/v1/' && preview.claude_code === origin &&
    preview.execution === false && preview.proven === false
}

export function runMatches(result, {drive, model, context, key, version, signer}) {
  const row = result?.report
  const count = n => Number.isSafeInteger(n) && n >= 0
  const digest = s => typeof s === 'string' && /^[a-f0-9]{64}$/.test(s)
  const flag = b => typeof b === 'boolean'
  if (result?.vault_id !== drive || row?.model_id !== model || row.execution !== false || row.history !== false ||
    'measurement' in row ||
    (context !== undefined && (!count(context) || !context)) || (version && !key)) return false
  const {status, inputs, runtime:r, drive_read:read} = row
  if (['archive_only','incomplete','too_large','unsupported'].includes(status))
    return !('inputs' in row || 'runtime' in row || 'drive_read' in row || 'client_preview' in result)
  if (!['missing_runtime','runtime_checks_pending'].includes(status) ||
    !inputs || ![inputs.context, inputs.weight_files, inputs.weight_bytes].every(n => count(n) && n > 0) ||
    (context !== undefined && context !== inputs.context) || !digest(inputs.inputs_sha256) ||
    !digest(inputs.template_sha256)) return false
  if ('client_preview' in result && !validClientPreview(result.client_preview, model, inputs)) return false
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

function validRunKey(key) {
  return typeof key === 'string' && /^ed25519:[A-Za-z0-9+/]{42}[AEIMQUYcgkosw048]=$/.test(key)
}

// The native owner reviews a fresh plan and collects both decisions.
// Never forward a renderer-supplied hash, recording choice or approval.
export function diagnosticFields(result, selection) {
  const {drive, model, key, version} = selection
  if (!isInquiryId(drive) || !isInquiryId(model) || !validRunKey(key) ||
      !version || !runMatches(result, selection)) return null
  const {inputs, runtime:r} = result.report
  if (r?.qualification !== 'matched' || r.target !== 'macos-arm64-metal' || !r.pinned ||
      !r.cache_verified || !r.cache_space_sufficient || !r.local_space_sufficient ||
      inputs.context > 4294967295) return null
  return {drive, model, key, version, context:String(inputs.context),
    inputs:inputs.inputs_sha256, manifest:r.manifest_sha256}
}

export function vaultChatFields(result, selection, offline) {
  if (offline !== true || !selection || selection.drive === selection.model ||
      result?.report?.runtime?.capabilities?.chat !== true) return null
  return diagnosticFields(result, selection)
}

export function approvedClients(runtime) {
  if (!qualificationNotes(runtime)) return []
  const {codex,claude_code} = runtime.capabilities
  return [...(codex ? ['codex'] : []), ...(claude_code ? ['claude-code'] : [])]
}

function validMeasurement(result) {
  return Number.isSafeInteger(result?.visible_tokens) && result.visible_tokens >= 8 && result.visible_tokens <= 64 &&
    Number.isSafeInteger(result.measured_millitokens_per_second) && result.measured_millitokens_per_second > 0
}

export function diagnosticReceiptMatches(result, {drive, model}) {
  return isInquiryId(drive) && isInquiryId(model) && isInquiryId(result?.plan_id) &&
    Object.keys(result).length === 7 && result.vault_id === drive && result.model_id === model &&
    typeof result.plan_hash === 'string' && /^[a-f0-9]{64}$/.test(result.plan_hash) &&
    validMeasurement(result) && typeof result.chat_passed === 'boolean'
}

function servingPromptValid(prompt) {
  return typeof prompt === 'string' && prompt.length <= 4096 && !!prompt.trim() &&
    !/[\p{Cc}\p{Cs}\u061c\u200e\u200f\u2028-\u202e\u2066-\u2069]/u.test(prompt) &&
    new TextEncoder().encode(prompt).length <= 4096
}

// Request a fresh native review. The renderer cannot supply an approval,
// executable, credential, address, port, recording preference or command line.
export function servingFields(result, selection, client, prompt, second) {
  if (!result?.client_preview || !['codex','claude-code'].includes(client) ||
      !servingPromptValid(prompt)) return null
  const fields = diagnosticFields(result, selection)
  if (!fields || !approvedClients(result.report.runtime).includes(client)) return null
  if (second === undefined) return {...fields, client, prompt}
  if (!isInquiryId(second) || [fields.drive, fields.model].includes(second)) return null
  return {...fields, client, prompt, second}
}

function servingAnswerValid(answer) {
  return typeof answer === 'string' && answer.length <= 1048576 && !!answer.trim() &&
    !/[\u0000-\u0008\u000b-\u001f\u007f-\u009f\p{Cs}\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/u.test(answer) &&
    new TextEncoder().encode(answer).length <= 1048576
}

export function servingReceiptMatches(result, {drive, model, client, second}) {
  if (!isInquiryId(drive) || !isInquiryId(model) || !['codex','claude-code'].includes(client) ||
    result?.drive !== drive || result.model !== model || result.client !== client ||
    typeof result.plan_hash !== 'string' || !/^[a-f0-9]{64}$/.test(result.plan_hash)) return false
  if (second === undefined) return Object.keys(result).length === 5 && servingAnswerValid(result.answer)
  return isInquiryId(second) && ![model,drive].includes(second) && result.second === second &&
    Object.keys(result).length === 6 && Array.isArray(result.answers) && result.answers.length === 2 &&
    servingAnswerValid(result.answers[0]) && servingAnswerValid(result.answers[1])
}

export function servingAlternatives(models, model) {
  const valid = m => isInquiryId(m?.id) && typeof m.name === 'string' && !!m.name &&
    typeof m.content_id === 'string' && /^[a-f0-9]{64}$/.test(m.content_id)
  if (!Array.isArray(models) || !valid(model) || model.confirmed !== true) return []
  const seen = new Set()
  const choices = []
  for (const m of models) {
    if (!valid(m) || seen.has(m.id)) return []
    seen.add(m.id)
    if (m.id === model.id) {
      if (m.confirmed !== true || m.content_id !== model.content_id || m.name !== model.name) return []
    } else if (m.confirmed === true && m.name !== model.name && m.content_id !== model.content_id) {
      choices.push(m)
    }
  }
  return seen.has(model.id) ? choices : []
}

export function providerLoadedMatches(reply, {id, drive, model, engine, context, followup}) {
  if (followup !== undefined) {
    const next = reply?.inquiry
    if (engine !== 'ollama' || followup !== 'ollama' || !isInquiryId(next?.id) ||
      [id,drive,model].includes(next.id) || next.address !== '127.0.0.1:11434' || Object.keys(next).length !== 2)
      return false
  }
  return isInquiryId(id) && reply?.id === id && Object.keys(reply).length === (followup ? 9 : 8) &&
    !!drive && reply.vault_id === drive && !!model && reply.model_id === model &&
    ['ollama','lmstudio'].includes(engine) && reply.engine === engine &&
    Number.isSafeInteger(context) && context > 0 && reply.context === context &&
    reply.inventory_match === true && reply.execution === false && reply.history === false
}

function lmstudioEvidence(p, model, mode) {
  const data = p.lmstudio
  const sha = value => typeof value === 'string' && /^[0-9a-f]{64}$/.test(value)
  if (!isInquiryId(model) || !data || Object.keys(data).length !== 4 ||
      data.repository !== 'reliquary/' + model || data.mode !== mode || !sha(data.source_sha256)) return false
  // A library folder without one identifiable weight has no digest to show.
  if (data.compared_sha256 === null) return p.weight_match !== true
  return p.weight_match !== null && sha(data.compared_sha256) &&
    p.weight_match === (data.source_sha256 === data.compared_sha256)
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
  if ('can_ask_lm' in result && (result.can_ask_lm !== true || engine !== 'lmstudio' ||
    offline !== false || index === undefined || !result.inquiry)) return false
  if ('inquiry' in result) {
    const offer = result.inquiry
    const address = engine === 'ollama' ? '127.0.0.1:11434' : '127.0.0.1:1234'
    if (offline || p?.weight_match !== true || !isInquiryId(offer?.id) ||
      offer.address !== address || Object.keys(offer).length !== 2) return false
  }
  if (status !== 'missing_runtime') return p === null
  if (inputs.weight_files !== 1 || p?.engine !== engine || p.import_approved !== false ||
    (index === undefined ? p.weight_match !== null : typeof p.weight_match !== 'boolean')) return false
  if (engine === 'lmstudio' ? !lmstudioEvidence(p, model, mode) : 'lmstudio' in p) return false
  const needsCopy = !p.weight_match && mode === 'copy'
  if (p.weight_copy_bytes !== (needsCopy ? inputs.weight_bytes : 0) ||
      p.requires_drive !== (!p.weight_match && mode === 'connected')) return false
  if (p.installation_checked === false) return !('tested_cli_version' in p)
  return engine === 'ollama' && p.installation_checked === true &&
    typeof p.tested_cli_version === 'string' && /^\d+\.\d+\.\d+$/.test(p.tested_cli_version)
}

// Carry only editable settings. A failed fit cannot preserve a provider
// comparison index, selected path or permission to contact a service.
export function providerFitHint(data, fields, selected) {
  if (selected?.confirmed !== true || selected.id !== fields?.model ||
      !isInquiryId(fields.drive) || !isInquiryId(fields.model) || fields.drive === fields.model ||
      data?.report?.status !== 'too_large' || 'inquiry' in data ||
      (fields.context !== undefined && (typeof fields.context !== 'string' ||
        !/^[1-9]\d*$/.test(fields.context))) || !providerMatches(data,fields)) return null
  return {context:fields.context === undefined ? undefined : Number(fields.context),
    provider:{engine:fields.engine,mode:fields.mode}}
}

export function ollamaContinuationMatches(data, fields, estimate) {
  if (fields.engine !== 'ollama' || fields.mode !== 'copy' || fields.index !== '0' ||
    !providerMatches(data, fields) || !data.inquiry) return false
  const {inputs, provider} = data.report
  return provider.weight_match === true && provider.installation_checked === true &&
    provider.tested_cli_version === '0.35.1' &&
    ['context','weight_files','weight_bytes','inputs_sha256','template_sha256'].every(k => inputs[k] === estimate[k])
}

// A readiness check can prefill a local comparison. Never copy a signing
// key, runtime selection, library index or approval into the provider flow.
function validProviderChoice(provider) {
  const {engine,mode} = provider ?? {}
  return ['ollama','lmstudio'].includes(engine) && Object.keys(provider).length === 2 &&
    (mode === 'copy' || (engine === 'lmstudio' && mode === 'connected'))
}

export function providerFromReadiness(result, fields, selected) {
  if (selected?.confirmed !== true || selected.id !== fields?.model ||
    !isInquiryId(fields.drive) || !isInquiryId(fields.model) || fields.drive === fields.model ||
    !runMatches(result, fields) ||
    'provider' in result.report || ['inquiry','engine','index','mode','can_ask_lm'].some(k => k in result))
    return null
  const {status, runtime} = result.report
  if (status !== 'missing_runtime' && !(status === 'runtime_checks_pending' &&
      validRunKey(fields.key) && runtime.qualification !== 'mismatch' && !runtime.capabilities.chat)) return null
  const {context, weight_files, weight_bytes, inputs_sha256, template_sha256} = result.report.inputs
  if (weight_files !== 1 || context > 4294967295) return null
  const bound = {drive:fields.drive, model:fields.model, context, weight_files, weight_bytes, inputs_sha256, template_sha256}
  if (fields.provider === undefined) return bound
  if (!validProviderChoice(fields.provider)) return null
  const {engine,mode} = fields.provider
  return {...bound,engine,mode}
}

export function sameProviderInputs(bound, fields, inputs) {
  return !!bound && !!inputs && fields.drive === bound.drive && fields.model === bound.model &&
    Number.isSafeInteger(inputs.context) && inputs.context > 0 && inputs.context <= 4294967295 &&
    (fields.context === undefined || inputs.context === Number(fields.context)) &&
    ['weight_files','weight_bytes','inputs_sha256','template_sha256'].every(k => inputs[k] === bound[k])
}

// Purpose is a hint for another independent check. Never upgrade an archive
// or infer that a sibling's bytes, fit, or runtime have already been checked.
export function archiveChatCopies(data, fields, model, library) {
  if (model?.confirmed !== true || !isInquiryId(model.id) || fields?.model !== model.id ||
    !isInquiryId(fields.drive) || library?.id !== fields.drive || !Array.isArray(library.models) ||
    typeof model.content_id !== 'string' || !/^[a-f0-9]{64}$/.test(model.content_id) ||
    library.evidence?.[model.id]?.purpose !== 'archive' || data?.report?.status !== 'archive_only' ||
    'provider' in data.report || fields.context > 4294967295 || !runMatches(data, fields)) return []
  const ids = new Set([fields.drive]), locations = new Set(), choices = []
  for (const copy of library.models) {
    if (!isInquiryId(copy?.id) || ids.has(copy.id) || typeof copy.location !== 'string' ||
        !copy.location || locations.has(copy.location)) return []
    ids.add(copy.id)
    locations.add(copy.location)
    if (copy.id === model.id) {
      if (copy.confirmed !== true || copy.content_id !== model.content_id ||
          copy.location !== model.location || copy.name !== model.name) return []
      continue
    }
    const facts = library.evidence[copy.id]
    if (copy.confirmed === true && copy.content_id === model.content_id &&
        typeof copy.name === 'string' && copy.name && facts?.purpose === 'ready' &&
        facts.incomplete_chat === false) choices.push(copy)
  }
  return ids.has(model.id) ? choices : []
}

// A private cache is a copy of one signed target, not permission to start
// it. Pin an automatically selected version for the review and recheck.
export function runCacheSelection(result, fields, selected) {
  if (selected?.confirmed !== true || selected.id !== fields?.model ||
      !isInquiryId(fields.drive) || !isInquiryId(fields.model) || fields.drive === fields.model ||
      !validRunKey(fields.key) || !runMatches(result, fields) || 'provider' in result.report) return null
  const {runtime:r,inputs} = result.report
  if (!r || r.cache_verified || !r.cache_space_sufficient || r.qualification === 'mismatch' ||
      inputs.context > 4294967295) return null
  return {drive:fields.drive, model:fields.model, key:fields.key, version:r.version,
    target:r.target, signer:r.signer, manifest:r.manifest_sha256, server:r.server_sha256,
    source:r.source_manifest_sha256, commit:r.commit, copy:r.cache_copy_bytes,
    peak:r.cache_peak_bytes, context:inputs.context, inputs:inputs.inputs_sha256,
    template:inputs.template_sha256, qualification:r.qualification}
}

export function runCacheRefreshMatches(result, bound, cached) {
  if (!bound || result?.signer !== bound.signer || !runMatches(result.check,bound)) return false
  const {runtime:r,inputs} = result.check.report
  return !!r && !('provider' in result.check.report) && r.pinned && r.target === bound.target &&
    r.manifest_sha256 === bound.manifest && r.server_sha256 === bound.server &&
    r.source_manifest_sha256 === bound.source && r.commit === bound.commit &&
    r.qualification === bound.qualification && inputs.inputs_sha256 === bound.inputs &&
    inputs.template_sha256 === bound.template && r.cache_verified === cached &&
    (cached || (r.cache_space_sufficient && r.cache_copy_bytes === bound.copy && r.cache_peak_bytes === bound.peak))
}

export function runCacheRecheckFields(bound, fields) {
  if (!bound || !fields || ['drive','model','key','signer'].some(k=>fields[k] !== bound[k]) ||
      ['version','context'].some(k=>fields[k] !== undefined && fields[k] !== bound[k]) ||
      (fields.provider !== undefined && !validProviderChoice(fields.provider))) return null
  const {drive,model,key,version,context,signer} = bound
  const selection = {drive,model,key,version,context,signer}
  if (fields.provider) selection.provider = {engine:fields.provider.engine,mode:fields.provider.mode}
  return selection
}

function runCacheButton(drive, model, data, fields, edit) {
  const bound = runCacheSelection(data, fields, model)
  const selection = runCacheRecheckFields(bound,fields)
  if (!selection) return null
  const current = () => active === drive && drive.id === bound.drive &&
    model.id === bound.model && collection?.id === drive.id &&
    fitCopyMatches(drive,model,active,savedModel(rows,model.id))
  const {drive:id, model:modelID, key, version, target, context} = bound
  const pinned = {drive:id, model:modelID, key, version, context:String(context)}
  async function refresh(cached) {
    if (!current()) return problem('PLAN_CHANGED')
    const result = await request('runcheck', pinned, w.drillWorking)
    if (!result) return
    if (!current() || !runCacheRefreshMatches(result,bound,cached)) return problem('PLAN_CHANGED')
    return result.check
  }
  async function recheck() {
    if (busy || reviewing || !dialog.open || !dialog.querySelector('.runCacheRecheck')) return
    const checked = await refresh(true)
    // Preserve only the app choice in the UI. The worker still receives
    // just the exact pinned runtime, model and token count.
    if (checked) showRunCheck(drive,model,checked,selection,
      () => runCheckForm(model, context, {key,version}, selection.provider))
  }
  const review = button(w.cachePreviewCopy, async () => {
    if (busy || reviewing || !dialog.open || !review.isConnected) return
    const checked = await refresh(false)
    if (!checked) return
    const result = await request('cacheengine', {drive:id,version,target,key,mode:'copy'}, w.cacheChecking)
    if (!result) return
    if (!current() || !runCachePlanMatches(result,bound)) {
      await request('cancel',{},null)
      return problem('PLAN_CHANGED')
    }
    engineCacheReview(drive,result.plan,key,() => {
      if (!current()) return problem('PLAN_CHANGED')
      showRunCheck(drive,model,data,fields,edit)
    },{current,recheck})
  }, 'runCacheCopy')
  return el('div','',el('p','muted',w.runCacheScope),actions(review))
}

function runCheckForm(model, initialContext, runtime, provider) {
  const drive = active
  const tokens = el('input', 'rename runTokens')
  tokens.type = 'number'
  tokens.min = '1'
  tokens.step = '1'
  tokens.placeholder = w.autoContext
  if (initialContext !== undefined) tokens.value = String(initialContext)
  const key = el('input', 'rename runKey')
  const version = el('input', 'rename runVersion')
  if (runtime) {
    key.value = runtime.key
    version.value = runtime.version
  }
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
  if (runtime) options.open = true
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
    const selection = {...fields, context, signer:response.signer, provider}
    if (active !== drive || !runMatches(data, selection))
      return problem('CHECK_INCOMPLETE')
    showRunCheck(drive, model, data, selection, show)
  }
  show()
}

function showRunCheck(drive, model, data, fields, edit) {
  const {report:row, client_preview:preview} = data
  const {runtime:r, inputs, drive_read:read, status} = row
  const section = el('div', 'runResults',
    el('strong', 'runStatus', w['drill_' + status]), modelInfo(model),
    warning(w.runLimits))
  if (status === 'archive_only') {
    const choices = archiveChatCopies(data, fields, model, collection)
    if (choices.length) {
      const alternatives = el('section', 'workItem runChatCopies',
        el('h3', '', w.runChatCopies), el('p', 'muted', w.runChatCopyHint))
      for (const {id, name, location} of choices) {
        const open = button(safe(name) + ' · ' + id, () => {
          if (busy || reviewing || currentChat || !dialog.open || !open.isConnected) return
          const current = archiveChatCopies(data, fields, model, collection)
            .find(copy => copy.id === id && copy.name === name && copy.location === location)
          const copy = savedModel(rows, id)
          if (active !== drive || !current || copy?.confirmed !== true || copy.name !== name ||
            copy.content_id !== model.content_id || copy.location !== location) return problem('PLAN_CHANGED')
          runCheckForm(copy, fields.context)
        }, 'link runChatCopy', 'arrow')
        alternatives.append(open)
      }
      section.append(alternatives)
    }
  }
  if (inputs) section.append(el('section', 'workItem',
    fact(w.fitContext, inputs.context), fact(w.runWeights, inputs.weight_files),
    fact(w.modelFilesSize, bytes(inputs.weight_bytes)), fact(w.runSelection, inputs.inputs_sha256),
    fact(w.runTemplate, inputs.template_sha256)))
  if (status === 'missing_runtime') section.append(el('p', '', !fields.key ? w.drillSkipped :
    fields.version ? format('runNoPin', {version:fields.version}) : w.runNoMatch))
  const local = providerFromReadiness(data, fields, model)
  if (local) {
    const open = button(w.providerCheck, () => {
      if (busy || reviewing || currentChat || !dialog.open || !open.isConnected) return
      const copy = savedModel(rows,local.model)
      if (active !== drive || drive.id !== local.drive || collection?.id !== drive.id ||
          !fitCopyMatches(drive,model,active,copy)) return problem('PLAN_CHANGED')
      providerForm(copy,local)
    }, 'runProvider', 'arrow')
    section.append(el('section', 'workItem', el('h3', '', w.runProviderTitle),
      el('p', 'muted', offline ? w.runProviderOffline : w.runProviderHint), actions(open)))
  }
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
      !r.local_space_sufficient && r.qualification !== 'matched' ? warning(w.runSpace) : null,
      runCacheButton(drive,model,data,fields,edit)))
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
  if (preview) section.append(el('section', 'workItem clientPreview',
    el('h3', '', w.clientPreview),
    el('p', 'muted', w.clientPreviewScope),
    fact(w.clientCodex, preview.codex), fact(w.clientClaude, preview.claude_code),
    preview.context_warning ? warning(w.clientShortContext) : null))
  const diagnostic = model.confirmed === true && diagnosticFields(data, fields)
  if (diagnostic && r.capabilities.chat) {
    const start = button(w.reviewVaultChat, () => {
      if (busy || !dialog.open || !start.isConnected || currentChat) return
      const launch = vaultChatFields(data, fields, offline)
      if (!launch || active !== drive || launch.drive !== drive.id ||
          launch.model !== model.id || model.confirmed !== true) return problem('PLAN_CHANGED')
      openChat(drive, model, inputs.context, {vault:true, launch,
        back:() => showRunCheck(drive, model, data, fields, edit)})
    }, 'reviewVaultChat', 'arrow')
    section.append(el('section', 'workItem', el('h3', '', w.vaultChatTitle),
      el('p', '', offline ? w.vaultChatExplain : w.vaultChatOffline),
      offline ? actions(start) : null))
  }
  if (diagnostic) {
    const review = button(w.reviewDiagnostic, async () => {
      if (busy || !dialog.open || !review.isConnected) return
      if (active !== drive || drive.id !== diagnostic.drive || model.id !== diagnostic.model)
        return problem('PLAN_CHANGED')
      const stop = interruptButton(true)
      stop.classList.add('stopDiagnostic')
      stop.textContent = w.stopDiagnostic
      const status = el('div', 'progress', w.diagnosticWorking, el('progress', ''))
      status.role = 'status'
      sheet(w.reviewDiagnostic, status, actions(stop))
      const receipt = await request('diagnostic', diagnostic, null)
      if (receipt === false && active === drive)
        return showRunCheck(drive, model, data, fields, edit)
      if (active !== drive || !diagnosticReceiptMatches(receipt, diagnostic)) {
        const error = el('p', 'error diagnosticUncertain', w.diagnosticUncertain)
        error.role = 'alert'
        // Preserve any specific storage or connection failure shown by request().
        const fault = dialog.querySelector('.error')
        if (fault?.textContent === w.CANCELLED) sheet(w.stopDiagnostic, error, actions(close()))
        else if (fault) fault.after(error)
        else sheet(w.reviewDiagnostic, error, actions(close()))
        return
      }
      sheet(w.diagnosticSaved, el('section', 'diagnosticReceipt',
        modelInfo(model), fact(w.receipt, receipt.plan_id), fact(w.diagnosticDigest, receipt.plan_hash),
        fact(w.runVisible, receipt.visible_tokens),
        fact(w.runRate, receipt.measured_millitokens_per_second / 1000),
        fact(w.runArithmetic, receipt.chat_passed ? w.runPassed : w.runNotPassed),
        el('p', 'muted', w.diagnosticScope)), actions(close()))
    }, 'reviewDiagnostic', 'arrow')
    section.append(el('section', 'workItem', el('p', '', w.diagnosticExplain), actions(review)))
    if (preview && approvedClients(r).length) {
      const open = button(w.reviewServing, () => {
        if (!busy && dialog.open && open.isConnected)
          servingForm(drive, model, data, fields, () => showRunCheck(drive, model, data, fields, edit))
      }, 'reviewServing', 'arrow')
      section.append(el('section', 'workItem', el('p', '', w.servingExplain), actions(open)))
    }
  }
  sheet(w.runCheck, section, raw(w.technical, row), actions(close(),
    button(w.adjust, edit, 'runAdjust'),
    ['too_large','unsupported'].includes(status) ? button(w.memoryFit, () => {
      const copy = savedModel(rows,fields.model)
      if (active !== drive || drive.id !== fields.drive || collection?.id !== drive.id ||
          !fitCopyMatches(drive,model,active,copy)) return problem('PLAN_CHANGED')
      memoryReview(copy, false, {context:fields.context,provider:fields.provider})
    },'runMemoryFit') : null,
    inputs ? button(w.runtimeInventory, () => runtimeInventory(drive)) : null))
}

function servingForm(drive, model, data, selection, back) {
  const current = () => active === drive && drive.id === selection.drive &&
    model.id === selection.model && model.confirmed === true
  const clients = approvedClients(data.report.runtime)
  if (!current() || !clients.length) return problem('PLAN_CHANGED')
  const client = el('select', 'rename servingClient')
  for (const id of ['',...clients]) {
    const option = el('option', '', id === 'codex' ? w.clientCodex : id === 'claude-code' ? w.clientClaude : w.servingChoose)
    option.value = id
    client.append(option)
  }
  const choices = servingAlternatives(collection.models, model)
  const second = el('select', 'rename servingSecond')
  const single = el('option', '', w.servingSingle)
  single.value = ''
  second.append(single)
  for (const m of choices) {
    const option = el('option', '', safe(m.name) + ' · ' + m.id)
    option.value = m.id
    second.append(option)
  }
  const scope = el('p', '', w.servingScope)
  scope.role = 'status'
  const prompt = el('textarea', 'servingPrompt')
  prompt.rows = 3
  prompt.autocomplete = 'off'
  prompt.autocapitalize = 'off'
  prompt.setAttribute('autocorrect', 'off')
  prompt.spellcheck = false
  const hint = el('p', 'muted', w.servingHint)
  hint.id = 'servingHint'
  const error = el('p', 'error')
  error.id = 'servingError'
  error.role = 'alert'
  prompt.setAttribute('aria-describedby', 'servingHint servingError')
  const clear = () => {
    prompt.value = ''
    dialog.removeEventListener('close', clear)
  }
  const review = primary(w.servingReview, async () => {
    if (busy || !dialog.open || !review.isConnected || review.disabled) return
    const fields = servingFields(data, selection, client.value, prompt.value, second.value || undefined)
    const other = choices.find(m => m.id === second.value)
    const fresh = () => current() && (!fields?.second || (other &&
      servingAlternatives(collection.models, model).includes(other) && other.id === fields.second))
    clear()
    if (!fields || !fresh() || second.selectedIndex < 0) return problem('PLAN_CHANGED')
    const stop = interruptButton(true)
    stop.classList.add('stopServing')
    stop.textContent = w.stopServing
    const status = el('div', 'progress', other ? w.servingPairWorking : w.servingWorking, el('progress', ''))
    status.role = 'status'
    sheet(w.reviewServing, status, actions(stop))
    const result = await request('servetext', fields, null)
    if (!dialog.open || !status.isConnected) return
    if (!fresh()) return problem('PLAN_CHANGED')
    if (result === false) return back()
    if (stop.disabled) return sheet(w.reviewServing, el('p', '', w.servingStopped), actions(close()))
    if (!servingReceiptMatches(result, fields)) return problem('CHECK_INCOMPLETE')
    const replies = other ? [model,other] : [model]
    const answers = replies.map((m,i) => {
      const answer = el('div', 'servingAnswer', other ? result.answers[i] : result.answer)
      answer.dir = 'auto'
      dialog.addEventListener('close', () => answer.replaceChildren(), {once:true})
      return el('section', 'workItem', el('h3', '', safe(m.name)), fact(w.identity, m.id), answer)
    })
    sheet(other ? w.servingPairReply : w.servingReply,
      fact(w.servingClient, fields.client === 'codex' ? w.clientCodex : w.clientClaude), ...answers,
      fact(w.diagnosticDigest, result.plan_hash), el('p', 'muted', w.servingForget), actions(close()))
  })
  review.classList.add('servingReview')
  const update = () => {
    const valid = servingPromptValid(prompt.value)
    const invalid = !!prompt.value && !valid
    prompt.setAttribute('aria-invalid', String(invalid))
    error.textContent = invalid ? w.servingInvalid : ''
    scope.textContent = second.value ? w.servingPairScope : w.servingScope
    review.disabled = !valid || !clients.includes(client.value) || second.selectedIndex < 0
  }
  client.onchange = second.onchange = prompt.oninput = update
  update()
  dialog.addEventListener('close', clear, {once:true})
  sheet(w.reviewServing, modelInfo(model), el('label', '', w.servingClient, client),
    choices.length ? el('label', '', w.servingCompare, second) : null,
    scope, el('label', '', w.servingPrompt, prompt), hint, error,
    actions(button(w.back, () => { clear(); back() }), review))
  client.focus({preventScroll:true})
}
