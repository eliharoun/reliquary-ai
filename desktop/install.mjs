// Folder selections grant one review. Downloads and local installation are separate.
function runtimeInstall(d, download = false, defaults = {}) {
  if (download && offline) return
  const version = el('input', 'rename installVersion')
  const key = el('input', 'rename installKey')
  const resume = el('input', 'rename fetchResume')
  const latest = download ? defaults.latest : undefined
  version.value = latest?.tag || defaults.version || ''
  version.readOnly = Boolean(latest)
  key.value = defaults.key || ''
  for (const input of [version, key, resume]) {
    input.autocomplete = 'off'
    input.spellcheck = false
  }
  version.placeholder = w.installExample
  const select = el('select', 'rename installSelection')
  const choices = availableRuntimeSelections(latest)
  if (!choices.includes('standard')) {
    const prompt = el('option', '', w.installSelection)
    prompt.value = ''
    prompt.disabled = true
    select.append(prompt)
  }
  for (const id of choices) {
    const option = el('option', '', w.installTargets[id])
    option.value = id
    select.append(option)
  }
  select.value = defaults.selection || (choices.includes('standard') ? 'standard' : '')
  const selected = el('p', 'muted')
  select.onchange = () => { selected.textContent = installTargets(select.value).join(' · ') }
  select.onchange()
  const error = el('p', 'error installError')
  error.role = 'alert'
  const invalid = (field, message) => {
    field.setAttribute('aria-invalid', 'true')
    error.textContent = message
    field.focus()
  }
  for (const field of [key, version, select, resume]) field.oninput = () => {
    field.removeAttribute('aria-invalid')
    error.textContent = ''
  }
  const show = () => sheet(download ? w.fetchRuntime : w.installRuntime, fact(w.drive, driveInfo(d)),
    el('p', '', download ? w.fetchScope : w.installScope),
    defaults.folder ? fact(w.source, defaults.folder) : null,
    el('label', '', w.installRelease, version),
    el('label', '', w.installSelection, select), selected,
    el('label', '', w.runtimeKey, key), el('p', 'muted', download ? w.fetchKeyHint : w.installKeyHint),
    download ? el('label', '', w.fetchResume, resume) : null,
    download ? el('p', 'muted', w.fetchResumeHint) : null,
    error, actions(close(), choose))
  const choose = primary(download ? w.chooseFetch : w.chooseRuntime, async () => {
    if (busy || !choose.isConnected || (download && offline)) return
    const tag = version.value.trim()
    if (!stableRuntime(tag) || tag.slice(1).split('.').some((n) => Number(n) > 4294967295))
      return invalid(version, w.installVersionInvalid)
    if (latest && latest.tag !== tag) return invalid(version, w.installVersionInvalid)
    if (!choices.includes(select.value)) return invalid(select, w.runtimeChooseListed)
    const publicKey = kitPublicKey(key.value)
    if (!publicKey) return invalid(key, w.kitKeyInvalid)
    const requestFields = { drive: d.id, version: tag, key: publicKey, selection: select.value }
    if (download) {
      const prior = resume.value.trim()
      if (prior && !fetchPartial(prior)) return invalid(resume, w.fetchResumeInvalid)
      return runtimeFetchFolders(d, {...requestFields, resume:prior}, show)
    }
    const pick = await request('enginefolder', requestFields, null)
    if (!pick) return
    const plan = await request('addengine', requestFields, w.installChecking, (reply) => {
      error.textContent = w['install_' + reply.error] || w.installFailed
      show()
    })
    if (!plan) return
    const valid = () => drives.includes(d) && d.id === requestFields.drive && !d.trashed && d.free != null &&
      typeof pick.folder === 'string' && pick.folder.startsWith('/') &&
      plan.created_at <= Date.now()/1000 && Date.now()/1000 < plan.expires_at &&
      installMatches(plan, {...requestFields, signer: pick.signer})
    if (!valid()) {
      await request('cancel', {}, null)
      return problem('PLAN_CHANGED')
    }
    runtimeInstallReview(d, plan, pick.folder, publicKey, show, valid)
  })
  choose.classList.add(download ? 'chooseFetch' : 'chooseRuntime')
  show()
}

async function runtimeFetchFolders(d, fields, edit) {
  const pick = await request('fetchfolders', fields, null)
  if (pick === undefined || pick === false) return
  const reject = async () => {
    reviewing = false
    await request('cancel', {}, null)
    problem('PLAN_CHANGED')
  }
  if (offline || typeof pick?.folder !== 'string' || !pick.folder.startsWith('/') ||
    typeof pick.output !== 'string' || !pick.output.startsWith('/') || !runtimeDigest(pick.signer)) return reject()
  const cancel = cls => button(w.cancel, async () => {
    if (busy || !reviewing) return
    reviewing = false
    if (await request('cancel', {}, null) !== undefined) edit()
  }, cls)
  const check = primary(w.confirmFetchOnline, async () => {
    if (busy || !reviewing || !check.isConnected || offline) return
    reviewing = false
    const plan = await request('fetchengine', fields, w.runtimeContact, edit)
    if (plan === undefined) return
    if (offline || !fetchMatches(plan, {...fields, output:pick.output, signer:pick.signer}) ||
      plan.version !== 1 || !savedID(plan.plan_id) || !runtimeDigest(plan.plan_hash) ||
      !Number.isSafeInteger(plan.created_at) || plan.expires_at !== plan.created_at + 1800)
      return reject()
    runtimeFetchReview(d, plan, fields, pick.folder, cancel('cancelFetch'), edit)
  })
  check.classList.add('confirmFetchOnline')
  reviewing = true
  sheet(w.fetchReviewOnline, fact(w.drive, driveInfo(d)), fact(w.fetchRecords, pick.folder),
    fact(w.destination, fetchDestination(pick.output, fields.version)),
    fact(w.runtimeTag, fields.version), fact(w.installSelection, installTargets(fields.selection).join(' · ')),
    fact(w.installSigner, pick.signer), fields.resume ? fact(w.fetchPrior, fields.resume) : null,
    el('p', '', w.fetchDisclosure), actions(cancel('cancelFetchOnline'), check))
}

function runtimeFetchReview(d, p, fields, folder, cancel, edit) {
  const i = p.input
  const reused = new Set(i.reused_archives)
  const archives = p.files.filter(file => /\.(tar\.gz|zip)$/.test(file.path))
  const copied = archives.reduce((total, file) => total + (reused.has(file.path) ? file.size : 0), 0)
  const stage = '.fetch-' + p.plan_id + '.partial'
  const approve = primary(w.fetchRuntime, async () => {
    if (busy || offline || !reviewing || !approve.isConnected || Date.now() >= p.expires_at * 1000) return
    reviewing = false
    approve.disabled = true
    sequence = -1
    operation = {id:p.plan_id, online:true, summary:el('div', '',
      fact(w.destination, p.destination), fact(w.installStage, stage))}
    const out = await request('approve', {hash:p.plan_hash, confirmation:i.signer}, w.downloading, edit)
    operation = null
    if (out === undefined) return
    if (out?.operation_id !== p.plan_id || out.vault_id !== d.id || out.reused_bytes !== copied ||
      out.model_id !== null || Object.keys(out).some(key => !['operation_id','vault_id','model_id','reused_bytes'].includes(key)))
      return problem('CHECK_INCOMPLETE')
    const add = primary(w.installRuntime, () => runtimeInstall(d, false, {...fields, folder:p.destination}))
    add.classList.add('addFetched')
    sheet(w.fetchRuntime, el('div', 'runtimeFetched', success(w.runtimeFetched)),
      fact(w.destination, p.destination), fact(w.runtimeTag, i.version), fact(w.receipt, out.operation_id),
      el('p', '', w.fetchNext), actions(close(), add))
  })
  approve.classList.add('approveFetch')
  reviewing = true
  sheet(w.fetchReview, fact(w.drive, driveInfo(d)), fact(w.fetchRecords, folder), fact(w.destination, p.destination),
    fact(w.runtimeTag, i.version), fact(w.runtimeCommit, i.commit),
    i.annotation ? fact(w.runtimeAnnotation, i.annotation) : null,
    fact(w.runtimeKey, fields.key), fact(w.installSigner, i.signer),
    fact(w.downloadSize, bytes(p.download_bytes)), fact(w.installCopy, bytes(p.copy_bytes)),
    fact(w.peak, bytes(p.peak_bytes)), fact(w.available, bytes(p.free_bytes)), el('p', 'muted', w.reserve),
    i.resume_from ? fact(w.fetchPrior, i.resume_from) : null, fact(w.installStage, stage),
    el('p', '', w.fetchOrigins), warning(w.fetchDigestWarning),
    ...archives.map(file => el('section', 'workItem fetchArchive',
      fact(reused.has(file.path) ? w.fetchReused : w.fetchArchive, file.path),
      fact(w.kitArchive, bytes(file.size)), fact(w.kitHash, file.sha256),
      i.missing_digests.includes(file.path.split('/').pop()) ? el('p', 'muted', w.runtimeNoDigest) : null)),
    raw(w.technical, p.files), warning(w.fetchConsent),
    fact(w.expiry, new Date(p.expires_at * 1000).toLocaleString('en-GB')), actions(cancel, approve))
  expireReview(approve, p.expires_at)
}

function runtimeInstallReview(d, p, folder, key, edit, valid) {
  reviewing = true
  const i = p.input
  const approve = primary(i.reuse_staged ? w.finishRuntime : w.storeRuntime, async () => {
    if (busy || !reviewing || !approve.isConnected || approve.disabled) return
    reviewing = false
    if (!valid()) {
      await request('cancel', {}, null)
      return problem('PLAN_CHANGED')
    }
    sequence = -1
    operation = { id: p.plan_id, online: false, summary: fact(w.drive, driveInfo(d)) }
    const out = await request('approve', { hash: p.plan_hash, confirmation: i.signer }, w.installingRuntime)
    operation = null
    if (!out) return
    if (out.operation_id !== p.plan_id || out.vault_id !== d.id || out.model_id !== null ||
      Object.keys(out).length !== 3) return problem('CHECK_INCOMPLETE')
    const verify = primary(w.verifyInstalled, () => runtimeInventory(d, key))
    verify.classList.add('verifyInstalled')
    sheet(w.runtimeInventory, el('div', 'runtimeStored', success(w.runtimeStored)),
      fact(w.drive, driveInfo(d)), fact(w.runtimeChecked, i.version), fact(w.receipt, out.operation_id),
      el('p', '', w.installVerifyHint), actions(close(), verify))
  })
  approve.classList.add('approveRuntime')
  const missing = new Set(i.missing_digests)
  const cost = (cls, title, n) => el('div',cls,
    fact(title,format('spaceRuntimeBytes',{size:bytes(n),exact:n})))
  sheet(w.installReview,
    fact(w.drive, driveInfo(d)),
    cost('runtimeCopyBytes',w.installCopy,p.copy_bytes),
    cost('runtimePeakBytes',w.installPeak,p.peak_bytes),
    i.reuse_staged ? el('p','muted',w.installReuseCost) : null,
    fact(w.available, bytes(p.free_bytes)), el('p', 'muted', w.reserve),
    fact(w.source, folder), fact(w.destination, p.destination),
    fact(w.runtimeChecked, i.version), fact(w.runtimeCommit, i.commit),
    fact(w.runtimeKey, key), fact(w.installSigner, i.signer),
    i.reuse_staged ? warning(w.installResume) : null,
    i.reuse_staged ? fact(w.installStage, i.staging) : null,
    missing.size ? warning(w.installDigestWarning) : null,
    ...p.files.map((file) => el('section', 'workItem',
      fact(w.installArchive, file.path), fact(w.kitArchive, bytes(file.size)),
      fact(w.kitHash, file.sha256),
      missing.has(file.path.split('/').pop()) ? el('p', 'muted', w.runtimeNoDigest) : null)),
    warning(w.installConsent), fact(w.expiry, new Date(p.expires_at * 1000).toLocaleString('en-GB')),
    actions(button(w.cancel, async () => {
      if (busy) return
      reviewing = false
      if (await request('cancel', {}, null) !== undefined) edit()
    }, 'cancelRuntime'), approve))
  expireReview(approve, p.expires_at)
}

function conversionForm(d, version, initialKey, available) {
  const field = el('input', 'rename conversionKey')
  field.value = initialKey || ''
  field.autocomplete = 'off'
  field.spellcheck = false
  const select = el('select', 'rename conversionTarget')
  for (const target of available) {
    const option = el('option', '', w.kitPlatforms[target] + ' · ' + target)
    option.value = target
    select.append(option)
  }
  const error = el('p', 'error')
  error.role = 'alert'
  field.oninput = select.onchange = () => {
    field.removeAttribute('aria-invalid')
    error.textContent = ''
  }
  const show = () => sheet(w.addConversion, fact(w.drive, driveInfo(d)), fact(w.runtimeTag, version),
    el('p', '', w.conversionScope), el('label', '', w.conversionTarget, select),
    el('label', '', w.runtimeKey, field), el('p', 'muted', w.installKeyHint),
    error, actions(close(), choose))
  const choose = primary(w.chooseConversion, async () => {
    if (busy || !choose.isConnected || !available.includes(select.value)) return
    const key = kitPublicKey(field.value)
    if (!key) {
      field.setAttribute('aria-invalid', 'true')
      error.textContent = w.kitKeyInvalid
      field.focus()
      return
    }
    const fields = {drive:d.id, version, key, target:select.value}
    const pick = await request('conversionfolder', fields, null)
    if (!pick) return
    const plan = await request('addconversion', fields, w.conversionChecking, reply => {
      error.textContent = w.conversionFailed + ' ' + safe(reply.error)
      show()
    })
    if (plan === undefined) return
    if (typeof pick.folder !== 'string' || !pick.folder.startsWith('/') ||
      !conversionMatches(plan, {...fields, signer:pick.signer})) {
      await request('cancel', {}, null)
      return problem('PLAN_CHANGED')
    }
    conversionReview(d, plan, pick.folder, key, show)
  })
  choose.classList.add('chooseConversion')
  show()
}

function conversionReview(d, p, folder, key, edit) {
  const i = p.input
  const hash = p.files.find(f => f.path === 'conversion.json').sha256
  reviewing = true
  const cancel = button(w.cancel, async () => {
    if (busy || !reviewing) return
    reviewing = false
    if (await request('cancel', {}, null) !== undefined) edit()
  }, 'cancelConversion')
  const approve = primary(w.approveConversion, async () => {
    if (busy || !reviewing || !approve.isConnected || Date.now() >= p.expires_at * 1000) return
    reviewing = false
    approve.disabled = true
    sequence = -1
    operation = {id:p.plan_id, online:false, summary:fact(w.drive, driveInfo(d))}
    const out = await request('approve', {hash:p.plan_hash, confirmation:i.signer}, w.conversionStoring)
    operation = null
    if (out === undefined) return
    if (out?.operation_id !== p.plan_id || out.vault_id !== d.id || out.model_id !== null ||
      Object.keys(out).length !== 3) return problem('CHECK_INCOMPLETE')
    const verify = primary(w.verifyConversion, () =>
      runtimeInventory(d, key, false, {version:i.version, target:i.target, hash}))
    verify.classList.add('verifyConversion')
    sheet(w.runtimeConversion, el('div', 'conversionStored', success(w.conversionStored)),
      fact(w.drive, driveInfo(d)), fact(w.destination, p.destination), fact(w.runtimeManifest, hash),
      fact(w.receipt, out.operation_id), el('p', '', w.conversionLimits), actions(close(), verify))
  })
  approve.classList.add('approveConversion')
  function show(start) {
    const files = p.files.slice(start, start + 24)
    const end = start + files.length
    sheet(w.conversionReview, fact(w.drive, driveInfo(d)), fact(w.runtimeTag, i.version),
      fact(w.conversionTarget, i.target), fact(w.source, folder), fact(w.destination, p.destination),
      fact(w.installSigner, i.signer), fact(w.installCopy, bytes(p.copy_bytes)),
      fact(w.peak, bytes(p.peak_bytes)), fact(w.available, bytes(p.free_bytes)),
      warning(w.conversionConsent), el('p', 'muted', w.conversionLimits),
      fact(w.fileCount, format('savedRange', {start:start+1, end, total:p.files.length})),
      ...files.map(f => el('section', 'workItem conversionFile',
        fact(w.name, f.path), fact(w.size, bytes(f.size)), fact(w.checksum, f.sha256))),
      p.files.length > 24 ? actions(
        start ? button(w.savedPrevious, () => show(start-24)) : null,
        end < p.files.length ? button(w.savedNext, () => show(end)) : null) : null,
      fact(w.expiry, new Date(p.expires_at * 1000).toLocaleString('en-GB')), actions(cancel, approve))
  }
  show(0)
  expireReview(approve, p.expires_at)
}
