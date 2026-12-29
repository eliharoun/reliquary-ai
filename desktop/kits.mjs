// Only the worker authenticates signed media. A listed directory ID is not a verification.
const kitPlatforms = [
  'aarch64-apple-darwin', 'x86_64-apple-darwin', 'x86_64-pc-windows-msvc',
  'aarch64-unknown-linux-musl', 'x86_64-unknown-linux-musl',
]
const kitDigest = (value) => typeof value === 'string' && /^[a-f0-9]{64}$/.test(value)
const kitSize = (size) => Number.isSafeInteger(size) && size > 0

export function kitPublicKey(text) {
  const key = text.trim()
  if (!/^ed25519:[A-Za-z0-9+/]{43}=$/.test(key)) return null
  const encoded = key.slice(8)
  return btoa(atob(encoded)) === encoded ? key : null
}

function kitTargetsMatch(k) {
  if (!Array.isArray(k?.targets) || !k.targets.length || !Array.isArray(k.missing)) return false
  const all = [...k.targets, ...k.missing]
  return all.length === kitPlatforms.length && kitPlatforms.every((name) => all.includes(name))
}

export function kitPlanMatches(p, d, folder, key) {
  const k = p.kit
  return p.caller === 'desktop' && p.offline === true && p.network === false &&
    p.disclosure === false && p.execution === false && p.permanent === false &&
    p.trust_change === true && p.input?.action === 'add_kit' &&
    p.destination === d.path && p.vault_id === d.id && kitTargetsMatch(k) &&
    k.key === key && k.source === folder && kitDigest(k.id) && kitSize(k.bytes) &&
    typeof k.present === 'boolean' && p.copy_bytes === (k.present ? 0 : k.bytes)
}

export function kitReportMatches(row, id) {
  return kitTargetsMatch(row) && row.id === id && kitDigest(id) && row.verified === true &&
    row.qualified === false && row.execution === false &&
    kitDigest(row.archive_sha256) && kitSize(row.archive_bytes)
}

export function kitInventoryMatches(rows) {
  if (!Array.isArray(rows) || rows.length > 512) return false
  const ids = new Set()
  let pending = 0
  for (const row of rows) {
    if (!kitDigest(row?.id) || ids.has(row.id) || row.verified !== false ||
      Object.keys(row).length !== (row.pending === true ? 3 : 2)) return false
    ids.add(row.id)
    if (row.pending === true) pending++
  }
  return pending <= 256 && rows.length - pending <= 256
}

export function kitRemovalMatches(p, {drive, id, signer, pending}) {
  const uuid = s => typeof s === 'string' && /^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(s)
  const i = p?.input, details = p?.kit_removal
  if (i?.action !== 'remove_kit' || !kitDigest(id) || i.id !== id || !kitDigest(signer) ||
    i.signer !== signer || Object.keys(i).length !== 3 || typeof pending !== 'boolean' ||
    typeof details?.staged !== 'boolean' || (details.staged && !pending) || typeof details.last !== 'boolean' || Object.keys(details).length !== 2 ||
    !uuid(drive) || p.vault_id !== drive || !uuid(p.plan_id) || p.plan_id === drive ||
    p.caller !== 'desktop' || p.version !== 1 || p.offline !== true || p.network !== false ||
    p.permanent !== true || p.effect !== 'permanent' || p.disclosure !== false ||
    p.execution !== false || p.trust_change !== false || p.peak_bytes !== 0 ||
    p.copy_bytes !== 0 || p.download_bytes !== 0 || !Number.isSafeInteger(p.free_bytes) || p.free_bytes < 0 ||
    !Number.isInteger(p.device) || p.device < 0 || !Number.isInteger(p.directory) || p.directory <= 0 ||
    !kitDigest(p.baseline) || !kitDigest(p.private_context) || !kitDigest(p.plan_hash) ||
    !kitSize(p.created_at) || !kitSize(p.expires_at) || p.expires_at - p.created_at !== 1800 ||
    !Array.isArray(p.files) || p.files.length > 3 || Object.keys(p).length !== 26) return false
  if (details.staged) {
    const prefix = 'VAULT/.reliquary/staging/remove-kit-'
    if (typeof p.destination !== 'string' || !p.destination.startsWith(prefix) ||
      !uuid(p.destination.slice(prefix.length))) return false
  } else if (p.destination !== 'VAULT/recovery/kit-' + id) return false
  const expected = ['kit.json','kit.sig','kit.tar.gz']
  let previous = -1
  for (const f of p.files) {
    const index = expected.indexOf(f?.path)
    if (index <= previous || !kitDigest(f.sha256) || !kitSize(f.size) ||
      Object.keys(f).length !== 3 || (f.path === 'kit.json' && f.sha256 !== id) ||
      (f.path === 'kit.sig' && f.size !== 88)) return false
    previous = index
  }
  return details.staged || p.files.length === expected.length
}

function kitPlatformsView(k) {
  const group = (title, targets) => el('section', 'workItem', el('h3', '', title),
    ...targets.map((target) => fact(w.kitPlatforms[target], target)))
  return el('div', '', group(w.kitIncluded, k.targets),
    k.missing.length ? group(w.kitMissing, k.missing) : null, el('p', 'muted', w.kitLimits))
}

function kitListButton(d) {
  return button(w.listKits, () => recoveryKits(d), 'listKits')
}

async function recoveryKits(d) {
  const rows = await request('kits', { drive: d.id })
  if (!rows) return
  if (!kitInventoryMatches(rows))
    return problem('CHECK_INCOMPLETE')
  const add = primary(w.addKit, () => kitEntry(d))
  add.classList.add('addKit')
  sheet(w.recoveryKits, fact(w.drive, driveInfo(d)),
    el('p', '', rows.length ? w.kitInventory : w.kitEmpty),
    rows.filter(r => !r.pending).length === 256 ? warning(w.fullKits) : null,
    ...rows.map(({ id, pending = false }) => el('section', 'workItem',
      fact(w.kitID, id), pending ? warning(w.kitInterrupted) : null,
      actions(pending ? null : button(w.verifyKit, () => kitEntry(d, id), 'verifyKit', 'check'),
        button(pending ? w.finishKitRemoval : w.removeKit, () => kitEntry(d, id, pending), 'danger removeKit')))),
    actions(close(), add))
}

function kitEntry(d, id, pending) {
  const removing = typeof pending === 'boolean'
  const title = removing ? (pending ? w.finishKitRemoval : w.removeKit) : (id ? w.verifyKit : w.addKit)
  const field = el('input', 'rename kitKey')
  field.autocomplete = 'off'
  field.spellcheck = false
  const error = el('p', 'error')
  error.role = 'alert'
  field.oninput = () => {
    field.removeAttribute('aria-invalid')
    error.textContent = ''
  }
  const show = () => sheet(title, fact(w.drive, driveInfo(d)),
    id ? fact(w.kitID, id) : el('p', '', w.kitFolder),
    removing ? warning(pending ? w.kitInterrupted : w.kitRemovalHint) : null,
    el('p', '', w.kitKeyHint), el('label', '', w.kitKey, field), error,
    actions(close(), kitListButton(d), submit))
  const reject = () => {
    error.textContent = w.kitRejected
    show()
    field.focus()
  }
  const submit = primary(removing ? w.reviewKitRemoval : id ? w.checkKit : w.chooseKit, async () => {
    const key = kitPublicKey(field.value)
    if (!key) {
      field.setAttribute('aria-invalid', 'true')
      error.textContent = w.kitKeyInvalid
      field.focus()
      return
    }
    if (removing) {
      const result = await request('removekit', {drive:d.id, id, key}, w.kitChecking, reject)
      if (!result) return
      if (!kitRemovalMatches(result.plan, {drive:d.id, id, signer:result.signer, pending})) {
        await request('cancel', {}, null)
        return problem('PLAN_CHANGED')
      }
      return kitRemovalReview(d, result.plan)
    }
    if (id) {
      const row = await request('verifykit', { drive: d.id, id, key }, w.kitChecking, reject)
      if (!row) return
      if (!kitReportMatches(row, id)) return problem('CHECK_INCOMPLETE')
      sheet(w.verifyKit, el('div', 'kitVerified', success(w.kitVerified)),
        fact(w.drive, driveInfo(d)), fact(w.kitID, id), fact(w.kitKey, key),
        fact(w.kitArchive, bytes(row.archive_bytes)), fact(w.kitHash, row.archive_sha256),
        kitPlatformsView(row), actions(close(), kitListButton(d)))
      return
    }
    const folder = await request('kitfolder', {}, null)
    if (!folder) return
    const p = await request('addkit', { drive: d.id, key }, w.kitChecking, reject)
    if (!p) return
    if (!kitPlanMatches(p, d, folder, key)) {
      await request('cancel', {}, null)
      return problem('PLAN_CHANGED')
    }
    kitReview(d, p, show)
  })
  submit.classList.add(removing ? 'reviewKitRemoval' : id ? 'checkKit' : 'chooseKit')
  show()
}

function kitRemovalReview(d, p) {
  reviewing = true
  const {id, signer} = p.input
  const typed = el('input', 'rename confirmation kitRemovalConfirm')
  typed.autocomplete = 'off'
  typed.spellcheck = false
  const valid = () => typed.value === id && Date.now() < p.expires_at * 1000
  const cancel = button(w.cancel, async () => {
    if (busy) return
    reviewing = false
    if (await request('cancel', {}, null) !== undefined) await recoveryKits(d)
  }, 'cancelKitRemoval')
  const approve = button(p.kit_removal.staged ? w.finishKitRemoval : w.eraseKit, async () => {
    if (busy || !approve.isConnected || !valid()) return
    approve.disabled = true
    reviewing = false
    operation = {id:p.plan_id, online:false, summary:fact(w.drive, driveInfo(d))}
    sequence = -1
    const out = await request('approve', {hash:p.plan_hash, confirmation:typed.value}, w.working)
    operation = null
    if (!out) return
    if (out.operation_id !== p.plan_id || out.vault_id !== d.id || out.model_id !== null)
      return problem('CHECK_INCOMPLETE')
    sheet(w.recoveryKits, el('div', 'kitRemoved', success(w.kitRemoved)),
      fact(w.drive, driveInfo(d)), fact(w.kitID, id), fact(w.receipt, out.operation_id),
      actions(close(), kitListButton(d)))
  }, 'danger confirmAction approveKitRemoval')
  approve.disabled = true
  typed.oninput = () => { approve.disabled = !valid() }
  sheet(w.reviewKitRemoval, fact(w.drive, driveInfo(d)), fact(w.kitID, id),
    fact(w.destination, p.destination), fact(w.installSigner, signer),
    warning(p.kit_removal.staged ? w.kitInterrupted : w.kitRemovalHint),
    p.kit_removal.last ? el('div', 'kitLast', warning(w.kitLast)) : null,
    ...p.files.map(f => el('section', 'workItem deletionFile',
      fact(w.name, f.path), fact(w.size, bytes(f.size)), fact(w.checksum, f.sha256))),
    !p.files.length ? warning(w.kitCleanupOnly) : null,
    fact(w.expiry, new Date(p.expires_at * 1000).toLocaleString('en-GB')),
    el('label', '', w.kitTypeID, typed), actions(cancel, approve))
  expireReview(approve, p.expires_at)
}

function kitReview(d, p, edit) {
  const k = p.kit
  reviewing = true
  const approve = primary(k.present ? w.reuseKit : w.storeKit, async () => {
    if (busy || !approve.isConnected) return
    reviewing = false
    const out = await request('approve', { hash: p.plan_hash, confirmation: k.id }, w.working)
    if (!out) return
    if (out.operation_id !== p.plan_id || out.vault_id !== d.id) return problem('CHECK_INCOMPLETE')
    sheet(w.recoveryKits, el('div', 'kitStored', success(k.present ? w.kitReused : w.kitStored)),
      fact(w.drive, driveInfo(d)), fact(w.kitID, k.id), el('p', '', w.kitKeep),
      actions(close(), kitListButton(d)))
  })
  approve.classList.add('approveKit')
  sheet(w.kitReview, fact(w.destination, driveInfo(d)), fact(w.source, k.source),
    fact(w.kitID, k.id), fact(w.kitKey, k.key), fact(w.kitSize, bytes(k.bytes)),
    fact(w.peak, bytes(p.peak_bytes)), fact(w.available, bytes(p.free_bytes)),
    el('p', 'muted', w.reserve), kitPlatformsView(k),
    k.present ? el('p', '', w.kitPresent) : null,
    warning(w.kitConsent),
    fact(w.expiry, new Date(p.expires_at * 1000).toLocaleString('en-GB')),
    actions(button(w.cancel, async () => {
      if (busy) return
      reviewing = false
      if (await request('cancel', {}, null) !== undefined) edit()
    }, 'cancelKit'), approve))
  expireReview(approve, p.expires_at)
}

// Creation and backup receipts can lead to a separate offline kit review.
// Refresh the worker inventory first, as a newly created vault was not in it.
function receiptKits(id, path) {
  return button(w.recoveryKits, async () => {
    const data = await request('list', { drive: id })
    if (!data) return
    const drive = data.drives.find((item) => item.id === id)
    if (!drive || drive.trashed || drive.free == null || drive.path !== path)
      return problem('PLAN_CHANGED')
    await recoveryKits(drive)
  }, 'receiptKits')
}
