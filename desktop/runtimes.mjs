// Keep the supported target IDs in sync with rlq-engine/src/release.rs.
const standardTargets = ['windows-x64-cpu', 'windows-x64-vulkan', 'macos-arm64-metal',
  'linux-x64-cpu', 'linux-x64-vulkan']
const extendedTargets = [...standardTargets,
  'linux-arm64-cpu', 'linux-arm64-vulkan', 'windows-arm64-cpu', 'windows-arm64-vulkan',
  'linux-x64-cuda', 'linux-x64-cudart', 'windows-x64-cuda', 'windows-x64-cudart',
  'linux-arm64-cuda', 'linux-arm64-cudart', 'windows-arm64-cuda', 'windows-arm64-cudart']
const stableRuntime = (v) => typeof v === 'string' && /^v(0|[1-9]\d*)(\.(0|[1-9]\d*)){2}$/.test(v)
const runtimeDigest = (s) => typeof s === 'string' && /^[a-f0-9]{64}$/.test(s)
const runtimeCommit = (s) => typeof s === 'string' && /^[a-f0-9]{40}$/.test(s)

export function runtimeReleaseMatches(r) {
  function valid(g, targets) {
    if (!Array.isArray(g?.missing) || !Array.isArray(g.without_digest) || 'candidates' in g ||
      g.complete !== (g.missing.length === 0)) return false
    const ids = [...g.missing, ...g.without_digest]
    return new Set(ids).size === ids.length && ids.every((id) => targets.includes(id))
  }
  return r?.tag_commit_checked === true && stableRuntime(r.tag) && runtimeCommit(r.commit) &&
    (r.annotation_sha === null || runtimeCommit(r.annotation_sha)) &&
    valid(r.standard, standardTargets) && valid(r.extended, extendedTargets) &&
    ['missing','without_digest'].every((field) => standardTargets.every((id) =>
      r.standard[field].includes(id) === r.extended[field].includes(id)))
}

export function runtimeMatches(data, drive, checked, online) {
  if (data?.vault_id !== drive || data.checked_online !== online ||
    (online ? !runtimeReleaseMatches(data.latest) : 'latest' in data) ||
    !Array.isArray(data.engine_versions) || !Array.isArray(data.conversion_kits) ||
    !Array.isArray(data.pending_removals) || !data.pending_removals.every(stableRuntime)) return false
  const signed = (item) => item?.execution === false && runtimeDigest(item.manifest_sha256) &&
    typeof item.recovery_verified === 'boolean'
  for (const row of data.engine_versions) {
    if (!stableRuntime(row?.version) || row.verified !== false || !Array.isArray(row.directories) ||
      !row.directories.every((id) => extendedTargets.includes(id)) ||
      !Array.isArray(row.inventories) || row.inventories.length !== (checked ? row.directories.length : 0) ||
      (checked && row.source_present ? !signed(row.source) : row.source !== null)) return false
    const compare = online && data.latest.tag === row.version
    const commit = compare ? data.latest.commit : row.source?.commit ?? row.inventories[0]?.commit
    if (row.source && (!runtimeCommit(commit) || row.source.commit !== commit ||
      (compare && row.source_commit_matched !== true))) return false
    if (!row.inventories.every((item, index) => signed(item) && !('cache_key' in item) &&
      item.target === row.directories[index] && runtimeCommit(commit) && item.commit === commit &&
      ['matched','unresolved','unsupported'].includes(item.static_dependencies) &&
      (compare ? ['sha256_matched','unlisted','no_digest'].includes(item.release_comparison)
        : !('release_comparison' in item)))) return false
  }
  return data.conversion_kits.every((k) => k?.execution === false && stableRuntime(k.release) &&
    (checked ? signed(k.evidence) && k.evidence.qualified === false && k.evidence.recovery_verified &&
      k.evidence.release === k.release && k.evidence.target === k.target : k.evidence === null))
}

// Called only after runtimeReleaseMatches. Missing digests are a separate
// disclosure. They never count as missing files or confer publisher trust.
export function availableRuntimeSelections(latest) {
  const missing = new Set(latest?.extended.missing)
  return ['standard', 'extended', ...extendedTargets.filter(id => !id.endsWith('-cudart'))]
    .filter(id => installTargets(id).every(target => !missing.has(target)))
}

function runtimeReleaseView(r) {
  function coverage(g, cls, title) {
    return el('section', 'workItem ' + cls, el('h3', '', title),
      g.complete ? el('p', 'runtimeComplete', w.runtimeComplete) : null,
      ...g.missing.map((id) => el('div', 'runtimeMissing', fact(w.missing, id))),
      ...g.without_digest.map((id) => fact(w.runtimeNoDigest, id)))
  }
  return el('div', 'runtimeRelease', el('h3', '', w.runtimeRelease),
    fact(w.runtimeTag, r.tag), fact(w.runtimeCommit, r.commit),
    r.annotation_sha ? fact(w.runtimeAnnotation, r.annotation_sha) : null,
    !availableRuntimeSelections(r).length ? el('p', 'runtimeUnavailable', w.runtimeUnavailable) : null,
    coverage(r.standard, 'runtimeStandard', w.runtimeStandard),
    coverage(r.extended, 'runtimeExtended', w.runtimeExtended),
    el('p', 'muted', w.runtimeReleaseLimits))
}

function runtimeEvidence(item) {
  const deps = item.static_dependencies
  return el('section', 'workItem',
    el('h3', '', safe(item.target || w.runtimeSource)),
    fact(w.runtimeManifest, item.manifest_sha256),
    deps ? fact(w.runtimeDependencies, w['dependencies_' + deps]) : null,
    item.release_comparison ? fact(w.runtimeComparison, w['comparison_' + item.release_comparison]) : null,
    fact(w.runtimeRepair, item.recovery_verified ? w.verified : w.runtimeUnverified),
    item.cache_present === true ? fact(w.runtimeCache, w.verified) :
      item.cache_present === false ? fact(w.runtimeCacheCost, bytes(item.cache_peak_bytes)) : null,
    item.quantizer_sha256 ? fact(w.runtimeQuantizer, item.quantizer_sha256) : null,
    raw(w.technical, item))
}

function runtimeVersionView(row, d, key, installed, unfinished) {
  const commit = row.source?.commit || row.inventories[0]?.commit
  const available = conversionTargets.filter(id => !installed.some(kit => kit.target === id))
  return el('section', 'workItem', el('h3', '', row.version),
    commit ? fact(w.runtimeCommit, commit) : null,
    row.source_commit_matched ? el('p', '', w.runtimeSourceMatch) : null,
    row.source ? runtimeEvidence(row.source) : row.source_present ? fact(w.runtimeSource, w.runtimeUnverified) : null,
    ...row.inventories.map(runtimeEvidence),
    ...(row.inventories.length ? [] : row.directories.map((id) => fact(w.runtimeUnverified, id))),
    unfinished ? warning(w.engineRestart) : null,
    row.source_present && !unfinished && available.length ? actions(
      button(w.addConversion, () => conversionForm(d, row.version, key, available), 'addConversion')) : null,
    !row.directories.length ? el('p', 'muted', w.runtimeNoTargets) :
      actions(button(w.repairEngine, () => engineRepairForm(d, row, key), 'repairEngine'),
        button(w.exportEngine, () => engineExportForm(d, row.version, key), 'exportEngine'),
        button(w.manageEngineCache, () => engineCacheForm(d, row, key), 'manageEngineCache'),
        button(w.removeEngine, () => engineRemovalForm(d, row.version, key, false, installed.length > 0), 'danger removeEngine')))
}

async function runtimeInventory(d, key, online = false, expectedKit = null) {
  if (online && offline) return
  const retry = (reply) => {
    const message = reply.error === 'ALTERED' ? w.runtimeConflict
      : reply.error === 'CANCELLED' ? w.checkStoppedHint
      : ['IDENTITY_UNCONFIRMED','DAMAGED','INVALID_INPUT'].includes(reply.error) ? w.runtimeVerifyFailed
      : w[reply.error] || w.wrong
    sheet(w.runtimeInventory, warning(message), fact(w.drive, driveInfo(d)),
      el('p', 'muted', safe(reply.error)),
      actions(close(), key ? button(w.verifyRuntime, () => runtimeKeyForm(d)) : null,
        button(w.runtimeLocal, () => runtimeInventory(d))))
  }
  const data = await request(online ? 'checkengines' : 'engines',
    {drive:d.id, ...(key ? {key} : {})}, online ? w.runtimeContact : w.ready, retry)
  if (!data) return
  if (!runtimeMatches(data, d.id, Boolean(key), online)) return problem('CHECK_INCOMPLETE')
  if (expectedKit && data.conversion_kits.filter(k => k.release === expectedKit.version &&
    k.target === expectedKit.target && k.evidence?.manifest_sha256 === expectedKit.hash).length !== 1)
    return problem('PLAN_CHANGED')
  const count = data.engine_versions.reduce((n, r) => n + r.directories.length + Number(r.source_present), 0)
    + data.conversion_kits.length
  const hasKit = version => data.conversion_kits.some(k => k.release === version)
  const pending = new Set(data.pending_removals)
  const staged = data.pending_removals.filter(v => !data.engine_versions.some(row => row.version === v))
  const check = button(w.runtimeOnline, () => {
    const confirm = primary(w.runtimeConfirm, () => runtimeInventory(d, key, true))
    confirm.classList.add('confirmRuntimeOnline')
    sheet(w.runtimeOnline, fact(w.drive, driveInfo(d)), el('p', '', w.runtimeDisclosure),
      el('p', 'muted', key ? w.runtimeCompare : w.runtimeMetadata),
      actions(button(w.cancel, show), confirm))
  }, 'runtimeOnline')
  check.disabled = offline
  const download = button(w.fetchRuntime, () => runtimeInstall(d, true,
    {latest:data.latest, key}), 'fetchRuntime')
  download.disabled = offline || !availableRuntimeSelections(data.latest).length
  const show = () => sheet(w.runtimeInventory, fact(w.drive, driveInfo(d)),
    data.latest ? runtimeReleaseView(data.latest) : null,
    count === 0 ? el('p', '', w.runtimeEmpty) :
      key ? el('div', 'runtimeChecked', success(w.runtimeFilesChecked)) : el('p', '', w.runtimeHint),
    el('p', 'muted', w.runtimeLimits),
    ...staged.map(v => el('section', 'workItem', fact(w.runtimePendingRemoval, v),
      actions(button(w.finishEngine, () => engineRemovalForm(d, v, key, true, hasKit(v)), 'danger finishEngine')))),
    ...data.engine_versions.map(row => runtimeVersionView(row, d, key,
      data.conversion_kits.filter(k => k.release === row.version), pending.has(row.version))),
    ...data.conversion_kits.map((k) => el('section', 'workItem conversionKit', el('h3', '', w.runtimeConversion),
      el('p', 'muted', w.conversionLimits),
      fact(w.runtimeChecked, k.release), k.evidence ? runtimeEvidence(k.evidence) : fact(w.runtimeUnverified, k.target))),
    offline ? el('p', 'muted', w.offline) : null,
    actions(close(), button(w.installRuntime, () => runtimeInstall(d), 'installRuntime'), download, check,
      count ? button(w.verifyRuntime, () => runtimeKeyForm(d), 'verifyRuntime') : null))
  show()
}

function runtimeKeyForm(d) {
  const field = el('input', 'rename runtimeKey')
  field.autocomplete = 'off'
  field.spellcheck = false
  const error = el('p', 'runtimeError error')
  error.role = 'alert'
  field.oninput = () => {
    field.removeAttribute('aria-invalid')
    error.textContent = ''
  }
  const submit = primary(w.checkRuntime, () => {
    const key = kitPublicKey(field.value)
    if (!key) {
      error.textContent = w.kitKeyInvalid
      field.setAttribute('aria-invalid', 'true')
      field.focus()
      return
    }
    runtimeInventory(d, key)
  })
  submit.classList.add('checkRuntime')
  sheet(w.verifyRuntime, fact(w.drive, driveInfo(d)), el('p', '', w.runtimeKeyHint),
    el('label', '', w.runtimeKey, field), error, actions(close(), submit))
}

export function installTargets(selection) {
  if (selection === 'standard') return [...standardTargets]
  if (selection === 'extended') return [...extendedTargets]
  if (!extendedTargets.includes(selection) || selection.endsWith('-cudart')) return []
  return selection.endsWith('-cuda') ? [selection, selection + 'rt'] : [selection]
}

const fetchPartial = (name) => typeof name === 'string' &&
  /^\.fetch-[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}\.partial$/.test(name)
const fetchDestination = (output, version) => (output === '/' ? '' : output) + '/llama-' + version

// Match release.rs, including the separately named CUDA runtime companion.
function fetchAsset(target, version) {
  const [os, arch, backend] = target.split('-')
  const companion = backend === 'cudart'
  const prefix = companion && os === 'windows' ? 'cudart-llama-bin-' :
    (companion ? 'cudart-' : '') + 'llama-' + version + '-bin-'
  if (os === 'macos') return prefix + 'macos-arm64.tar.gz'
  const kind = backend.startsWith('cuda') ? 'cuda-13.5-' :
    backend === 'cpu' && os === 'linux' ? '' : backend + '-'
  return os === 'windows' ? prefix + 'win-' + kind + arch + '.zip' :
    prefix + 'ubuntu-' + kind + arch + '.tar.gz'
}

// The worker checks signatures against the supplied key. Bind its estimate to
// the selected platform set and recompute the budget before showing a result.
export function runtimePlanMatches(result, {mode, version, selection, size, uses, target, drive}) {
  const p = result?.plan, engine = p?.engine, v = p?.volume
  const installed = mode === 'installed', targets = installTargets(selection)
  const count = n => Number.isSafeInteger(n) && n >= 0
  const sameSet = (actual, expected) => Array.isArray(actual) && actual.length === expected.length &&
    new Set(actual).size === actual.length && expected.every(x => actual.includes(x))
  if (!engine || !targets.length || !drive || target === drive || !runtimeDigest(result.signer) ||
    Object.keys(result).length !== 2 || (!installed && mode !== 'folder') ||
    !stableRuntime(version) || version.slice(1).split('.').some(n => Number(n) > 4294967295) ||
    engine.version !== version || !runtimeCommit(engine.commit) || engine.installed !== installed ||
    !sameSet(engine.targets,targets) || typeof engine.reuse_staged !== 'boolean' ||
    !count(p.engine_bytes) || (installed ? engine.reuse_staged || p.engine_bytes !== 0 : !p.engine_bytes) ||
    !Array.isArray(engine.missing_digests) || Object.keys(engine).length !== 6) return false
  const assets = new Set(['source.tar.gz', ...targets.map(t => fetchAsset(t,version))])
  if (!engine.missing_digests.every(name => assets.delete(name))) return false
  if (Object.keys(p).length !== 15 || !count(p.extra_device_bytes) ||
    typeof p.observed_utc !== 'string' || !/^\d{4}-\d{2}-\d{2}$/.test(p.observed_utc) ||
    p.refresh_required !== true || p.destination_verified !== false || p.reserve_bytes !== 2 ** 31 ||
    !count(p.capacity_bytes) || size !== p.capacity_bytes / 1e9 + 'GB' ||
    typeof uses !== 'string' || !sameSet(p.uses,uses.split(',')) || !Array.isArray(p.uncovered) ||
    !count(p.new_peak_bytes) || !Array.isArray(p.copies) || !Array.isArray(p.recommendations)) return false
  if (target ? v?.vault_id !== target || !count(v.available_bytes) ||
    !count(v.allocation_unit) || !v.allocation_unit ||
    [v.same_volume,v.shared_backing_detected,v.independence_confirmed].some(flag => typeof flag !== 'boolean')
    : v !== null) return false
  const budget = Math.max(0, Math.min(p.capacity_bytes, v?.available_bytes ?? Infinity) - p.reserve_bytes)
  let copies = 0, models = 0
  for (const row of p.copies) {
    if (!count(row?.peak_bytes) || typeof row.proposed !== 'boolean') return false
    if (row.proposed) copies += row.peak_bytes
  }
  for (const row of p.recommendations) {
    if (!count(row?.peak_bytes) || !Array.isArray(row.covers) ||
      typeof row.present !== 'boolean' || typeof row.additional !== 'boolean') return false
    if (!row.present && (row.covers.length || row.additional)) models += row.peak_bytes
  }
  return (!v || (v.budget_bytes === budget && v.proposed_bytes === copies &&
      (!copies || (v.independence_confirmed && !v.same_volume && !v.shared_backing_detected)))) &&
    p.engine_shortfall_bytes === Math.max(0,p.engine_bytes-budget) &&
    p.new_peak_bytes === models && copies + models <= Math.max(0,budget-p.engine_bytes)
}

export function fetchMatches(p, {drive, version, selection, signer, output, resume}) {
  const i = p?.input
  const targets = installTargets(selection)
  if (!targets.length || !stableRuntime(version) || version.slice(1).split('.').some(n => Number(n) > 4294967295) ||
    !runtimeDigest(signer) || !drive || typeof output !== 'string' || !output.startsWith('/') ||
    (resume !== '' && !fetchPartial(resume)) || !i || p.caller !== 'desktop' || p.effect !== 'costly' ||
    p.vault_id !== drive || p.offline !== false || p.network !== true || p.trust_change !== true ||
    ['remote','deletions','pack_items','batch','kit','inverse','backup','removal','engine_damage',
      'adoption','vault_contents','removal_history','evidence_storage','web_retry_bytes'].some(key => Object.hasOwn(p,key)) ||
    p.disclosure !== false || p.execution !== false || p.permanent !== false ||
    p.destination !== fetchDestination(output, version) || i.to !== p.destination ||
    i.action !== 'fetch_engine' || i.version !== version || i.signer !== signer ||
    i.target !== (['standard','extended'].includes(selection) ? null : selection) ||
    i.all !== (selection === 'extended') || !runtimeCommit(i.commit) ||
    (i.annotation !== null && !runtimeCommit(i.annotation)) ||
    i.resume_from !== (resume || undefined) ||
    (resume ? !Array.isArray(i.reused_archives) || !i.reused_archives.length : 'reused_archives' in i) ||
    !Array.isArray(i.missing_digests) || !i.missing_digests.includes('source.tar.gz') ||
    !Array.isArray(p.files) || p.files.length !== 3 * (targets.length + 1)) return false
  const records = new Set(['source.json','source.json.sig'])
  const archives = new Set(['source.tar.gz'])
  for (const id of targets) {
    records.add(id + '/engine.json')
    records.add(id + '/engine.json.sig')
    archives.add(id + '/' + fetchAsset(id, version))
  }
  const names = new Set([...archives].map(path => path.split('/').pop()))
  if (!i.missing_digests.every(name => names.delete(name))) return false
  const reused = new Set(i.reused_archives)
  if (resume && reused.size !== i.reused_archives.length) return false
  let copy = 0, download = 0
  for (const file of p.files) {
    if (!runtimeDigest(file?.sha256) || !Number.isSafeInteger(file.size) || file.size <= 0) return false
    if (records.delete(file.path)) copy += file.size
    else if (!archives.delete(file.path)) return false
    else if (reused.delete(file.path)) copy += file.size
    else download += file.size
  }
  return !reused.size && !records.size && !archives.size && copy === p.copy_bytes && download === p.download_bytes &&
    Number.isSafeInteger(p.peak_bytes) && p.peak_bytes >= copy + download &&
    Number.isSafeInteger(p.free_bytes) && p.free_bytes >= p.peak_bytes
}

export function installMatches(p, {drive, version, selection, signer}) {
  const i = p?.input
  const targets = installTargets(selection)
  const single = selection !== 'standard' && selection !== 'extended'
  const id = value => typeof value === 'string' &&
    /^[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(value)
  if (!targets.length || !stableRuntime(version) || !runtimeDigest(signer) ||
    !id(drive) || !id(p?.plan_id) || p.plan_id === drive || p.version !== 1 ||
    !runtimeDigest(p.plan_hash) || !Number.isSafeInteger(p.created_at) || p.created_at <= 0 ||
    !Number.isSafeInteger(p.expires_at) || p.expires_at !== p.created_at + 1800 ||
    !Number.isSafeInteger(p.peak_bytes) || p.peak_bytes <= p.copy_bytes ||
    !Number.isSafeInteger(p.free_bytes) || p.free_bytes < p.peak_bytes + 2 ** 31 ||
    ['remote','deletions','pack_items','batch','kit','kit_removal','inverse','backup','removal','engine_damage',
      'adoption','vault_contents','removal_history','evidence_storage','web_retry_bytes'].some(k => k in p) ||
    p.caller !== 'desktop' || p.effect !== 'costly' || p.offline !== true ||
    p.execution !== false || p.network !== false || p.permanent !== false ||
    p.trust_change !== true || p.disclosure !== false || p.download_bytes !== 0 ||
    p.vault_id !== drive || p.destination !== 'VAULT/engines/llama.cpp/' + version ||
    i?.action !== 'add_engine' || Object.keys(i).length !== 9 || i.version !== version || i.signer !== signer ||
    !runtimeCommit(i.commit) || i.target !== (single ? selection : null) ||
    i.all !== (selection === 'extended') || !/^\.version-[0-9a-f]{64}\.ready$/.test(i.staging) ||
    !Number.isSafeInteger(p.copy_bytes) || p.copy_bytes < 0 || i.reuse_staged !== (p.copy_bytes === 0) ||
    !Array.isArray(p.files) || p.files.length !== targets.length + 1 ||
    !Array.isArray(i.missing_digests)) return false
  const names = new Set()
  const remaining = new Set(targets)
  for (const file of p.files) {
    if (!runtimeDigest(file?.sha256) || !Number.isSafeInteger(file.size) || file.size <= 0) return false
    const path = file.path
    if (path === 'source.tar.gz') {
      if (!i.reuse_staged && p.copy_bytes <= file.size) return false
      names.add(path)
    }
    else {
      if (typeof path !== 'string') return false
      const [target, name, extra] = path.split('/')
      if (extra !== undefined || !remaining.delete(target) ||
        !/^[a-zA-Z0-9_-][a-zA-Z0-9._-]*\.(tar\.gz|zip)$/.test(name)) return false
      names.add(name)
    }
  }
  return !remaining.size && names.size === p.files.length &&
    i.missing_digests.every((name) => names.delete(name))
}

// Portable conversion platforms are distinct from the llama.cpp binary IDs.
const conversionTargets = [
  'aarch64-apple-darwin','x86_64-apple-darwin','x86_64-pc-windows-msvc',
  'aarch64-unknown-linux-musl','x86_64-unknown-linux-musl',
]

export function conversionMatches(p, {drive,version,signer,target}) {
  const i = p?.input
  const id = s => typeof s === 'string' && /^[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(s)
  if (i?.action !== 'add_conversion' || Object.keys(i).length !== 4 ||
    !stableRuntime(version) || version.slice(1).split('.').some(n => Number(n) > 4294967295) ||
    !conversionTargets.includes(target) || !runtimeDigest(signer) || !id(drive) ||
    i.version !== version || i.signer !== signer || i.target !== target ||
    p.destination !== 'VAULT/engines/convert-kit/' + version + '/' + target ||
    p.version !== 1 || p.caller !== 'desktop' || p.vault_id !== drive || p.effect !== 'costly' ||
    p.offline !== true || p.network !== false || p.trust_change !== true ||
    p.permanent !== false || p.execution !== false || p.disclosure !== false || p.download_bytes !== 0 ||
    !id(p.plan_id) || !runtimeDigest(p.plan_hash) || !Number.isSafeInteger(p.created_at) ||
    !Number.isSafeInteger(p.expires_at) || p.expires_at !== p.created_at + 1800 ||
    !Number.isSafeInteger(p.peak_bytes) || !Number.isSafeInteger(p.free_bytes) || p.free_bytes < p.peak_bytes ||
    !Array.isArray(p.files) || p.files.length < 8 || p.files.length > 6 + 2 * 512 ||
    ['remote','deletions','pack_items','batch','kit','inverse','backup','removal','engine_damage',
      'adoption','vault_contents','removal_history','evidence_storage','web_retry_bytes'].some(k => k in p)) return false
  const required = new Set(['conversion.json','conversion.json.sig','payload/LICENSE',
    'payload/convert_hf_to_gguf.py','payload/python.tar.gz','payload/python.LICENSE'])
  const packages = new Set(), licences = new Set()
  let total = 0, payload = 0
  for (const file of p.files) {
    if (!runtimeDigest(file?.sha256) || !Number.isSafeInteger(file.size) || file.size <= 0 ||
      typeof file.path !== 'string' || file.path.length > 520) return false
    total += file.size
    if (file.path.startsWith('payload/')) {
      if (file.size > 8 * 2 ** 30) return false
      payload += file.size
    }
    if (required.delete(file.path)) {
      if (file.path === 'conversion.json' && file.size > 4 * 2 ** 20) return false
      if (file.path === 'conversion.json.sig' && file.size !== 88) return false
      continue
    }
    const wheel = /^payload\/([a-z0-9]+(?:_[a-z0-9]+)*)-[0-9][a-zA-Z0-9._]*(?:-[a-zA-Z0-9._]+){3}\.whl$/.exec(file.path)
    const licence = /^payload\/([a-z0-9]+(?:_[a-z0-9]+)*)\.LICENSE$/.exec(file.path)
    if (wheel && !packages.has(wheel[1]) && !file.path.includes('..')) packages.add(wheel[1])
    else if (licence && !licences.has(licence[1]) && licence[1] !== 'python') licences.add(licence[1])
    else return false
  }
  return !required.size && packages.size > 0 && packages.size === licences.size &&
    [...packages].every(name => licences.has(name)) && payload <= 32 * 2 ** 30 &&
    total === p.copy_bytes && total < p.peak_bytes
}

// This list comes from unverified directory names. A selection is only a
// request to verify that tool, never evidence of its presence or usability.
export function shrinkChoices(data, drive, tool) {
  if (!['conversion','quantizer'].includes(tool) || !runtimeMatches(data, drive, false, false)) return null
  const choices = []
  const versions = new Set()
  const stored = new Set()
  const pending = new Set(data.pending_removals)
  for (const row of data.engine_versions) {
    if (versions.has(row.version) || typeof row.source_present !== 'boolean' ||
      new Set(row.directories).size !== row.directories.length) return null
    versions.add(row.version)
    if (!row.source_present || pending.has(row.version)) continue
    stored.add(row.version)
    if (tool === 'quantizer') {
      for (const target of row.directories) {
        if (target.endsWith('-cudart') || (target.endsWith('-cuda') && !row.directories.includes(target+'rt'))) continue
        choices.push({version:row.version, target})
      }
    }
  }
  if (tool === 'conversion') {
    const seen = new Set()
    for (const kit of data.conversion_kits) {
      const id = kit.release + '/' + kit.target
      if (!conversionTargets.includes(kit.target) || typeof kit.source_present !== 'boolean' || seen.has(id)) return null
      seen.add(id)
      if (kit.source_present && stored.has(kit.release)) choices.push({version:kit.release, target:kit.target})
    }
  }
  return choices
}

export function shrinkToolMatches(check, {model,content,tool,version,target,signer,on,context}) {
  const count = n => Number.isSafeInteger(n) && n >= 0
  const kit = tool === 'conversion'
  const proof = kit ? check?.conversion_kit : check?.quantizer
  if (!proof || (!kit && tool !== 'quantizer') || !stableRuntime(version) ||
    proof.release !== version || proof.target !== target || !runtimeDigest(signer) ||
    proof.signer_sha256 !== signer || !runtimeDigest(proof.manifest_sha256) || !runtimeDigest(proof.source_sha256) ||
    typeof model !== 'string' || !model || check.model_id !== model ||
    !runtimeDigest(content) || check.parent_content_id !== content ||
    check.execution !== false || check.output_bytes !== null || check.workspace_bytes !== null ||
    check.quantizer_verified !== false || check.conversion_kit_verified !== kit ||
    typeof check.matrix_check_available !== 'boolean' || (kit && check.matrix_check_available) ||
    check.input_kind !== (kit ? 'safetensors' : 'gguf') || check.eligible_precision !== !kit ||
    !count(check.original_bytes) || !count(check.weight_bytes) || check.weight_bytes === 0 ||
    check.original_bytes < check.weight_bytes || !count(check.tensor_count) || !count(check.free_bytes) ||
    check.budget_bytes !== Math.max(0,check.free_bytes - 2 ** 31) ||
    Object.keys(check).some(k => !['model_id','parent_content_id','input_kind','original_bytes','weight_bytes',
      'tensor_count','free_bytes','budget_bytes','matrix_check_available','eligible_precision','conversion_kit_verified','quantizer_verified',
      'execution','output_bytes','workspace_bytes',kit ? 'conversion_kit' : 'quantizer','target'].includes(k))) return false
  if (kit) return conversionTargets.includes(target) && !('target' in check) &&
    Object.keys(proof).length === 7 && proof.qualified === false &&
    typeof proof.python === 'string' && /^3\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/.test(proof.python)
  if ('target' in check) {
    const t = check.target
    if (!t || Object.keys(t).length !== 9 || t.hypothetical !== Boolean(on) || !count(t.context) || !t.context ||
      (t.minimum_layout_bytes !== null && (!count(t.minimum_layout_bytes) || !t.minimum_layout_bytes)) ||
      (context !== undefined && String(t.context) !== String(context)) ||
      ![t.kv_bytes,t.memory_ceiling_bytes,t.weight_ceiling_bytes,t.retained_bytes,
        t.repair_at_ceiling_bytes,t.peak_with_reserve_bytes].every(count)) return false
  }
  if (!extendedTargets.includes(target) || target.endsWith('-cudart') ||
    Object.keys(proof).length !== 15 || typeof proof.imports_matched !== 'boolean' ||
    !runtimeDigest(proof.executable_sha256)) return false
  // A verified inventory or cache never establishes an independent release pin.
  if (!['unqualified','mismatch','matched'].includes(proof.qualification)) return false
  const strict = ['macos-arm64-metal','linux-x64-cpu','linux-arm64-cpu'].includes(target)
  if (proof.qualification !== 'unqualified' && (!strict || !proof.imports_matched)) return false
  if (proof.qualification === 'matched'
    ? typeof proof.build !== 'string' || !/^b[1-9][0-9]{0,9}$/.test(proof.build)
    : proof.build !== null) return false
  const unknown = proof.startup_code_bytes === null && proof.session_peak_bytes === null &&
    proof.startup_library_count === null
  if (target.endsWith('-cuda')) return runtimeDigest(proof.companion_sha256) && unknown &&
    proof.cache_verified === null && proof.cache_peak_bytes === null
  if (proof.companion_sha256 !== null || typeof proof.cache_verified !== 'boolean' ||
    !count(proof.cache_peak_bytes) || proof.cache_verified !== (proof.cache_peak_bytes === 0)) return false
  if (!proof.imports_matched) return unknown
  return count(proof.startup_code_bytes) && proof.startup_code_bytes > 0 &&
    count(proof.startup_library_count) && proof.startup_library_count <= 4095 &&
    count(proof.session_peak_bytes) && proof.session_peak_bytes >= proof.startup_code_bytes &&
    (proof.cache_verified || proof.cache_peak_bytes >= proof.startup_code_bytes)
}
