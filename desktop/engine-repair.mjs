// Bind the disclosure to the exact file reviewed by the native picker.
export function engineExportMatches(p, {drive, version, signer, folder}) {
  const digest = s => typeof s === 'string' && /^[a-f0-9]{64}$/.test(s)
  const id = s => typeof s === 'string' && /^[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(s)
  const count = n => Number.isSafeInteger(n) && n >= 0
  if (!id(drive) || !digest(signer) || typeof version !== 'string' ||
    !/^v(0|[1-9]\d*)(\.(0|[1-9]\d*)){2}$/.test(version) ||
    version.slice(1).split('.').some(n => Number(n) > 4294967295) ||
    typeof folder !== 'string' || !folder.startsWith('/') ||
    (folder !== '/' && folder.slice(1).split('/').some(part => !part || part === '.' || part === '..'))) return false
  const name = 'llama-' + version + '-recovery.json'
  const to = (folder === '/' ? '' : folder) + '/' + name
  const i = p?.input
  if (i?.action !== 'export_engine_recovery' || i.version !== version || i.signer !== signer ||
    i.to !== to || Object.keys(i).length !== 4 || p.destination !== to || p.vault_id !== drive ||
    p.caller !== 'desktop' || p.effect !== 'change' || p.version !== 1 || p.offline !== true ||
    p.disclosure !== true || p.network !== false || p.execution !== false || p.trust_change !== false ||
    p.permanent !== false || p.download_bytes !== 0 || !digest(p.plan_hash) || !id(p.plan_id) ||
    !count(p.created_at) || !count(p.expires_at) || p.expires_at !== p.created_at + 1800 ||
    !count(p.peak_bytes) || !count(p.free_bytes) || p.free_bytes < p.peak_bytes ||
    !Array.isArray(p.files) || p.files.length !== 1 ||
    ['remote','deletions','pack_items','batch','kit','inverse','backup','removal','engine_damage',
      'adoption','vault_contents','removal_history','evidence_storage','web_retry_bytes'].some(k => k in p)) return false
  const [file] = p.files
  return file?.path === name && digest(file.sha256) && count(file.size) && file.size > 0 &&
    file.size <= 16384 && file.size === p.copy_bytes && file.size <= p.peak_bytes
}

function engineExportForm(d, version, initialKey) {
  const field = el('input', 'rename engineExportKey')
  field.value = initialKey || ''
  field.autocomplete = 'off'
  field.spellcheck = false
  const error = el('p', 'error')
  error.role = 'alert'
  field.oninput = () => {
    field.removeAttribute('aria-invalid')
    error.textContent = ''
  }
  const show = () => sheet(w.exportEngine, fact(w.drive, driveInfo(d)), fact(w.runtimeTag, version),
    el('p', '', w.engineExportScope), el('label', '', w.runtimeKey, field),
    el('p', 'muted', w.installKeyHint), error, actions(close(), choose))
  const choose = primary(w.chooseEngineExport, async () => {
    if (busy || !choose.isConnected) return
    const key = kitPublicKey(field.value)
    if (!key) {
      error.textContent = w.kitKeyInvalid
      field.setAttribute('aria-invalid', 'true')
      field.focus()
      return
    }
    const fields = {drive:d.id, version, key}
    const pick = await request('engineexportfolder', fields, null)
    if (!pick) return
    const plan = await request('engineexport', fields, w.engineAssess, reply => {
      error.textContent = w.engineExportFailed + ' ' + safe(reply.error)
      show()
    })
    if (plan === undefined) return
    if (!engineExportMatches(plan, {...fields, signer:pick.signer, folder:pick.folder})) {
      await request('cancel', {}, null)
      return problem('PLAN_CHANGED')
    }
    engineExportReview(d, plan, key, show)
  })
  choose.classList.add('chooseEngineExport')
  show()
}

function engineExportReview(d, p, key, edit) {
  const [file] = p.files
  const i = p.input
  reviewing = true
  const cancel = button(w.cancel, async () => {
    if (busy || !reviewing) return
    reviewing = false
    if (await request('cancel', {}, null) !== undefined) edit()
  }, 'cancelEngineExport')
  const approve = primary(w.approveEngineExport, async () => {
    if (busy || !reviewing || !approve.isConnected || Date.now() >= p.expires_at * 1000) return
    reviewing = false
    approve.disabled = true
    sequence = -1
    operation = {id:p.plan_id, online:false, summary:fact(w.destination, p.destination)}
    const out = await request('approve', {hash:p.plan_hash, confirmation:i.signer}, w.engineExporting)
    operation = null
    if (out === undefined) return
    if (out?.operation_id !== p.plan_id || out.vault_id !== d.id || out.model_id !== null ||
      Object.keys(out).length !== 3) return problem('CHECK_INCOMPLETE')
    const refresh = button(w.runtimeLocal, () => runtimeInventory(d, key), 'refreshAfterExport')
    sheet(w.exportEngine, el('div', 'engineExported', success(w.engineExported)),
      fact(w.destination, p.destination), fact(w.runtimeTag, i.version), fact(w.receipt, out.operation_id),
      el('div', 'fact', el('span', 'muted', w.engineExportHash), el('bdi', 'engineExportHash', file.sha256)),
      warning(w.engineExportSafekeeping), actions(close(), refresh))
  })
  approve.classList.add('approveEngineExport')
  sheet(w.engineExportReview, fact(w.drive, driveInfo(d)), fact(w.runtimeTag, i.version),
    fact(w.installSigner, i.signer), fact(w.destination, p.destination), fact(w.size, bytes(file.size)),
    fact(w.engineExportHash, file.sha256), warning(w.engineExportDisclosure),
    fact(w.expiry, new Date(p.expires_at * 1000).toLocaleString('en-GB')), actions(cancel, approve))
  expireReview(approve, p.expires_at)
}

// Only local installation receipts are accepted here. Compare the entire
// target list with the drive view that opened the repair dialog.
export function engineRepairState(p, {drive, version, signer, directories}) {
  const digest = (value) => typeof value === 'string' && /^[a-f0-9]{64}$/.test(value)
  const count = (n) => Number.isSafeInteger(n) && n >= 0
  const i = p?.input
  if (i?.action !== 'repair_engine' || i.version !== version || !digest(signer) || i.signer !== signer ||
    'recovery_sha256' in i || p.vault_id !== drive || p.destination !== 'VAULT/engines/llama.cpp/' + version ||
    p.caller !== 'desktop' || p.offline !== true || p.network !== false || p.execution !== false ||
    p.permanent !== false || p.trust_change !== false || p.disclosure !== false || p.effect !== 'costly' ||
    p.download_bytes !== 0 || p.copy_bytes !== 0 || !count(p.peak_bytes) || !count(p.free_bytes) ||
    !Array.isArray(p.engine_damage) || !directories.length || directories.length > 17) return null
  const remaining = new Set(['source', ...directories])
  if (remaining.size !== directories.length + 1) return null
  let state = 'clean'
  for (const part of p.engine_damage) {
    if (!remaining.delete(part?.target) || !digest(part.manifest_sha256) ||
      ![part.deficit,part.long_files,part.differing_files,part.damaged_blocks,part.damaged_recovery,
        part.lengths_changed].every(count) ||
      !Array.isArray(part.valid_indexes) || part.valid_indexes.length !== 2 ||
      ![part.repairable,part.intact,part.sums_match,part.recovery_length_changed,
        ...part.valid_indexes].every((value) => typeof value === 'boolean')) return null
    if (part.repairable && (part.deficit || part.long_files ||
      (!part.valid_indexes.some(Boolean) && (part.lengths_changed || part.differing_files)))) return null
    if (part.intact && (!part.repairable || !part.sums_match || !part.valid_indexes.every(Boolean) ||
      part.damaged_blocks || part.damaged_recovery || part.differing_files || part.lengths_changed ||
      part.recovery_length_changed)) return null
    if (!part.repairable) state = 'blocked'
    else if (!part.intact && state === 'clean') state = 'repair'
  }
  return remaining.size ? null : state
}

function engineRepairForm(d, row, initialKey) {
  const version = row.version
  const field = el('input', 'rename repairKey')
  field.value = initialKey || ''
  field.autocomplete = 'off'
  field.spellcheck = false
  const error = el('p', 'error')
  error.role = 'alert'
  field.oninput = () => {
    field.removeAttribute('aria-invalid')
    error.textContent = ''
  }
  const show = () => sheet(w.repairEngine, fact(w.drive, driveInfo(d)), fact(w.runtimeChecked, version),
    el('p', '', w.engineRepairScope), el('label', '', w.runtimeKey, field), el('p', 'muted', w.installKeyHint),
    error, actions(close(), review))
  const review = primary(w.reviewRepair, async () => {
    const key = kitPublicKey(field.value)
    if (!key) {
      error.textContent = w.kitKeyInvalid
      field.setAttribute('aria-invalid', 'true')
      field.focus()
      return
    }
    const result = await request('repairengine', {drive:d.id, version, key}, w.engineAssess, (reply) => {
      error.textContent = w.engineRepairFailed + ' ' + safe(reply.error)
      show()
    })
    if (!result) return
    const {plan, signer} = result
    const state = engineRepairState(plan, {drive:d.id, version, signer, directories:row.directories})
    if (state !== 'repair') await request('cancel', {}, null)
    if (!state) return problem('PLAN_CHANGED')
    engineRepairReview(d, plan, key, state, show)
  })
  review.classList.add('reviewEngineRepair')
  show()
}

function engineDamageView(part) {
  return el('section', 'workItem',
    el('h3', '', part.target === 'source' ? w.runtimeSource : part.target),
    fact(w.runtimeManifest, part.manifest_sha256),
    part.intact ? el('p', '', w.intact) : el('div', '',
      el('p', '', format('savedCounts', part)),
      fact(w.engineIndexes, format('matches', {count:part.valid_indexes.filter(Boolean).length, total:2})),
      !part.valid_indexes.some(Boolean) ? warning(w.unknownBlocks) : null,
      part.recovery_length_changed ? warning(w.engineRecoveryLength) : null,
      !part.sums_match ? warning(w.engineSums) : null,
      part.long_files ? fact(w.tailTitle, String(part.long_files)) : null,
      part.deficit ? warning(format('deficitTotal', {count:part.deficit})) : null,
      !part.repairable ? warning(w.noRepair) : null))
}

function engineRepairReview(d, p, key, state, edit) {
  const i = p.input
  reviewing = state === 'repair'
  const back = button(w.cancel, async () => {
    if (busy) return
    reviewing = false
    if (await request('cancel', {}, null) !== undefined) edit()
  }, 'cancelEngineRepair')
  const approve = primary(w.engineRepairApply, async () => {
    if (state !== 'repair' || busy || !approve.isConnected) return
    reviewing = false
    sequence = -1
    operation = {id:p.plan_id, online:false, summary:fact(w.drive, driveInfo(d))}
    const out = await request('approve', {hash:p.plan_hash, confirmation:i.signer}, w.engineRepairing)
    operation = null
    if (!out) return
    if (out.operation_id !== p.plan_id || out.vault_id !== d.id) return problem('CHECK_INCOMPLETE')
    const verify = primary(w.verifyInstalled, () => runtimeInventory(d, key))
    verify.classList.add('verifyRepaired')
    sheet(w.repairEngine, el('div', 'engineRepaired', success(w.engineRepaired)),
      fact(w.drive, driveInfo(d)), fact(w.runtimeChecked, i.version), fact(w.receipt, out.operation_id),
      el('p', 'muted', w.installVerifyHint), actions(close(), verify))
  })
  approve.classList.add('approveEngineRepair')
  sheet(w.reviewRepair, fact(w.drive, driveInfo(d)), fact(w.destination, p.destination),
    fact(w.runtimeChecked, i.version), fact(w.installSigner, i.signer),
    state === 'clean' ? success(w.engineHealthy) : state === 'blocked' ? warning(w.engineBlocked) :
      warning(w.engineRepairConsent),
    ...p.engine_damage.map(engineDamageView),
    reviewing ? fact(w.peak, bytes(p.peak_bytes)) : null,
    reviewing ? fact(w.available, bytes(p.free_bytes)) : null,
    reviewing ? fact(w.expiry, new Date(p.expires_at * 1000).toLocaleString('en-GB')) : null,
    reviewing ? actions(back, approve) : actions(close(), button(w.runtimeLocal, () => runtimeInventory(d))))
  if (reviewing) expireReview(approve, p.expires_at)
}
