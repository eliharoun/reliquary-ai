// Only the worker can authenticate the signed lengths and verify retained bytes.
export function canReviewTails(scan, vault, model) {
  return !!(vault && model?.id && model.confirmed && scan?.vault_id === vault &&
    scan.model?.id === model.id && scan.model.confirmed && scan.altered === false && scan.long_files > 0)
}

export function tailReviewMatches(p, vault, model, folder) {
  if (!vault || !model || p?.vault_id !== vault || p.input?.model !== model ||
      p.caller !== 'desktop' || p.offline !== true || p.network !== false ||
      p.execution !== false || p.trust_change !== false || !Array.isArray(p.files) || !p.files.length)
    return false
  if (folder === null)
    return p.input.action === 'discard_tails' && p.destination === 'VAULT' &&
      p.effect === 'permanent' && p.permanent === true && p.disclosure === false
  return typeof folder === 'string' && folder.startsWith('/') &&
    p.input.action === 'export_tails' && p.input.to === p.destination &&
    p.destination === folder.replace(/\/$/, '') + '/extra-' + model &&
    p.effect === 'costly' && p.permanent === false && p.disclosure === true
}

function tailOptions(m) {
  return el('section', 'workItem',
    el('h3', '', w.tailTitle),
    el('p', '', w.tailExplain),
    el('div', 'driveChoices',
      button(w.tailPick, () => reviewTails(m, true), 'exportTails', 'drive'),
      button(w.tailReview, () => reviewTails(m, false), 'danger discardTails', 'trash'),
    ),
  )
}

async function reviewTails(m, exporting) {
  const drive = active
  const folder = exporting ? await request('choose', {}, null) : null
  if (exporting && !folder) return
  const p = await request(exporting ? 'exporttails' : 'discardtails', { model: m.id }, w.pending)
  if (!p) return
  if (drive !== active || !tailReviewMatches(p, drive.id, m.id, folder)) {
    await request('cancel', {}, null)
    return problem('PLAN_CHANGED')
  }
  reviewing = true
  const title = exporting ? w.tailExport : w.tailDiscard
  const field = el('input', exporting ? 'tailConsent' : 'rename confirmation')
  field.type = exporting ? 'checkbox' : 'text'
  field.autocomplete = 'off'
  field.spellcheck = false
  const ready = () => Date.now() < p.expires_at * 1000 &&
    (exporting ? field.checked : field.value === m.id)
  const confirm = button(title, async () => {
    if (busy || !confirm.isConnected || !ready()) return
    reviewing = false
    confirm.disabled = true
    const out = await request('approve', {
      hash: p.plan_hash, confirmation: exporting ? p.destination : field.value,
    })
    if (!out) return
    sheet(title,
      success(exporting ? w.tailSaved : w.tailRemoved),
      fact(w.identity, m.id),
      exporting ? fact(w.destination, p.destination) : null,
      exporting ? warning(w.tailPrivate) : null,
      fact(w.receipt, out.operation_id),
      actions(button(w.done, dismiss)),
    )
    afterReceipt = () => reload(drive.id, 'models')
  }, exporting ? 'primary confirmAction' : 'danger confirmAction')
  confirm.disabled = true
  field.oninput = field.onchange = () => { confirm.disabled = !ready() }
  function show(start) {
    const files = p.files.slice(start, start + 32)
    const end = start + files.length
    sheet(title,
      modelInfo(m),
      exporting ? fact(w.destination, p.destination) : null,
      exporting ? fact(w.requiredSpace, bytes(p.peak_bytes + 2 * 1024 ** 3)) : null,
      warning(exporting ? w.tailPrivate : w.tailDanger),
      fact(w.fileCount, format('savedRange', { start: start + 1, end, total: p.files.length })),
      ...files.map((f) => el('section', 'workItem tailFile',
        fact(w.name, f.path), fact(w.tailBytes, f.size.toLocaleString('en')), fact(w.digest, f.sha256))),
      p.files.length > 32 ? actions(
        start ? button(w.savedPrevious, () => show(start - 32)) : null,
        end < p.files.length ? button(w.savedNext, () => show(end)) : null,
      ) : null,
      raw(w.technical, p),
      exporting ? el('label', 'option', field, w.tailConsent) : el('label', '', w.tailType, field),
      actions(button(w.cancel, dismiss), confirm),
    )
  }
  show(0)
  expireReview(confirm, p.expires_at)
}
