// The worker retains the inspected settings until the next request.
// The view sends a single choice and never reads config files.
export function validGatewayPort(text) {
  return typeof text === 'string' && /^[1-9][0-9]{0,4}$/.test(text) && Number(text) <= 65535
}

function reopenSettings() {
  sheet(w.profileSettings, warning(w.settingsStale),
    actions(close(), button(w.refresh, profileSettings, 'refreshSettings')))
}

async function profileSettings() {
  const prefs = await request('preferences')
  if (!prefs) return
  reviewing = true
  const port = el('input', 'rename gatewayPort')
  port.type = 'text'
  port.inputMode = 'numeric'
  port.autocomplete = 'off'
  port.spellcheck = false
  port.value = String(prefs.port)
  const error = el('p', 'error')
  error.role = 'alert'
  const reviewPort = () => {
    if (!validGatewayPort(port.value) || port.value === String(prefs.port)) {
      error.textContent = port.value === String(prefs.port) ? w.portSame : w.portInvalid
      port.focus()
      return
    }
    return change('gatewayport', port.value)
  }
  port.oninput = () => { error.textContent = '' }
  port.onkeydown = (event) => {
    if (event.key === 'Enter' && !event.isComposing) reviewPort()
  }
  const historyAction = prefs.history ? w.historyOff : w.historyOn
  const state = (value, custom) => custom ? value : format('settingDefault', { value })
  const historyState = (enabled, custom) => state(enabled ? w.historyEnabled : w.historyDisabled, custom)
  const currentHistory = historyState(prefs.history, prefs.history_custom)
  const currentPort = state(prefs.port, prefs.port_custom)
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
      el('label', '', w.portNumber, port), error,
      el('div', 'driveChoices',
        button(w.portReview, reviewPort, 'portReview'),
        prefs.port_custom ? button(format('portReset', { port: prefs.default_port }),
          () => change('gatewayport', 'default'), 'portDefault') : null)),
    actions(close()))

  async function change(op, choice) {
    if (busy || !port.isConnected) return
    reviewing = false
    const p = await request(op, { choice }, w.pending, reopenSettings)
    if (!p) return
    reviewing = true
    const history = op === 'chathistory'
    const reset = choice === 'default'
    const enable = history && choice === 'on'
    const next = history ? historyState(enable, !reset) : state(reset ? prefs.default_port : choice, !reset)
    const setting = history ? w.chatHistory : w.gatewayPort
    const consent = el('input', 'historyConsent')
    consent.type = 'checkbox'
    const confirm = primary(w.applySetting, async () => {
      if (busy || !confirm.isConnected || (enable && !consent.checked)) return
      reviewing = false
      const result = await request('approve', {
        hash: p.plan_hash, ...(enable ? { confirmation: p.plan_id } : {}),
      }, w.working, reopenSettings)
      if (!result) return
      sheet(w.managementDone, success(w.settingSaved), fact(setting, next),
        fact(w.receipt, result.operation_id), actions(button(w.done, dismiss)))
      afterReceipt = () => reload(active.id, 'drives')
    })
    confirm.classList.add('settingConfirm')
    confirm.disabled = enable
    consent.onchange = () => { confirm.disabled = !consent.checked || Date.now() >= p.expires_at * 1000 }
    sheet(setting,
      el('p', 'muted', w.settingsScope),
      fact(w.settingBefore, history ? currentHistory : currentPort),
      fact(w.settingAfter, next),
      fact(w.destination, p.destination),
      enable ? warning(w.historyRisk) : el('p', '', history ? w.historyKeep : w.portScope),
      fact(w.expiry, new Date(p.expires_at * 1000).toLocaleString('en-GB')),
      enable ? el('label', 'option', consent, w.historyConsent) : null,
      actions(button(w.cancel, dismiss), confirm))
    expireReview(confirm, p.expires_at)
  }
}
