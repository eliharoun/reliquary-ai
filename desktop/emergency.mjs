// The host owns the picked folders. The renderer keeps their names for review only.
export function emergencyDigest(text) {
  const value = text.trim().toLowerCase()
  return /^[0-9a-f]{64}$/.test(value) ? value : null
}

export function emergencyMatches(p, s) {
  const i = p.input
  const r = s.report
  return r?.altered === false && r.identity_sha256 === s.expected &&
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
      if (role === 'donor') s.donors.push(path)
      else s[role] = path
      if (role === 'evidence') s.model = null
      if (s.report) options()
      else start()
    }, cls)
  }
  function start() {
    const inspect = primary(w.inspectSealed, async () => {
      s.expected = emergencyDigest(hash.value)
      if (!s.expected) {
        error.textContent = w.digestRequired
        hash.setAttribute('aria-invalid', 'true')
        hash.focus()
        return
      }
      const report = await request('inspectsealed', { expected: s.expected }, w.ready, (reply) =>
        startFailure(reply, start))
      if (!report) return
      if (report.identity_sha256 !== s.expected || !report.pin) return problem('PLAN_CHANGED')
      s.report = report
      options()
    })
    inspect.classList.add('inspectSealed')
    inspect.disabled = !s.model
    sheet(w.emergency, el('p', '', w.emergencyHelp),
      el('label', '', w.identityDigest, hash), error,
      actions(pick('evidence', w.pickEvidence, 'pickEvidence')),
      s.evidence ? fact(w.evidenceFolder, s.evidence) : null,
      s.evidence ? actions(pick('model', w.pickSealed, 'pickSealed')) : null,
      s.model ? fact(w.source, s.model) : null,
      actions(close(), inspect))
  }
  function startFailure(reply, retry) {
    const short = reply.deficit > 0 && Array.isArray(reply.deficit_windows)
    sheet(w.recoveryBlocked,
      warning(short ? format('deficitTotal', { count: reply.deficit }) : w[reply.error] || w.wrong),
      el('p', '', short ? w.deficitHelp : reply.error === 'NOT_ENOUGH_SPACE' ? w.spaceHint : w.emergencyRetry),
      ...(short ? reply.deficit_windows.slice(0, 32).map((row) =>
        fact(format('repairWindow', { number: row.window }), row.blocks)) : []),
      short && reply.deficit_windows.length > 32 ? raw(w.allDeficits, reply.deficit_windows) : null,
      reply.shortfall_bytes ? fact(w.shortfall, bytes(reply.shortfall_bytes)) : null,
      el('p', 'muted', safe(reply.error)), actions(close(), button(w.adjust, retry, 'adjustEmergency')))
  }
  function identity() {
    return [fact(w.identity, s.report.pin.model), fact(w.source, s.model),
      fact(w.evidenceFolder, s.evidence), fact(w.identityDigest, s.expected)]
  }
  function options() {
    const r = s.report
    const preview = primary(w.previewEmergency, async () => {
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
    sheet(w.report, r.altered ? warning(w.emergencyConflict) :
      r.intact ? success(w.checkedHere) : warning(w.emergencyDamage),
      ...identity(),
      ...r.seal_issues.map((file) => fact(w['seal_' + file.status], file.path)),
      ...r.affected_files.slice(0, 3).map((file) => fact(w['file_' + file.reason], file.path)),
      r.affected_files.length > 3 ? raw(format('otherFiles', { count: r.affected_files.length - 3 }),
        r.affected_files.slice(3)) : null,
      r.omitted_files ? el('p', '', format('omittedFiles', { count: r.omitted_files })) : null,
      r.unexpected_files ? warning(w.unexpectedFiles) : null,
      r.damaged_blocks == null ? el('p', '', w.unknownBlocks) : fact(w.emergencyBlocks, r.damaged_blocks),
      r.external_index ? el('p', '', w.externalIndex) : null,
      raw(w.technical, r),
      ...(!r.altered ? [
        el('p', '', w.emergencyDonors),
        ...s.donors.map((path, index) => {
          const label = format('donorNumber', { number: index + 1 })
          const remove = button(w.remove, async () => {
            if (await request('emergencyRemove', { index: String(index) }, null)) {
              s.donors.splice(index, 1)
              options()
            }
          }, 'link removeSealed')
          remove.setAttribute('aria-label', w.remove + ' ' + label)
          return el('div', '', fact(label, path), remove)
        }),
        s.donors.length < 32 ? actions(pick('donor', w.addSealed, 'addSealed')) : null,
        el('p', '', w.emergencyOutput), actions(pick('folder', w.pickOutput, 'pickOutput')),
        s.folder ? fact(w.destination, s.folder + '/Recovered model') : null,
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
