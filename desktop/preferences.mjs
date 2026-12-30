// The worker retains the inspected settings until the next request.
// The view sends a single choice and never reads config files.
export function validGatewayPort(text) {
  return typeof text === 'string' && /^[1-9][0-9]{0,4}$/.test(text) && Number(text) <= 65535
}

export function validGatewayIdle(text) {
  return typeof text === 'string' && /^[1-9][0-9]{0,3}$/.test(text) && Number(text) <= 1440
}

export function idleReviewMatches(plan, drive, choice) {
  const reset = choice === 'default'
  return (reset || validGatewayIdle(choice)) && !!drive && plan?.vault_id === drive &&
    typeof plan.plan_id === 'string' && /^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(plan.plan_id) &&
    plan.plan_id !== drive && plan.version === 1 && plan.caller === 'desktop' && plan.destination === 'RELIQUARY_HOME/config.toml' &&
    plan.input?.action === 'gateway_idle' && Object.keys(plan.input).length === 2 &&
    plan.input.minutes === (reset ? null : Number(choice)) &&
    plan.effect === 'change' && plan.offline === true && plan.network === false &&
    plan.execution === false && plan.disclosure === false && plan.trust_change === false &&
    plan.permanent === false && plan.copy_bytes === 0 && plan.download_bytes === 0 &&
    Array.isArray(plan.files) && !plan.files.length && !Object.hasOwn(plan, 'inverse') &&
    typeof plan.plan_hash === 'string' && /^[a-f0-9]{64}$/.test(plan.plan_hash) &&
    Number.isSafeInteger(plan.created_at) && Number.isSafeInteger(plan.expires_at) &&
    plan.expires_at - plan.created_at === 1800 && plan.expires_at <= 8640000000000
}

function reopenSettings() {
  sheet(w.profileSettings, warning(w.settingsStale),
    actions(close(), button(w.refresh, profileSettings, 'refreshSettings')))
}

async function profileSettings() {
  const prefs = await request('preferences')
  if (!prefs) return
  reviewing = true
  const drive = active.id
  if (!Number.isInteger(prefs.idle_minutes) || !validGatewayIdle(String(prefs.idle_minutes)) ||
      prefs.default_idle_minutes !== 10 || typeof prefs.idle_custom !== 'boolean' ||
      (!prefs.idle_custom && prefs.idle_minutes !== prefs.default_idle_minutes)) {
    reviewing = false
    await request('cancel', {}, null)
    return reopenSettings()
  }
  function numericSetting(name, op, value, valid, same, invalid) {
    const field = el('input', 'rename ' + name)
    field.type = 'text'
    field.inputMode = 'numeric'
    field.autocomplete = 'off'
    field.spellcheck = false
    field.value = String(value)
    const error = el('p', 'error ' + (op === 'gatewayidle' ? 'idleError' : 'portError'))
    error.id = name + 'Error'
    error.role = 'alert'
    field.setAttribute('aria-describedby', error.id)
    const review = () => {
      if (!valid(field.value) || field.value === String(value)) {
        error.textContent = field.value === String(value) ? same : invalid
        field.setAttribute('aria-invalid', 'true')
        field.focus()
        return
      }
      return change(op, field.value)
    }
    field.oninput = () => {
      error.textContent = ''
      field.removeAttribute('aria-invalid')
    }
    field.onkeydown = event => {
      if (event.key === 'Enter' && !event.isComposing) review()
    }
    return { field, error, review }
  }
  const port = numericSetting('gatewayPort', 'gatewayport', prefs.port, validGatewayPort, w.portSame, w.portInvalid)
  const idle = numericSetting('gatewayIdle', 'gatewayidle', prefs.idle_minutes, validGatewayIdle, w.idleSame, w.idleInvalid)
  const historyAction = prefs.history ? w.historyOff : w.historyOn
  const state = (value, custom) => custom ? value : format('settingDefault', { value })
  const historyState = (enabled, custom) => state(enabled ? w.historyEnabled : w.historyDisabled, custom)
  const currentHistory = historyState(prefs.history, prefs.history_custom)
  const currentPort = state(prefs.port, prefs.port_custom)
  const idleState = (minutes, custom) => state(format('idleMinutes', { minutes }), custom)
  const currentIdle = idleState(prefs.idle_minutes, prefs.idle_custom)
  sheet(w.profileSettings,
    el('p', 'muted', w.settingsScope),
    el('section', 'workItem',
      fact(w.chatHistory, currentHistory),
      el('p', '', w.historyScope),
      el('div', 'driveChoices',
        button(historyAction, () => change('chathistory', prefs.history ? 'off' : 'on'), 'historyToggle'),
        prefs.history_custom ? button(w.historyReset, () => change('chathistory', 'default'), 'historyDefault') : null)),
    el('section', 'workItem',
      fact(w.gatewayPort, currentPort),
      el('p', '', w.portScope),
      el('label', '', w.portNumber, port.field), port.error,
      el('div', 'driveChoices',
        button(w.portReview, port.review, 'portReview'),
        prefs.port_custom ? button(format('portReset', { port: prefs.default_port }),
          () => change('gatewayport', 'default'), 'portDefault') : null)),
    el('section', 'workItem',
      fact(w.gatewayIdle, currentIdle),
      el('p', '', w.idleScope),
      el('label', '', w.idleNumber, idle.field), idle.error,
      el('div', 'driveChoices',
        button(w.idleReview, idle.review, 'idleReview'),
        prefs.idle_custom ? button(format('idleReset', { minutes: prefs.default_idle_minutes }),
          () => change('gatewayidle', 'default'), 'idleDefault') : null)),
    actions(close()))

  async function change(op, choice) {
    if (busy || !port.field.isConnected) return
    reviewing = false
    const p = await request(op, { choice }, w.pending, reopenSettings)
    if (!p) return
    reviewing = true
    const timeout = op === 'gatewayidle'
    if (timeout && (drive !== active?.id || !idleReviewMatches(p, drive, choice))) {
      reviewing = false
      await request('cancel', {}, null)
      return reopenSettings()
    }
    const history = op === 'chathistory'
    const reset = choice === 'default'
    const enable = history && choice === 'on'
    const next = history ? historyState(enable, !reset)
      : timeout ? idleState(reset ? prefs.default_idle_minutes : choice, !reset)
      : state(reset ? prefs.default_port : choice, !reset)
    const setting = history ? w.chatHistory : timeout ? w.gatewayIdle : w.gatewayPort
    const consent = el('input', 'historyConsent')
    consent.type = 'checkbox'
    const confirm = primary(w.applySetting, async () => {
      if (busy || !confirm.isConnected || (enable && !consent.checked)) return
      reviewing = false
      if (Date.now() >= p.expires_at * 1000 || drive !== active?.id) {
        await request('cancel', {}, null)
        return reopenSettings()
      }
      const result = await request('approve', {
        hash: p.plan_hash, ...(enable ? { confirmation: p.plan_id } : {}),
      }, w.working, reopenSettings)
      if (!result) return
      if (timeout && (result.operation_id !== p.plan_id || result.vault_id !== drive || result.model_id !== null))
        return problem('CHECK_INCOMPLETE')
      sheet(w.managementDone, success(w.settingSaved), fact(setting, next),
        fact(w.receipt, result.operation_id), actions(button(w.done, dismiss)))
      afterReceipt = () => reload(active.id, 'drives')
    })
    confirm.classList.add('settingConfirm')
    confirm.disabled = enable
    consent.onchange = () => { confirm.disabled = !consent.checked || Date.now() >= p.expires_at * 1000 }
    sheet(setting,
      el('p', 'muted', w.settingsScope),
      fact(w.settingBefore, history ? currentHistory : timeout ? currentIdle : currentPort),
      fact(w.settingAfter, next),
      fact(w.destination, p.destination),
      enable ? warning(w.historyRisk) : el('p', '', history ? w.historyKeep : timeout ? w.idleScope : w.portScope),
      fact(w.expiry, new Date(p.expires_at * 1000).toLocaleString('en-GB')),
      enable ? el('label', 'option', consent, w.historyConsent) : null,
      actions(button(w.cancel, dismiss), confirm))
    expireReview(confirm, p.expires_at)
  }
}
