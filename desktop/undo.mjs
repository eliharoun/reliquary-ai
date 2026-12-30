// Only the worker chooses the inverse. Never turn unknown actions into
// generic confirmations or allow a different model to supply the label.
export function undoKind(plan, vault) {
  if (!vault || plan?.vault_id !== vault || !plan.inverse) return null
  const { kind, previous, model } = plan.inverse
  if (plan.trust_change !== (kind === 'chat_history' && previous === true)) return null
  switch (kind) {
    case 'gateway_idle': {
      const { current } = plan.inverse
      const valid = minutes => minutes === null || (Number.isInteger(minutes) && minutes >= 1 && minutes <= 1440)
      return plan.model === null && plan.default_idle_minutes === 10 && previous !== current &&
        valid(previous) && valid(current) ? kind : null
    }
    case 'chat_history':
    case 'gateway_port':
    case 'default_vault':
      return plan.model === null ? kind : null
    case 'added':
    case 'priority':
    case 'copy_goal':
      return model && model === plan.model?.id ? kind : null
    case 'restore':
      return plan.model?.id ? kind : null
    default:
      return null
  }
}

async function reviewUndo() {
  const drive = active
  const p = await request('undo', {}, w.pending)
  if (!p) return
  const kind = undoKind(p, drive.id)
  if (!kind) {
    await request('cancel', {}, null)
    return problem('PLAN_CHANGED')
  }
  reviewing = true
  const toggle = (v) => v ? w.historyEnabled : w.historyDisabled
  const priority = (v) => v ? w.undoHigh : w.undoNormal
  const vault = (id) => {
    const d = drives.find((row) => row.id === id)
    return d ? label(d) + ' · ' + id : id
  }
  const detail = {
    added: [w.undoAdded, w.moveModelHint],
    restore: [w.undoRestore, w.restoreHint],
    priority: [w.undoPriority, w.settingHint, priority],
    copy_goal: [w.undoGoal, w.settingHint, (v) => v],
    default_vault: [w.undoDefault, w.defaultReview, vault],
    gateway_idle: [w.undoIdle, w.idleScope, (minutes) => format('idleMinutes', { minutes })],
    gateway_port: [w.undoPort, w.portScope, (v) => v],
    chat_history: [w.undoHistory, p.trust_change ? w.historyRisk : w.historyKeep, toggle],
  }[kind]
  const [title, hint, describe] = detail
  function value(v) {
    if (v != null) return describe(v)
    if (kind === 'default_vault') return w.undoNoDefault
    if (kind === 'gateway_idle') return format('settingDefault', { value: describe(p.default_idle_minutes) })
    if (kind === 'gateway_port') return format('settingDefault', { value: p.default_port })
    if (kind === 'chat_history' || kind === 'priority')
      return format('settingDefault', { value: describe(false) })
    return w.undoDefaultValue
  }
  const consent = el('input', 'historyConsent')
  consent.type = 'checkbox'
  const confirm = primary(w.undoConfirm, async () => {
    if (busy || !confirm.isConnected || (p.trust_change && !consent.checked)) return
    reviewing = false
    const result = await request('approve', {
      hash: p.plan_hash, ...(p.trust_change ? { confirmation: p.plan_id } : {}),
    })
    if (!result) return
    sheet(w.managementDone, success(w.undoDone), el('p', '', title),
      p.model ? fact(w.identity, p.model.id) : null,
      fact(w.receipt, result.operation_id), actions(button(w.done, dismiss)))
    afterReceipt = () => reload(drive.id, 'drives')
  })
  confirm.classList.add('undoConfirm')
  confirm.disabled = p.trust_change
  consent.onchange = () => { confirm.disabled = !consent.checked || Date.now() >= p.expires_at * 1000 }
  sheet(w.undoChange, el('section', 'undoReview',
    el('h3', '', title), fact(w.drive, driveInfo(drive)),
    p.model ? el('div', '', fact(w.name, p.model.name), fact(w.identity, p.model.id),
      fact(w.size, bytes(p.model.total_bytes))) : null,
    describe ? fact(w.settingBefore, value(p.inverse.current)) : null,
    describe ? fact(w.settingAfter, value(p.inverse.previous)) : null,
    kind === 'added' || p.trust_change ? warning(hint) : el('p', '', hint),
    fact(w.expiry, new Date(p.expires_at * 1000).toLocaleString('en-GB'))),
    p.trust_change ? el('label', 'option', consent, w.historyConsent) : null,
    actions(button(w.cancel, dismiss), confirm))
  expireReview(confirm, p.expires_at)
}
