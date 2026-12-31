// A staged cleanup can legitimately have no files left. A new removal cannot.
export function engineRemovalMatches(p, {drive, version, signer, release, pending}) {
  const digest = (s) => typeof s === 'string' && /^[a-f0-9]{64}$/.test(s)
  const id = (s) => typeof s === 'string' && /^[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}$/.test(s)
  const i = p?.input
  if (i?.action !== 'remove_engine' || i.version !== version || !digest(signer) || i.signer !== signer ||
    !/^v(0|[1-9]\d*)(\.(0|[1-9]\d*)){2}$/.test(version) ||
    typeof release !== 'boolean' || i.release_retention !== release || typeof pending !== 'boolean' ||
    p.vault_id !== drive || p.caller !== 'desktop' || p.offline !== true ||
    p.network !== false || p.execution !== false || p.disclosure !== false || p.trust_change !== false ||
    p.permanent !== true || p.effect !== 'permanent' || p.peak_bytes !== 0 ||
    p.copy_bytes !== 0 || p.download_bytes !== 0 || !id(p.plan_id) || !digest(p.plan_hash) ||
    !Number.isSafeInteger(p.expires_at) || !Array.isArray(p.files) || typeof p.destination !== 'string' ||
    ['deletions','remote','batch','kit','inverse','pack_items','engine_damage'].some(k => k in p)) return false
  if ('dependent_kits' in p) {
    const kits = p.dependent_kits
    if (!Array.isArray(kits) || !kits.length || kits.length > 5) return false
    let previous = ''
    for (const target of kits) {
      if (typeof target !== 'string' || target <= previous ||
        !/^(?:(?:aarch64|x86_64)-(?:apple-darwin|unknown-linux-musl)|x86_64-pc-windows-msvc)$/.test(target)) return false
      previous = target
    }
  }
  if (pending) {
    const prefix = 'VAULT/.reliquary/staging/remove-engine-'
    if (!p.destination.startsWith(prefix) || !id(p.destination.slice(prefix.length))) return false
  } else if (p.destination !== 'VAULT/engines/llama.cpp/' + version) return false
  const paths = new Set()
  let total = 0
  for (const f of p.files) {
    if (!digest(f?.sha256) || !Number.isSafeInteger(f.size) || f.size < 0 ||
      typeof f.path !== 'string' || /[\\\u0000-\u001f\u007f]/.test(f.path) ||
      f.path.split('/').some(segment => !segment || segment === '.' || segment === '..') ||
      paths.has(f.path)) return false
    paths.add(f.path)
    total += f.size
  }
  return Number.isSafeInteger(total) && (pending ||
    ['source.json','source.json.sig','source.tar.gz'].every(name => paths.has(name)) &&
    p.files.some(f => /^[^/]+\/engine\.json$/.test(f.path)))
}

function engineRemovalForm(d, version, initialKey, pending, hasKit) {
  const title = pending ? w.finishEngine : w.removeEngine
  const field = el('input', 'rename removeEngineKey')
  field.value = initialKey || ''
  field.autocomplete = 'off'
  field.spellcheck = false
  const error = el('p', 'error')
  error.role = 'alert'
  field.oninput = () => {
    field.removeAttribute('aria-invalid')
    error.textContent = ''
  }
  const show = () => sheet(title, fact(w.drive, driveInfo(d)), fact(w.runtimeChecked, version),
    warning(pending ? w.enginePendingHint : w.engineRemoveHint),
    hasKit ? warning(w.engineKitRisk) : null,
    el('label', '', w.runtimeKey, field), el('p', 'muted', w.installKeyHint),
    error, actions(close(), review))
  async function preview(key, release) {
    const fields = {drive:d.id, version, key, retention:release ? 'release' : 'keep'}
    const result = await request('removeengine', fields, w.engineRemoveChecking, (reply) => {
      if (!release && reply.error === 'ENGINE_RETAINED') {
        sheet(w.engineProtected, fact(w.drive, driveInfo(d)), fact(w.runtimeChecked, version),
          warning(w.engineProtection), el('p', '', w.engineProtectionReview),
          actions(button(w.cancel, show), button(w.engineReleaseReview, () => preview(key, true), 'danger releaseEngine')))
      } else {
        error.textContent = w.engineRemoveFailed + ' ' + safe(reply.error)
        show()
      }
    })
    if (!result) return
    if (!engineRemovalMatches(result.plan, {drive:d.id, version, signer:result.signer, release, pending})) {
      await request('cancel', {}, null)
      return problem('PLAN_CHANGED')
    }
    engineRemovalReview(d, result.plan, pending, show)
  }
  const review = primary(w.reviewEngineRemoval, () => {
    const key = kitPublicKey(field.value)
    if (key) return preview(key, false)
    error.textContent = w.kitKeyInvalid
    field.setAttribute('aria-invalid', 'true')
    field.focus()
  })
  review.classList.add('reviewEngineRemoval')
  show()
}

function engineRemovalReview(d, p, pending, edit) {
  reviewing = true
  const i = p.input
  const typed = el('input', 'rename confirmation engineRemovalConfirm')
  typed.autocomplete = 'off'
  typed.spellcheck = false
  const expired = () => Date.now() >= p.expires_at * 1000
  const cancel = button(w.cancel, async () => {
    if (busy) return
    reviewing = false
    if (await request('cancel', {}, null) !== undefined) edit()
  }, 'cancelEngineRemoval')
  const approve = button(pending ? w.finishEngine : w.eraseEngine, async () => {
    if (busy || !approve.isConnected || typed.value !== i.version || expired()) return
    approve.disabled = true
    reviewing = false
    operation = {id:p.plan_id, online:false, summary:fact(w.drive, driveInfo(d))}
    sequence = -1
    const out = await request('approve', {hash:p.plan_hash, confirmation:typed.value}, w.engineRemoving)
    operation = null
    if (!out) return
    if (out.operation_id !== p.plan_id || out.vault_id !== d.id) return problem('CHECK_INCOMPLETE')
    sheet(w.runtimeInventory, el('div', 'engineRemoved', success(w.engineRemoved)),
      fact(w.drive, driveInfo(d)), fact(w.runtimeChecked, i.version), fact(w.receipt, out.operation_id),
      actions(close(), button(w.runtimeLocal, () => runtimeInventory(d), 'refreshAfterRemoval')))
  }, 'danger confirmAction approveEngineRemoval')
  approve.disabled = true
  typed.oninput = () => { approve.disabled = typed.value !== i.version || expired() }
  const size = p.files.reduce((n, f) => n + f.size, 0)
  function show(start) {
    const files = p.files.slice(start, start + 24)
    const end = start + files.length
    sheet(w.reviewEngineRemoval, fact(w.drive, driveInfo(d)), fact(w.destination, p.destination),
      fact(w.runtimeChecked, i.version), fact(w.installSigner, i.signer),
      warning(pending ? w.enginePendingHint : w.engineRemoveHint),
      i.release_retention ? warning(w.engineProtection) : null,
      ...(p.dependent_kits || []).map(target => el('section', 'workItem dependentKit',
        fact(w.runtimeConversion, target), warning(w.engineKitRisk))),
      files.length ? fact(w.fileCount, format('savedRange', {start:start+1, end, total:p.files.length})) :
        warning(w.engineEmptyPending),
      fact(w.engineRemoveBytes, bytes(size)),
      ...files.map(f => el('section', 'workItem deletionFile',
        fact(w.name, f.path), fact(w.size, bytes(f.size)), fact(w.checksum, f.sha256))),
      p.files.length > 24 ? actions(
        start ? button(w.savedPrevious, () => show(start-24)) : null,
        end < p.files.length ? button(w.savedNext, () => show(end)) : null) : null,
      fact(w.expiry, new Date(p.expires_at * 1000).toLocaleString('en-GB')),
      el('label', '', format('engineTypeVersion', {version:i.version}), typed),
      actions(cancel, approve))
  }
  show(0)
  expireReview(approve, p.expires_at)
}
