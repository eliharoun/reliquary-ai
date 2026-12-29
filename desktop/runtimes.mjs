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

function runtimeVersionView(row, d, key, hasKit, unfinished) {
  const commit = row.source?.commit || row.inventories[0]?.commit
  return el('section', 'workItem', el('h3', '', row.version),
    commit ? fact(w.runtimeCommit, commit) : null,
    row.source_commit_matched ? el('p', '', w.runtimeSourceMatch) : null,
    row.source ? runtimeEvidence(row.source) : row.source_present ? fact(w.runtimeSource, w.runtimeUnverified) : null,
    ...row.inventories.map(runtimeEvidence),
    ...(row.inventories.length ? [] : row.directories.map((id) => fact(w.runtimeUnverified, id))),
    unfinished ? warning(w.engineRestart) : null,
    !row.directories.length ? el('p', 'muted', w.runtimeNoTargets) :
      actions(button(w.repairEngine, () => engineRepairForm(d, row, key), 'repairEngine'),
        button(w.exportEngine, () => engineExportForm(d, row.version, key), 'exportEngine'),
        button(w.manageEngineCache, () => engineCacheForm(d, row, key), 'manageEngineCache'),
        button(w.removeEngine, () => engineRemovalForm(d, row.version, key, false, hasKit), 'danger removeEngine')))
}

async function runtimeInventory(d, key, online = false) {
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
    {version:data.latest?.tag, key}), 'fetchRuntime')
  download.disabled = offline
  const show = () => sheet(w.runtimeInventory, fact(w.drive, driveInfo(d)),
    data.latest ? runtimeReleaseView(data.latest) : null,
    count === 0 ? el('p', '', w.runtimeEmpty) :
      key ? el('div', 'runtimeChecked', success(w.runtimeFilesChecked)) : el('p', '', w.runtimeHint),
    el('p', 'muted', w.runtimeLimits),
    ...staged.map(v => el('section', 'workItem', fact(w.runtimePendingRemoval, v),
      actions(button(w.finishEngine, () => engineRemovalForm(d, v, key, true, hasKit(v)), 'danger finishEngine')))),
    ...data.engine_versions.map(row => runtimeVersionView(row, d, key, hasKit(row.version), pending.has(row.version))),
    ...data.conversion_kits.map((k) => el('section', 'workItem', el('h3', '', w.runtimeConversion),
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
  const i = p.input
  const targets = installTargets(selection)
  const single = selection !== 'standard' && selection !== 'extended'
  if (!targets.length || !stableRuntime(version) || !runtimeDigest(signer) ||
    p.caller !== 'desktop' || p.effect !== 'costly' || p.offline !== true ||
    p.execution !== false || p.network !== false || p.permanent !== false ||
    p.trust_change !== true || p.disclosure !== false || p.download_bytes !== 0 ||
    p.vault_id !== drive || p.destination !== 'VAULT/engines/llama.cpp/' + version ||
    i?.action !== 'add_engine' || i.version !== version || i.signer !== signer ||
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
    if (path === 'source.tar.gz') names.add(path)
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
