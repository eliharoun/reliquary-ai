// Saved evidence is deliberately separate from the current inventory and backup counts.
export function savedStatus(check) {
  if (check?.status === 'unresolved_fault') return 'unresolved_fault'
  if (check?.incomplete_scan) return 'savedInterrupted'
  return ['never_checked', 'recent', 'stale', 'changed'].includes(check?.status)
    ? check.status : 'unconfirmed'
}

export function savedAction(id, words) {
  for (const labels of [words.jobActions, words.savedActions])
    if (Object.hasOwn(labels, id)) return labels[id]
  return words.unknown
}

function historyModel(row) {
  const check = row.check
  const fault = check?.last_fault
  const status = savedStatus(check)
  const utc = (iso) => iso ? iso.replace('T', ' ').replace(/Z$/, ' UTC') : w.never
  return el('section', 'workItem historyModel',
    el('strong', '', el('bdi', '', safe(row.name))),
    fact(w.savedModelID, row.id),
    fact(w.size, bytes(row.total_bytes)),
    fact(w.status, w[status]),
    check ? fact(w.savedPass, utc(check.last_full)) : null,
    fault ? fact(w.savedFault, utc(fault.time)) : null,
    fault ? fact(w.savedDamage, format('savedCounts', fault)) : null,
    fault?.metadata_changed ? warning(w.savedMetadata) : null,
    fault?.extra ? warning(w.savedExtra) : null,
    fault?.recovery_length_changed ? warning(w.savedRecovery) : null,
    check?.incomplete_scan && status === 'unresolved_fault' ? warning(w.savedInterrupted) : null,
  )
}

async function driveHistory(d, section = 'models', offset = 0) {
  const page = await request('drivehistory', { drive: d.id, section, offset: String(offset) })
  if (!page) return
  const models = section === 'models'
  const go = (n) => driveHistory(d, section, n)
  const end = offset + page.rows.length
  sheet(label(d),
    el('p', 'historyNotice', w.savedNotice),
    fact(w.seen, date(page.seen)),
    actions(close(), button(w.back, () => manageDrive(d)), models
      ? button(w.savedActivity, () => driveHistory(d, 'activity'), 'historyActivity', 'layers')
      : button(w.savedModels, () => driveHistory(d), 'historyModels', 'check')),
    el('h3', '', models ? w.savedModels : w.savedActivity),
    models ? null : el('p', 'muted', w.savedScope),
    el('div', 'historyPage',
      page.rows.length
        ? el('p', 'muted', format('savedRange', { start: offset + 1, end, total: page.total }))
        : el('p', '', models ? w.savedEmpty : w.savedNoActivity),
      ...page.rows.map((row) => models ? historyModel(row)
        : el('section', 'workItem historyEntry',
            el('strong', '', savedAction(row.action, w)),
            fact(w.receipt, row.id))),
    ),
    actions(close(),
      offset ? button(w.savedPrevious, () => go(Math.max(0, offset - 32))) : null,
      end < page.total ? button(w.savedNext, () => go(end)) : null),
  )
}
