// One picker selection grants one offline review, never a launch.
function runtimeInstall(d) {
  const version = el('input', 'rename installVersion')
  const key = el('input', 'rename installKey')
  for (const input of [version, key]) {
    input.autocomplete = 'off'
    input.spellcheck = false
  }
  version.placeholder = w.installExample
  const select = el('select', 'rename installSelection')
  for (const id of ['standard', 'extended', ...extendedTargets.filter((id) => !id.endsWith('-cudart'))]) {
    const option = el('option', '', w.installTargets[id])
    option.value = id
    select.append(option)
  }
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
  for (const field of [key, version, select]) field.oninput = () => {
    field.removeAttribute('aria-invalid')
    error.textContent = ''
  }
  const show = () => sheet(w.installRuntime, fact(w.drive, driveInfo(d)),
    el('p', '', w.installScope),
    el('label', '', w.installRelease, version),
    el('label', '', w.installSelection, select), selected,
    el('label', '', w.runtimeKey, key), el('p', 'muted', w.installKeyHint),
    error, actions(close(), choose))
  const choose = primary(w.chooseRuntime, async () => {
    const tag = version.value.trim()
    if (!stableRuntime(tag) || tag.slice(1).split('.').some((n) => Number(n) > 4294967295))
      return invalid(version, w.installVersionInvalid)
    const publicKey = kitPublicKey(key.value)
    if (!publicKey) return invalid(key, w.kitKeyInvalid)
    const requestFields = { drive: d.id, version: tag, key: publicKey, selection: select.value }
    const pick = await request('enginefolder', requestFields, null)
    if (!pick) return
    const plan = await request('addengine', requestFields, w.installChecking, (reply) => {
      error.textContent = w['install_' + reply.error] || w.installFailed
      show()
    })
    if (!plan) return
    if (!installMatches(plan, {...requestFields, signer: pick.signer})) {
      await request('cancel', {}, null)
      return problem('PLAN_CHANGED')
    }
    runtimeInstallReview(d, plan, pick.folder, publicKey, show)
  })
  choose.classList.add('chooseRuntime')
  show()
}

function runtimeInstallReview(d, p, folder, key, edit) {
  reviewing = true
  const i = p.input
  const approve = primary(i.reuse_staged ? w.finishRuntime : w.storeRuntime, async () => {
    if (busy || !approve.isConnected) return
    reviewing = false
    sequence = -1
    operation = { id: p.plan_id, online: false, summary: fact(w.drive, driveInfo(d)) }
    const out = await request('approve', { hash: p.plan_hash, confirmation: i.signer }, w.installingRuntime)
    operation = null
    if (!out) return
    if (out.operation_id !== p.plan_id || out.vault_id !== d.id) return problem('CHECK_INCOMPLETE')
    const verify = primary(w.verifyInstalled, () => runtimeInventory(d, key))
    verify.classList.add('verifyInstalled')
    sheet(w.runtimeInventory, el('div', 'runtimeStored', success(w.runtimeStored)),
      fact(w.drive, driveInfo(d)), fact(w.runtimeChecked, i.version), fact(w.receipt, out.operation_id),
      el('p', '', w.installVerifyHint), actions(close(), verify))
  })
  approve.classList.add('approveRuntime')
  const missing = new Set(i.missing_digests)
  sheet(w.installReview,
    fact(w.drive, driveInfo(d)), fact(w.source, folder), fact(w.destination, p.destination),
    fact(w.runtimeChecked, i.version), fact(w.runtimeCommit, i.commit),
    fact(w.runtimeKey, key), fact(w.installSigner, i.signer),
    fact(w.installCopy, bytes(p.copy_bytes)), fact(w.peak, bytes(p.peak_bytes)),
    fact(w.available, bytes(p.free_bytes)), el('p', 'muted', w.reserve),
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
