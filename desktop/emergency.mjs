// The host owns the picked folders. The renderer keeps their names for review only.
export function emergencyDigest(text) {
  const value = text.trim().toLowerCase()
  return /^[0-9a-f]{64}$/.test(value) ? value : null
}

function coverageWindows(rows, missing) {
  if (!Number.isSafeInteger(missing) || missing < 0 || !Array.isArray(rows)) return null
  const counts = new Map()
  let previous = -1, total = 0
  for (const row of rows) {
    if (!row || Object.keys(row).length !== 2 || !Number.isSafeInteger(row.window) ||
      row.window <= previous || !Number.isSafeInteger(row.blocks) || row.blocks < 1 ||
      row.blocks > 4096) return null
    previous = row.window
    counts.set(row.window,row.blocks)
    total += row.blocks
  }
  return total === missing ? counts : null
}

// WebKit may reorder fields. Compare the file details the user reviewed,
// even if the replacement damage has exactly the same block count.
function sameRecoveryRows(a,b) {
  return a === b || (Array.isArray(a) && Array.isArray(b) && a.length === b.length &&
    a.every((row,i) => row === b[i] || (row && b[i] && typeof row === 'object' &&
      typeof b[i] === 'object' && Object.keys(row).length === Object.keys(b[i]).length &&
      Object.keys(row).every(k => Object.hasOwn(b[i],k) && row[k] === b[i][k]))))
}

function primaryMatches(reply,s) {
  const r = s.report
  const id = value => typeof value === 'string' &&
    /^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(value)
  const digest = value => typeof value === 'string' && /^[0-9a-f]{64}$/.test(value)
  if (!reply || !Array.isArray(s.donors) || typeof r?.intact !== 'boolean' ||
    !digest(s.expected) || r?.identity_sha256 !== s.expected || r.altered !== false ||
    !id(r.pin?.model) || !id(r.pin.vault) || !['fingerprint','content','record'].every(k => digest(r.pin[k])) ||
    !['vault','model','fingerprint','content','record'].every(k => reply.pin?.[k] === r.pin[k]) ||
    !['affected_files','seal_issues','index_valid'].every(k => sameRecoveryRows(r[k],reply[k])) ||
    !['omitted_files','unexpected_files','differing_files','identity_sha256','altered','intact','damaged_blocks','repair_blocks_damaged','deficit',
      'external_index'].every(k => r[k] === reply[k])) return false
  // A donor can supply the only authenticated index. In that case the
  // original inspection still has no per-window figures to compare.
  if (r.deficit === null) return r.deficit_windows === null && reply.deficit_windows === null
  const before = coverageWindows(r.deficit_windows,r.deficit)
  const after = coverageWindows(reply.deficit_windows,reply.deficit)
  return !!before && !!after && [...before].every(([k,n]) => after.get(k) === n)
}

export function vaultInspectionMatches(report, expected) {
  return primaryMatches(report, {report, expected, donors:[]}) &&
    !('donor_coverage' in report) && !('recovery_test' in report) &&
    ['seal_issues','affected_files'].every(k => Array.isArray(report[k]) &&
      report[k].every(row => typeof row?.path === 'string'))
}

export function donorCoverageMatches(reply,s) {
  const r = s.report, c = reply?.donor_coverage
  if (!primaryMatches(reply,s) || !c || Object.keys(c).length !== 3 ||
    c.donors !== s.donors.length || c.donors < 1 || c.donors > 32) return false
  const combined = coverageWindows(c.deficit_windows,c.missing_blocks)
  if (!combined || (r.intact && c.missing_blocks)) return false
  if (r.deficit === null) return true
  const before = coverageWindows(r.deficit_windows,r.deficit)
  return [...combined].every(([k,n]) => n <= (before.get(k) ?? 0))
}

export function recoveryTestMatches(reply,s) {
  const trial = reply?.recovery_test
  if (!trial || Object.keys(trial).length !== 2 || !Array.isArray(s.donors)) return false
  if (s.donors.length ? !donorCoverageMatches(reply,s) :
      !primaryMatches(reply,s) || 'donor_coverage' in reply || reply.deficit === null) return false
  const missing = s.donors.length ? reply.donor_coverage.missing_blocks : reply.deficit
  const count = trial.reconstructed_blocks
  if (missing > 0) return !reply.intact && trial.blocks_verified === false && count === null
  return trial.blocks_verified === true && Number.isSafeInteger(count) && count >= 0 &&
    (!reply.intact || count === 0) && (reply.damaged_blocks === null ||
      (Number.isSafeInteger(reply.damaged_blocks) && count <= reply.damaged_blocks))
}

function recoveryTestView(t) {
  return el('section','workItem recoveryTest',
    t.blocks_verified ? el('div','recoveryTestPassed',success(w.recoveryTestPassed),
      fact(w.recoveryTestCount,t.reconstructed_blocks)) :
      el('div','recoveryTestShort',warning(w.recoveryTestShort)),
    el('p','muted',w.recoveryTestNote))
}

function donorCoverageView(c) {
  return el('section','workItem donorCoverage',
    fact(w.coverageCount,c.donors),fact(w.coverageMissing,c.missing_blocks),
    c.missing_blocks ? warning(w.deficitHelp) : success(w.coverageEnough),
    ...c.deficit_windows.slice(0,32).map(row => el('div','donorCoverageWindow',
      fact(format('repairWindow',{number:row.window}),row.blocks))),
    c.deficit_windows.length > 32 ? raw(w.allDeficits,c.deficit_windows) : null,
    el('p','muted',w.coverageNote))
}

export function emergencyMatches(p, s) {
  const i = p.input
  const r = s.report
  return !s.vault && r?.altered === false && r.identity_sha256 === s.expected &&
    r.pin?.vault === p.vault_id && r.pin?.fingerprint === p.private_context &&
    p.caller === 'desktop' && p.offline === true && p.network === false &&
    p.execution === false && p.disclosure === false && p.trust_change === false &&
    p.permanent === false && p.destination === s.folder + '/Recovered model' &&
    i?.action === 'restore' && i.to === p.destination && i.model === s.model &&
    i.evidence === s.evidence && i.identity_sha256 === s.expected &&
    Array.isArray(i.from) && i.from.length === s.donors.length && i.from.length <= 32 &&
    i.from.every((path, index) => path === s.donors[index])
}

let emergencyOpen = false
async function emergencyRestore() {
  if (!await request('emergencyReset', {}, null)) return
  emergencyOpen = true
  const s = { donors: [] }
  const hash = el('input', 'rename emergencyHash')
  hash.autocomplete = 'off'
  hash.spellcheck = false
  const error = el('div', 'error')
  error.role = 'alert'
  hash.oninput = () => {
    error.textContent = ''
    hash.removeAttribute('aria-invalid')
  }
  function pick(role, title, cls) {
    return button(title, async () => {
      const path = await request('emergencyPick', { role }, null)
      if (!path) return
      s.coverage = s.trial = null
      if (role === 'donor' || role === 'backup') {
        s.donors.push(s.vault ? {role, path} : path)
      } else {
        if (role !== 'folder') {
          s.donors = []
          s.model = s.vault = s.folder = null
        }
        s[role] = path
      }
      if (s.report) options()
      else start()
    }, cls)
  }
  function start() {
    const inspect = primary(s.vault ? w.inspectVault : w.inspectSealed, async () => {
      s.expected = emergencyDigest(hash.value)
      if (!s.expected) {
        error.textContent = w.digestRequired
        hash.setAttribute('aria-invalid', 'true')
        hash.focus()
        return
      }
      const report = await request(s.vault ? 'vaultinspect' : 'inspectsealed', { expected: s.expected }, w.ready, (reply) =>
        startFailure(reply, start, s.vault ? w.vaultRetry : w.emergencyRetry))
      if (!report) return
      if (s.vault ? !vaultInspectionMatches(report,s.expected) : report.identity_sha256 !== s.expected || !report.pin) return problem('PLAN_CHANGED')
      s.report = report
      options()
    })
    inspect.classList.add(s.vault ? 'inspectVault' : 'inspectSealed')
    inspect.disabled = !s.model && !s.vault
    sheet(w.emergency, el('p', '', w.emergencyHelp),
      el('label', '', w.identityDigest, hash), error,
      actions(pick('evidence', w.pickEvidence, 'pickEvidence')),
      s.evidence ? fact(w.evidenceFolder, s.evidence) : null,
      s.evidence ? actions(pick('vault', w.pickVault, 'pickVault'), pick('model', w.pickSealed, 'pickSealed')) : null,
      s.vault || s.model ? fact(w.source, s.vault || s.model) : null,
      actions(close(), inspect))
  }
  function startFailure(reply, retry, hint = w.emergencyRetry) {
    const short = reply.deficit > 0 && Array.isArray(reply.deficit_windows)
    sheet(w.recoveryBlocked,
      warning(short ? format('deficitTotal', { count: reply.deficit }) : w[reply.error] || w.wrong),
      el('p', '', short ? w.deficitHelp : reply.error === 'NOT_ENOUGH_SPACE' ? w.spaceHint : hint),
      ...(short ? reply.deficit_windows.slice(0, 32).map((row) =>
        fact(format('repairWindow', { number: row.window }), row.blocks)) : []),
      short && reply.deficit_windows.length > 32 ? raw(w.allDeficits, reply.deficit_windows) : null,
      reply.shortfall_bytes ? fact(w.shortfall, bytes(reply.shortfall_bytes)) : null,
      el('p', 'muted', safe(reply.error)), actions(close(), button(w.adjust, retry, 'adjustEmergency')))
  }
  function identity() {
    return [fact(w.identity, s.report.pin.model), fact(w.source, s.vault || s.model),
      fact(w.evidenceFolder, s.evidence), fact(w.identityDigest, s.expected)]
  }
  function options() {
    const r = s.report
    const test = button(w.testRecovery, async () => {
      if (busy || !test.isConnected) return
      s.coverage = s.trial = null
      const reply = await request(s.vault ? 'vaulttrial' : 'testrecovery', { expected:s.expected }, w.ready,
        error => startFailure(error, options, w.coverageRetry))
      if (!reply) return
      if (!recoveryTestMatches(reply,s)) return problem('PLAN_CHANGED')
      s.trial = reply.recovery_test
      s.coverage = reply.donor_coverage
      options()
      const result = dialog.querySelector('.recoveryTest')
      result.tabIndex = -1
      result.focus()
    }, 'testRecovery')
    const inspect = button(w.inspectDonors, async () => {
      if (busy || !inspect.isConnected || !s.donors.length) return
      s.coverage = s.trial = null
      const reply = await request(s.vault ? 'vaultinspect' : 'inspectdonors', { expected: s.expected }, w.ready, (error) =>
        startFailure(error, options, w.coverageRetry))
      if (!reply) return
      if (!donorCoverageMatches(reply,s)) return problem('PLAN_CHANGED')
      s.coverage = reply.donor_coverage
      options()
      const result = dialog.querySelector('.donorCoverage')
      result.tabIndex = -1
      result.focus()
    }, 'inspectDonors')
    let preview = null
    if (!s.vault) {
      preview = primary(w.previewEmergency, async () => {
        s.coverage = s.trial = null
        const p = await request('emergency', { expected: s.expected }, w.pending, (reply) =>
          startFailure(reply, options))
        if (!p) return
        if (!emergencyMatches(p, s)) {
          await request('cancel', {}, null)
          return problem('PLAN_CHANGED')
        }
        review(p)
      })
      preview.classList.add('previewEmergency')
      preview.disabled = !s.folder
    }
    sheet(w.report, r.altered ? warning(w.emergencyConflict) :
      r.intact ? success(w.checkedHere) : warning(s.vault ? w.vaultDamage : w.emergencyDamage),
      ...identity(),
      ...r.seal_issues.map((file) => fact(w['seal_' + file.status], file.path)),
      ...r.affected_files.slice(0, 3).map((file) => fact(w['file_' + file.reason], file.path)),
      r.affected_files.length > 3 ? raw(format('otherFiles', { count: r.affected_files.length - 3 }),
        r.affected_files.slice(3)) : null,
      r.omitted_files ? el('p', '', format('omittedFiles', { count: r.omitted_files })) : null,
      r.unexpected_files ? warning(w.unexpectedFiles) : null,
      r.damaged_blocks == null ? el('p', '', w.unknownBlocks) : fact(w.emergencyBlocks, r.damaged_blocks),
      r.deficit == null ? null : fact(w.coveragePrimary, r.deficit),
      r.external_index ? el('p', '', w.externalIndex) : null,
      raw(w.technical, r),
      ...(!r.altered ? [
        s.vault ? el('p','vaultReadOnly',w.vaultReadOnly) : el('p', '', w.emergencyDonors),
        ...s.donors.map((entry, index) => {
          const path = s.vault ? entry.path : entry
          const label = format(entry.role === 'backup' ? 'backupNumber' : 'donorNumber', { number: index + 1 })
          const remove = button(w.remove, async () => {
            if (await request('emergencyRemove', { index: String(index) }, null)) {
              s.coverage = s.trial = null
              s.donors.splice(index, 1)
              options()
            }
          }, 'link removeSealed')
          remove.setAttribute('aria-label', w.remove + ' ' + label)
          return el('div', '', fact(label, path), remove)
        }),
        actions(s.vault && s.donors.length < 32 ? pick('backup', w.addBackup, 'addBackup') : null,
          s.donors.length < 32 ? pick('donor', s.vault ? w.addSealedCopy : w.addSealed, 'addSealed') : null,
          s.donors.length ? inspect : null),
        s.coverage ? donorCoverageView(s.coverage) : s.donors.length ? el('p','muted',s.vault ? w.vaultCoverage : w.coverageCheck) : null,
        ...(s.donors.length || r.deficit !== null ? [
          el('p','',w.recoveryTestHelp), actions(test), s.trial ? recoveryTestView(s.trial) : null
        ] : []),
        ...(!s.vault ? [el('p', '', w.emergencyOutput), actions(pick('folder', w.pickOutput, 'pickOutput')),
        s.folder ? fact(w.destination, s.folder + '/Recovered model') : null] : []),
      ] : []),
      actions(close(), button(w.startAgain, emergencyRestore), r.altered ? null : preview))
  }
  function review(p) {
    reviewing = true
    const apply = primary(w.applyEmergency, async () => {
      if (busy || !apply.isConnected) return
      reviewing = false
      const out = await request('approve', { hash: p.plan_hash, confirmation: p.destination }, w.copyWorking)
      if (!out) return
      if (out.operation_id !== p.plan_id || out.intact !== true) return problem('CHECK_INCOMPLETE')
      sheet(w.emergencyComplete, el('div', 'emergencyDone', success(w.intact)),
        fact(w.destination, p.destination), fact(w.identity, s.report.pin.model),
        rescueStats(out), el('p', '', w.emergencyKeep), raw(w.technical, out), actions(close()))
    })
    apply.classList.add('applyEmergency')
    sheet(w.previewEmergency, ...identity(),
      ...s.donors.map((path, i) => fact(format('donorNumber', { number: i + 1 }), path)),
      fact(w.destination, p.destination), fact(w.fileCount, p.files.length),
      fact(w.emergencySize, bytes(p.copy_bytes)), fact(w.peak, bytes(p.peak_bytes)),
      fact(w.available, bytes(p.free_bytes)), el('p', 'muted', w.reserve),
      warning(w.emergencyIntent), el('p', '', w.emergencyKeep), raw(w.technical, p),
      actions(button(w.cancel, async () => {
        if (busy) return
        reviewing = false
        if (await request('cancel', {}, null) !== undefined) options()
      }, 'cancelEmergency'), apply))
  }
  start()
}
