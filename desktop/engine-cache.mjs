// Cache writes affect only one private, signed target. A staged deletion
// may have no files left, but must never refer to a replacement live copy.
export function engineCacheMatches(p, {drive, version, signer, target, mode}) {
  const clear = mode !== 'copy'
  const finish = mode === 'finish'
  const hash = s => typeof s === 'string' && /^[a-f0-9]{64}$/.test(s)
  const count = n => Number.isSafeInteger(n) && n >= 0
  const i = p?.input
  const prefix = finish ? 'RELIQUARY_HOME/.removing-engine-cache-' : 'RELIQUARY_HOME/engine-cache-'
  if (!['copy','clear','finish'].includes(mode) || i?.action !== 'cache_engine' ||
    !hash(signer) || i.signer !== signer || i.version !== version || i.target !== target ||
    i.initialize !== false || i.clear !== clear || (finish ? i.finish_removal !== true : 'finish_removal' in i) ||
    p.caller !== 'desktop' || p.vault_id !== drive || p.offline !== true || p.network !== false ||
    p.execution !== false || p.disclosure !== false || p.trust_change !== false || p.permanent !== clear ||
    p.effect !== (clear ? 'permanent' : 'costly') || p.download_bytes !== 0 ||
    !count(p.copy_bytes) || !count(p.peak_bytes) || !count(p.free_bytes) || !count(p.expires_at) ||
    !hash(p.plan_hash) || typeof p.plan_id !== 'string' ||
    !/^[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}$/.test(p.plan_id) ||
    typeof p.destination !== 'string' || !p.destination.startsWith(prefix) ||
    !hash(p.destination.slice(prefix.length)) || !Array.isArray(p.files) ||
    ['deletions','remote','batch','kit','inverse','pack_items','engine_damage'].some(k => k in p)) return false
  const names = new Set()
  let size = 0
  for (const file of p.files) {
    const name = file?.path
    if (!count(file?.size) || !hash(file.sha256) || typeof name !== 'string' || names.has(name) ||
      /[\\\u0000-\u001f\u007f]/.test(name) ||
      (!['engine.json','engine.json.sig'].includes(name) && !name.startsWith('payload/')) ||
      name.split('/').some(part => !part || part === '.' || part === '..')) return false
    names.add(name)
    size += file.size
  }
  if (!count(size) || (!finish && (names.size < 3 || !names.has('engine.json') || !names.has('engine.json.sig'))))
    return false
  if (!p.copy_bytes) return p.peak_bytes === 0
  return !clear && p.copy_bytes === size && p.peak_bytes >= size
}

function engineCacheForm(d, row, initialKey) {
  const version = row.version
  const target = el('select', 'rename installSelection engineCacheTarget')
  for (const id of row.directories) {
    const option = el('option', '', id)
    option.value = id
    target.append(option)
  }
  const field = el('input', 'rename engineCacheKey')
  field.autocomplete = 'off'
  field.spellcheck = false
  field.value = initialKey || ''
  const error = el('p', 'error')
  error.role = 'alert'
  const hint = el('p', 'muted')
  field.oninput = target.onchange = () => {
    field.removeAttribute('aria-invalid')
    error.textContent = ''
    const item = row.inventories.find(item => item.target === target.value)
    hint.textContent = !item || field.value !== initialKey ? '' :
      item.static_dependencies !== 'matched' ? w.cacheUnsupported :
      item.cache_present ? w.cachePresent : w.cacheAbsent
  }
  target.onchange()
  function show() {
    sheet(w.manageEngineCache, fact(w.drive, driveInfo(d)), fact(w.runtimeChecked, version),
      el('p', '', w.cacheScope), el('label', '', w.cachePlatform, target), hint,
      el('label', '', w.runtimeKey, field), el('p', 'muted', w.installKeyHint), error,
      actions(close(), button(w.cachePreviewCopy, () => preview('copy'), 'previewCacheCopy')),
      el('p', 'muted', w.cacheClearHint),
      actions(button(w.cachePreviewClear, () => preview('clear'), 'danger previewCacheClear'),
        button(w.cachePreviewFinish, () => preview('finish'), 'danger previewCacheFinish')))
  }
  async function preview(mode) {
    const key = kitPublicKey(field.value)
    if (!key) {
      error.textContent = w.kitKeyInvalid
      field.setAttribute('aria-invalid', 'true')
      field.focus()
      return
    }
    const fields = {drive:d.id, version, target:target.value, mode, key}
    const result = await request('cacheengine', fields, w.cacheChecking, reply => {
      const reason = reply.error === 'NOT_FOUND' ? (mode === 'finish' ? w.cacheNoPending : w.cacheMissing) :
        reply.error === 'UNSUPPORTED' ? w.cacheUnsupported :
        reply.error === 'IDENTITY_UNCONFIRMED' ? w.install_IDENTITY_UNCONFIRMED : w.cacheFailed
      error.textContent = reason + ' ' + safe(reply.error)
      show()
    })
    if (!result) return
    if (!engineCacheMatches(result.plan, {...fields, signer:result.signer})) {
      await request('cancel', {}, null)
      return problem('PLAN_CHANGED')
    }
    engineCacheReview(d, result.plan, key, show)
  }
  show()
}

function engineCacheReview(d, p, key, edit) {
  reviewing = true
  const i = p.input
  const reuse = !i.clear && !p.copy_bytes
  const title = i.finish_removal ? w.cacheFinish : i.clear ? w.cacheClear : reuse ? w.cacheReuse : w.cacheCopy
  const typed = el('input', 'rename confirmation cacheConfirmation')
  typed.autocomplete = 'off'
  typed.spellcheck = false
  const cancel = button(w.cancel, async () => {
    if (busy) return
    reviewing = false
    if (await request('cancel', {}, null) !== undefined) edit()
  }, 'cancelEngineCache')
  const expired = () => Date.now() >= p.expires_at * 1000
  const approve = button(title, async () => {
    if (busy || !approve.isConnected || expired() || (i.clear && typed.value !== p.plan_id)) return
    reviewing = false
    approve.disabled = true
    sequence = -1
    operation = {id:p.plan_id, online:false, summary:fact(w.drive, driveInfo(d))}
    const out = await request('approve', {hash:p.plan_hash, confirmation:i.clear ? typed.value : i.signer},
      i.clear ? w.cacheRemoving : w.cachePreparing)
    operation = null
    if (!out) return
    if (out.operation_id !== p.plan_id || out.vault_id !== d.id) return problem('CHECK_INCOMPLETE')
    const message = i.finish_removal ? w.cacheFinished : i.clear ? w.cacheCleared : w.cacheReady
    sheet(w.manageEngineCache, el('div', 'engineCacheDone', success(message)),
      fact(w.drive, driveInfo(d)), fact(w.runtimeChecked, i.version), fact(w.cachePlatform, i.target),
      fact(w.receipt, out.operation_id), el('p', 'muted', w.installVerifyHint),
      actions(close(), button(w.verifyInstalled, () => runtimeInventory(d, key), 'verifyCached')))
  }, (i.clear ? 'danger confirmAction' : 'primary') + ' approveEngineCache')
  approve.disabled = i.clear
  typed.oninput = () => { approve.disabled = typed.value !== p.plan_id || expired() }
  const total = p.files.reduce((sum, file) => sum + file.size, 0)
  sheet(title, fact(w.drive, driveInfo(d)), fact(w.runtimeChecked, i.version), fact(w.cachePlatform, i.target),
    fact(w.installSigner, i.signer), fact(w.destination, p.destination),
    i.clear ? warning(i.finish_removal ? w.cacheFinishWarning : w.cacheClearWarning) :
      el('p', '', reuse ? w.cacheReuseHint : w.cacheScope),
    fact(w.fileCount, p.files.length + ' · ' + bytes(total)),
    p.files.length ? raw(w.reviewFiles, p.files) : warning(w.cacheEmptyPending),
    !i.clear ? fact(w.installCopy, bytes(p.copy_bytes)) : null,
    !i.clear ? fact(w.peak, bytes(p.peak_bytes)) : null,
    !i.clear ? fact(w.available, bytes(p.free_bytes)) : null,
    fact(w.expiry, new Date(p.expires_at * 1000).toLocaleString('en-GB')),
    i.clear ? el('div', 'fact', el('span', 'muted', w.confirmationId), el('bdi', 'cacheOperationId', p.plan_id)) : null,
    i.clear ? el('label', '', w.cacheTypeId, typed) : null,
    actions(cancel, approve))
  expireReview(approve, p.expires_at)
}
