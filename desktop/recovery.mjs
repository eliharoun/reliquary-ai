// Remembered copies help order the choices. Only the worker verifies a match.
export function recoveryOptions(all, source, remembered = [], donors = []) {
  const used = new Set([source, ...donors.map((d) => d.id)])
  const known = new Set(remembered)
  return all.filter((d) => d.free != null && !d.trashed && !used.has(d.id))
    .sort((a, b) => Number(known.has(b.id)) - Number(known.has(a.id)))
}

export function rescueMatches(p, m, source, spare, donors) {
  const paths = p.input?.from
  return donors.length > 0 && donors.length <= 32 &&
    new Set([source.id, spare.id, ...donors.map((d) => d.id)]).size === donors.length + 2 &&
    p.caller === 'desktop' && p.offline === true && p.network === false && p.execution === false &&
    p.disclosure === false && p.trust_change === false && p.permanent === false &&
    p.backup?.mode === 'create' && p.backup.source_vault === source.id &&
    p.backup.content_id === m.content_id && p.vault_id === spare.id &&
    p.destination === spare.path && p.input?.action === 'copy' && p.input.model === m.id &&
    p.input.to === spare.path && Array.isArray(paths) && paths.length === donors.length &&
    donors.every((d, i) => d.path === paths[i])
}

function donorFacts(donors = []) {
  return donors.map((d, i) => el('div', 'donorFact',
    fact(format('donorNumber', { number: i + 1 }), driveInfo(d))))
}

function recoveryDonors(m, previous = []) {
  const options = recoveryOptions(drives, active.id, m.remembered_vaults)
  const limit = Math.min(32, options.length - 1)
  if (limit < 1) {
    sheet(w.restore, modelInfo(m), el('p', '', w.needDonors),
      actions(close(), button(w.refreshDrives, () => reload(active.id, 'drives'))))
    return
  }
  const chosen = new Map(previous.map((d) => [d.id, d]))
  const group = el('div', 'donorList')
  group.role = 'group'
  group.setAttribute('aria-label', w.donor)
  const count = el('p', 'muted')
  count.role = 'status'
  const next = primary(w.chooseSpare, () => {
    if (chosen.size && chosen.size <= limit) destinations(m, 'spare', [...chosen.values()])
  })
  next.classList.add('chooseSpare')
  function update() {
    next.disabled = !chosen.size || chosen.size > limit
    count.textContent = format('donorCount', { count: chosen.size, limit })
    for (const box of group.querySelectorAll('input'))
      box.disabled = !box.checked && chosen.size >= limit
  }
  for (const d of options) {
    const box = el('input', 'donorChoice')
    box.type = 'checkbox'
    box.value = d.id
    box.checked = chosen.has(d.id)
    box.onchange = () => {
      if (box.checked) chosen.set(d.id, d)
      else chosen.delete(d.id)
      update()
    }
    const remembered = m.remembered_vaults?.includes(d.id)
    group.append(el('label', 'option', box, el('div', '',
      el('strong', '', label(d)),
      remembered ? el('div', 'muted', w.donorRemembered) : null,
      el('div', 'muted', safe(d.path) + ' · ' + d.id))))
  }
  update()
  sheet(w.donor, modelInfo(m), el('p', '', w.donorHelp), group, count, actions(close(), next))
}

function recoveryProblem(m, donors, reply) {
  const windows = reply.deficit_windows
  const short = reply.deficit > 0 && Array.isArray(windows) && windows.length
  sheet(w.recoveryBlocked, modelInfo(m),
    warning(short ? format('deficitTotal', { count: reply.deficit }) : w[reply.error] || w.wrong),
    el('p', '', short ? w.deficitHelp : w.donorRetry),
    ...(short ? windows.slice(0, 32).map((row) => el('div', 'deficitWindow',
      fact(format('repairWindow', { number: row.window }), row.blocks))) : []),
    short && windows.length > 32 ? raw(w.allDeficits, windows) : null,
    ...donorFacts(donors),
    actions(close(), button(w.editDonors, () => recoveryDonors(m, donors), 'editDonors')))
}

function rescueStats(out) {
  return el('section', 'rescueStats',
    fact(w.sourceRead, bytes(out.source_bytes)),
    fact(w.donorRead, bytes(out.donor_bytes)),
    fact(w.rebuiltBlocks, out.reconstructed_blocks ?? w.unknown),
    el('p', 'muted', w.rescueReadNote))
}
