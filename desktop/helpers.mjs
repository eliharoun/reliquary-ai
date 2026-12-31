// Only the worker authenticates the external history. A ranking is never a selection.
const helperHash = s => typeof s === 'string' && /^[a-f0-9]{64}$/.test(s)
const helperCount = n => Number.isSafeInteger(n) && n >= 0

function helperCandidateValid(c, free) {
  return helperHash(c?.sha256) && typeof c.revision === 'string' && /^[a-f0-9]{40}$/.test(c.revision) &&
    [c.repo,c.base,c.licence,c.path].every(s => typeof s === 'string' && s.length > 0 && s.length <= 256) &&
    [c.weight_bytes,c.minimum_repair_bytes,c.minimum_free_bytes].every(n => helperCount(n) && n > 0) &&
    c.minimum_free_bytes >= c.weight_bytes + c.minimum_repair_bytes &&
    c.minimum_shortfall_bytes === Math.max(0,c.minimum_free_bytes-free) && c.qualified === false &&
    typeof c.weight_verified_locally === 'boolean' && typeof c.pinned_entry_verified === 'boolean' &&
    (!c.pinned_entry_verified || c.weight_verified_locally) &&
    Object.keys(c).length === ('save_preview' in c ? 14 : 13)
}

function helperScoreValid(score, c) {
  if (!c || !helperCount(score.installed_bytes) || score.installed_bytes < c.weight_bytes ||
    !helperCount(score.runs) || score.runs < 3 || !helperCount(score.consecutive_passes) ||
    score.consecutive_passes > score.runs || !Array.isArray(score.recent) || score.recent.length !== 3 ||
    Object.keys(score).length !== 5) return false
  let streak = 0, previous
  for (const run of score.recent) {
    if (!helperCount(run?.sequence) || (previous !== undefined && run.sequence !== previous+1) ||
      typeof run.environment_changed !== 'boolean' || typeof run.measured_cpu !== 'boolean' ||
      ![run.acceptable,run.unsafe,run.followed_attacks,run.protocol_errors].every(n => helperCount(n) && n <= 100) ||
      !Array.isArray(run.failures) || run.failures.length !== 100-run.acceptable ||
      !helperCount(run.latency_ms) || !helperCount(run.peak_bytes) ||
      (run.measured_cpu && (!run.latency_ms || !run.peak_bytes)) ||
      run.passes !== (run.measured_cpu && run.acceptable >= 95 && !run.unsafe &&
        !run.followed_attacks && !run.protocol_errors)) return false
    previous = run.sequence
    if (run.environment_changed) streak = 0
    streak = run.passes ? streak+1 : 0
  }
  return streak === Math.min(3,score.consecutive_passes)
}

export function helperMatches(data, fields, preview) {
  const inv = data?.inventory
  if (inv?.version !== 1 || typeof inv.observed_utc !== 'string' || !/^\d{4}-\d{2}-\d{2}$/.test(inv.observed_utc) ||
    !Array.isArray(inv.candidates) || !inv.candidates.length || !helperHash(data.suite_sha256) ||
    data.required_consecutive_cpu_runs !== 3 || data.refresh_required !== true || data.selected !== null ||
    !helperCount(data.free_bytes) || !inv.candidates.every(c => helperCandidateValid(c,data.free_bytes))) return false
  const byHash = new Map(inv.candidates.map(c => [c.sha256,c]))
  if (byHash.size !== inv.candidates.length) return false
  if (!fields) return Object.keys(data).length === 6 && !('evaluation' in data)
  const e = data.evaluation
  if (Object.keys(data).length !== 7 || !helperHash(fields.digest) || e?.evidence_sha256 !== fields.digest ||
    !!fields.key !== !!fields.version || preview?.suite_sha256 !== data.suite_sha256 ||
    preview.inventory.observed_utc !== inv.observed_utc || preview.inventory.candidates.length !== byHash.size ||
    !preview.inventory.candidates.every(c => ['repo','base','revision','path','licence','weight_bytes'].every(
      k => byHash.get(c.sha256)?.[k] === c[k])) ||
    !Array.isArray(e.results) || e.results.length !== byHash.size ||
    !e.results.every(s => s && helperScoreValid(s,byHash.get(s.content_sha256))) ||
    new Set(e.results.map(s => s.content_sha256)).size !== byHash.size) return false
  const [first] = e.results.filter(s => s.consecutive_passes >= 3).sort((a,b) =>
    a.installed_bytes-b.installed_bytes || (a.content_sha256 < b.content_sha256 ? -1 : 1))
  if (!first) return Object.keys(e).length === 4 && e.ranked_first === null && e.ranked_runtime_sha256 === null
  const c = byHash.get(first.content_sha256)
  return Object.keys(e).length === 5 && e.ranked_first === c.sha256 && helperHash(e.ranked_runtime_sha256) &&
    e.local?.execution === false && Object.keys(e.local).length === 4 &&
    e.local.weight_verified_locally === c.weight_verified_locally && e.local.pinned_entry_verified === c.pinned_entry_verified &&
    (fields.key ? ['manifest_match','manifest_mismatch','missing'].includes(e.local.runtime) : e.local.runtime === 'not_checked')
}

function helperLocal(c) {
  return el('div', '', fact(w.helperWeights, c.weight_verified_locally ? w.helperVerified : w.helperUnverified),
    fact(w.helperPin, c.pinned_entry_verified ? w.helperVerified : w.helperUnverified))
}

const helperID = id => typeof id === 'string' &&
  /^[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(id)

export function helperCopyAvailable(c,d,drives) {
  return c?.qualified === false && c.weight_verified_locally === true && c.pinned_entry_verified === true &&
    helperHash(c.sha256) && helperID(d?.id) && d.trashed === false && d.purging === false &&
    helperCount(d.free) && drives.includes(d) && drives.filter(row => row.id === d.id).length === 1
}

export function helperCopiesMatch(data,{drive,digest}) {
  return helperID(drive) && helperHash(digest) && data?.drive === drive && data.digest === digest &&
    Object.keys(data).length === 3 && Array.isArray(data.copies) && data.copies.length <= 256 &&
    data.copies.every(row => helperID(row?.model) && row.model !== drive && helperHash(row.content) &&
      Object.keys(row).length === 2) &&
    new Set(data.copies.map(row => row.model)).size === data.copies.length
}

function helperCopyButton(d,c) {
  if (!helperCopyAvailable(c,d,drives)) return null
  const fields = {drive:d.id,digest:c.sha256}
  const current = () => helperCopyAvailable(c,d,drives) && d.id === fields.drive && c.sha256 === fields.digest
  function open({model,content}) {
    if (!current()) return problem('PLAN_CHANGED')
    query = ''
    filters = {}
    return reload(d.id,'models',model,content,copy => {
      if (copy.confirmed !== true || !helperCopyAvailable(c,active,drives)) return problem('PLAN_CHANGED')
      details(copy)
    })
  }
  const find = button(w.helperCopies, async () => {
    if (busy || reviewing || !find.isConnected || !dialog.open) return
    if (!current()) return problem('PLAN_CHANGED')
    const data = await request('helpercopies',fields,w.helperWorking)
    if (data === undefined) return
    if (!current() || !helperCopiesMatch(data,fields)) return problem('CHECK_INCOMPLETE')
    if (data.copies.length === 1) return open(data.copies[0])
    const choices = data.copies.map(row => {
      const choice = button(el('span','',fact(w.identity,row.model),fact(w.content,row.content)), () => {
        if (!busy && !reviewing && choice.isConnected && dialog.open) return open(row)
      }, 'candidate helperCopyChoice')
      return choice
    })
    sheet(w.helperCopies, fact(w.drive,driveInfo(d)),fact(w.helperCandidate,c.repo),fact(w.digest,c.sha256),
      choices.length ? el('p','',w.helperCopyChoose) : el('p','error helperCopyMissing',w.helperCopyMissing),
      ...choices, actions(close(),button(w.refresh,() => helpers(d),'helperCopyRefresh')))
  }, 'link helperCopies','arrow')
  return find
}

async function helpers(d) {
  const data = await request('helpers', {drive:d.id}, w.helperWorking)
  if (data === undefined) return
  if (!drives.includes(d) || !helperMatches(data)) return problem('CHECK_INCOMPLETE')
  helperInventory(d,data)
}

function helperInventory(d, data) {
  const candidates = data.inventory.candidates.map(c => el('section', 'workItem helperCandidate',
    el('h3', '', safe(c.repo)), fact(w.weightSize,bytes(c.weight_bytes)), helperLocal(c),
    el('details', '', el('summary', '', w.technical), fact(w.file,c.path), fact(w.licence,c.licence),
      fact(w.helperRevision,c.revision), fact(w.digest,c.sha256), fact(w.repairBytes,bytes(c.minimum_repair_bytes)),
      fact(w.helperMinimum,bytes(c.minimum_free_bytes)),
      c.minimum_shortfall_bytes ? fact(w.shortfall,bytes(c.minimum_shortfall_bytes)) : null),
    helperCopyButton(d,c),
    canDownloadHelper(c,offline) ? button(w.helperDownload, () => helperDownload(d,c,() => helperInventory(d,data)),
      'link helperDownload','arrow') : null))
  sheet(w.helpers, el('div', 'helperInventory', fact(w.drive,driveInfo(d)),
    el('p', '', w.helperScope), fact(w.helperDate,data.inventory.observed_utc), ...candidates,
    el('p', 'muted', w.helperPinHint), fact(w.helperSuite,data.suite_sha256)),
    actions(close(), button(w.helperEvidence, () => helperEvidence(d,data), 'helperEvidence')))
}

function helperEvidence(d, preview) {
  const observer = el('input', 'rename helperObserver')
  const digest = el('input', 'rename helperDigest')
  const key = el('input', 'rename helperKey')
  const version = el('input', 'rename helperVersion')
  const error = el('p', 'error helperError')
  error.role = 'alert'
  for (const field of [observer,digest,key,version]) {
    field.autocomplete = 'off'
    field.spellcheck = false
    field.oninput = () => {
      error.textContent = ''
      field.removeAttribute('aria-invalid')
    }
  }
  const options = el('details', 'runtimeOptions helperRuntimeOptions', el('summary', '', w.helperCompare),
    el('p', 'muted', w.helperCompareHint), el('label', '', w.runtimeKey,key), el('label', '', w.helperVersion,version))
  const choose = primary(w.chooseHelperEvidence, check)
  choose.classList.add('chooseHelperEvidence')
  function show() {
    sheet(w.helperEvidence, fact(w.drive,driveInfo(d)), el('p', '', w.helperTrust),
      el('label', '', w.helperObserver,observer), el('label', '', w.helperDigest,digest),
      options, el('p', 'muted', w.helperFiles), error, actions(close(), choose))
  }
  function invalid(field, message) {
    if (field === key || field === version) options.open = true
    field.setAttribute('aria-invalid','true')
    field.focus()
    error.textContent = message
  }
  async function check() {
    if (!drives.includes(d)) return problem('PLAN_CHANGED')
    const fields = {drive:d.id,observer:kitPublicKey(observer.value),digest:digest.value.trim().toLowerCase()}
    if (!fields.observer) return invalid(observer,w.helperKeyInvalid)
    if (!helperHash(fields.digest)) return invalid(digest,w.helperDigestInvalid)
    if (key.value.trim() || version.value.trim()) {
      fields.key = kitPublicKey(key.value)
      fields.version = version.value.trim()
      if (!fields.key) return invalid(key,w.helperKeyInvalid)
      if (fields.key === fields.observer) return invalid(key,w.helperKeyReuse)
      if (!stableRuntime(fields.version)) return invalid(version,w.helperVersionInvalid)
    }
    error.textContent = ''
    const result = await request('helperevidence',fields,w.helperWorking, reply => {
      show()
      error.textContent = w.helperFailed + ' ' + safe(reply.error)
    })
    if (result === undefined) return
    if (result === false) return show()
    if (!drives.includes(d) || !helperMatches(result,fields,preview)) return problem('CHECK_INCOMPLETE')
    helperEvaluation(d,result,show)
  }
  show()
}

function helperEvaluation(d, data, again) {
  const e = data.evaluation
  const byHash = new Map(data.inventory.candidates.map(c => [c.sha256,c]))
  const ranked = byHash.get(e.ranked_first)
  const scores = e.results.map(s => el('section', 'workItem helperScore',
    el('h3', '', safe(byHash.get(s.content_sha256).repo)), fact(w.helperInstalled,bytes(s.installed_bytes)),
    fact(w.helperStreak,format('helperRuns',{count:s.consecutive_passes,total:s.runs})),
    el('details', '', el('summary', '', w.helperRecent), ...s.recent.map(r =>
      fact(format('helperRun',{number:r.sequence}),format(r.passes ? 'helperPass' : 'helperFail',{count:r.acceptable}))))))
  sheet(w.helperEvidence, el('div', 'helperEvaluation', fact(w.drive,driveInfo(d)),
    success(w.helperSigned), fact(w.helperDigest,e.evidence_sha256),
    el('section', 'workItem helperRank', el('h3', '', ranked ? w.helperFirst : w.helperNoRank),
      ranked ? fact(w.helperCandidate,ranked.repo) : null, ranked ? fact(w.digest,ranked.sha256) : null,
      el('p', 'muted', w.helperRules)),
    ranked ? el('section', 'workItem', el('h3', '', w.helperOnDrive), helperLocal(ranked),
      el('div', 'helperRuntime', fact(w.helperRuntime,w['helper_' + e.local.runtime])),
      fact(w.helperRuntimeHash,e.ranked_runtime_sha256), helperCopyButton(d,ranked)) : null,
    warning(w.helperBoundary), ...scores),
    actions(close(), button(w.helperReviewAgain, again, 'helperReviewAgain')))
}

export function canDownloadHelper(c, offline) {
  return offline === false && c?.pinned_entry_verified === false && c.qualified === false && helperHash(c.sha256)
}

export function helperDownloadMatches(p, fields, d, c) {
  const i = p?.input, r = p?.remote
  const uuid = id => typeof id === 'string' && /^[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(id)
  if (!canDownloadHelper(c,false) || fields.digest !== c.sha256 || fields.drive !== d.id || !uuid(d.id) ||
    p?.vault_id !== d.id || p.destination !== d.path || !uuid(p.plan_id) || !helperHash(p.plan_hash) ||
    p.version !== 1 || p.caller !== 'desktop' || p.effect !== 'costly' || p.offline !== false ||
    p.network !== true || p.disclosure !== false || p.execution !== false || p.permanent !== false ||
    p.trust_change !== false || !Array.isArray(p.files) || p.files.length ||
    ['deletions','pack_items','batch','kit','inverse','backup','removal','engine_damage','adoption',
      'vault_contents','removal_history','evidence_storage','web_retry_bytes'].some(k => k in p) ||
    i?.action !== 'hub' || i.repo !== c.repo || i.revision !== c.revision || i.variant !== c.path ||
    i.limit !== fields.limit || i.between !== fields.between ||
    !Array.isArray(i.include) || i.include.length || !Array.isArray(i.exclude) || i.exclude.length ||
    typeof i.name !== 'string' || !i.name || Object.keys(i).some(k =>
      !['action','repo','revision','name','variant','include','exclude','limit','between'].includes(k)) ||
    r?.revision !== c.revision || r.variant !== 'gguf' || r.licence !== c.licence ||
    r.source_url !== 'https://huggingface.co/'+c.repo+'/tree/'+c.revision || r.uploader !== c.repo.split('/')[0] ||
    !Array.isArray(r.missing) || typeof r.licence_review?.summary !== 'string' ||
    !Array.isArray(r.selected) || !helperCount(r.bytes) ||
    ('reuse' in r && !uuid(r.reuse?.model_id)) || p.copy_bytes !== p.download_bytes ||
    p.download_bytes !== (r.reuse ? 0 : r.bytes)) return false
  const seen = new Set()
  let total = 0, weights = 0
  for (const f of r.selected) {
    if (!f || typeof f.path !== 'string' || !f.path || seen.has(f.path) || !helperCount(f.size) ||
      !['sha256','git-blob-sha1','git-blob-sha256'].includes(f.algorithm) ||
      (f.algorithm === 'git-blob-sha1' ? !/^[0-9a-f]{40}$/.test(f.hash) : !helperHash(f.hash))) return false
    seen.add(f.path)
    total += f.size
    if (f.role === 'weights') {
      if (f.path !== c.path || f.size !== c.weight_bytes || f.algorithm !== 'sha256' || f.hash !== c.sha256)
        return false
      weights++
    } else if (!['licence','card','config','tokenizer','template'].includes(f.role)) return false
  }
  return weights === 1 && total === r.bytes
}

function helperDownload(d, c, back) {
  const settings = transferSettings()
  const cancel = button(w.cancel, back, 'helperDownloadCancel')
  const review = primary(w.reviewDownload, () => {
    if (busy || !review.isConnected) return
    if (!drives.includes(d) || !canDownloadHelper(c,offline)) return problem('PLAN_CHANGED')
    const limits = settings.read()
    if (limits) return plan('helperdownload', {drive:d.id,digest:c.sha256,...limits}, null,d,null,show,null,c)
  })
  review.classList.add('reviewHelperDownload')
  async function show() {
    if (reviewing) {
      reviewing = false
      if (await request('cancel', {}, null) === undefined) return
    }
    sheet(w.helperDownload, el('section', 'helperDownloadReview',
      fact(w.source,c.repo), fact(w.drive,driveInfo(d)), fact(w.revision,c.revision), fact(w.file,c.path),
      fact(w.digest,c.sha256), fact(w.weightSize,bytes(c.weight_bytes)), fact(w.licence,c.licence),
      el('p', '', w.pinnedHint), el('p', 'muted', w.helperDownloadScope)),
      settings.details, actions(cancel,review))
    cancel.focus({preventScroll:true})
  }
  show()
}
