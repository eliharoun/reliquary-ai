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
  if (!Array.isArray(rows) || rows.length > 256 || rows.some((r) => r?.verified !== false || !kitDigest(r.id)))
    return problem('CHECK_INCOMPLETE')
  const add = primary(w.addKit, () => kitEntry(d))
  add.classList.add('addKit')
  sheet(w.recoveryKits, fact(w.drive, driveInfo(d)),
    el('p', '', rows.length ? w.kitInventory : w.kitEmpty),
    rows.length === 256 ? warning(w.fullKits) : null,
    ...rows.map(({ id }) => el('section', 'workItem',
      fact(w.kitID, id), actions(button(w.verifyKit, () => kitEntry(d, id), 'verifyKit', 'check')))),
    actions(close(), add))
}

function kitEntry(d, id) {
  const field = el('input', 'rename kitKey')
  field.autocomplete = 'off'
  field.spellcheck = false
  const error = el('p', 'error')
  error.role = 'alert'
  field.oninput = () => {
    field.removeAttribute('aria-invalid')
    error.textContent = ''
  }
  const show = () => sheet(id ? w.verifyKit : w.addKit, fact(w.drive, driveInfo(d)),
    id ? fact(w.kitID, id) : el('p', '', w.kitFolder),
    el('p', '', w.kitKeyHint), el('label', '', w.kitKey, field), error,
    actions(close(), kitListButton(d), submit))
  const reject = () => {
    error.textContent = w.kitRejected
    show()
    field.focus()
  }
  const submit = primary(id ? w.checkKit : w.chooseKit, async () => {
    const key = kitPublicKey(field.value)
    if (!key) {
      field.setAttribute('aria-invalid', 'true')
      error.textContent = w.kitKeyInvalid
      field.focus()
      return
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
  submit.classList.add(id ? 'checkKit' : 'chooseKit')
  show()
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
