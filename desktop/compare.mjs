// Only opaque model IDs and options cross the web view boundary.
// The native host chooses the task file for each preview.
export function comparisonFields(ids, repeat, blind, key, version) {
  if (ids.length < 2 || ids.length > 8 || new Set(ids).size !== ids.length ||
      !/^(?:[1-9]|10)$/.test(repeat) || !!key.trim() !== !!version.trim()) return null
  const fields = { models: JSON.stringify(ids), repeat, blind: String(blind) }
  if (key.trim()) Object.assign(fields, { key: key.trim(), version: version.trim() })
  return fields
}

export function comparisonInventoryMatches(plan, fields) {
  if (plan?.execution !== false || plan.runtime_verified !== false ||
    'qualification' in plan || 'runtime' in plan) return false
  return fields.key && fields.version ? typeof plan.inventory_match === 'boolean'
    : !fields.key && !fields.version && !('inventory_match' in plan)
}

function compareModels() {
  const find = el('input', 'rename')
  find.type = 'search'
  find.placeholder = w.compareFind
  find.setAttribute('aria-label', w.compareFind)
  const list = el('div', 'compareList')
  const count = el('p', 'muted')
  count.role = 'status'
  const choices = search(rows, '', 'name').flatMap((row) => row.copies.map((m) => {
    const input = el('input', 'compareChoice')
    input.type = 'checkbox'
    input.onchange = update
    const label = el('label', 'option', input, el('span', '', modelLabel(m)))
    list.append(label)
    return { input, label, m }
  }))
  const repeat = el('input', 'rename compareRepeat')
  repeat.type = 'number'
  repeat.min = repeat.value = '1'
  repeat.max = '10'
  repeat.required = true
  const blind = el('input', 'compareBlind')
  blind.type = 'checkbox'
  const key = el('input', 'rename runtimeKey')
  const version = el('input', 'rename runtimeVersion')
  for (const field of [key, version]) {
    field.autocomplete = 'off'
    field.spellcheck = false
    field.maxLength = 128
  }
  const options = el('details', 'runtimeOptions', el('summary', '', w.drillOptional),
    el('p', 'muted', w.compareTrust), el('label', '', w.runtimeKey, key),
    el('label', '', w.compareVersion, version))
  const error = el('p', 'error')
  error.role = 'alert'
  const preview = primary(w.comparePreview, start)
  preview.classList.add('comparePreview')
  const selected = () => choices.filter((c) => c.input.checked).map((c) => c.m)
  function update() {
    const chosen = selected()
    const contents = new Set(chosen.map((m) => m.content_id))
    const terms = find.value.trim().toLowerCase().split(/\s+/u)
    for (const { input, label, m } of choices) {
      input.disabled = !input.checked && (chosen.length >= 8 || contents.has(m.content_id))
      const text = [safe(m.name), m.id, m.content_id].join(' ').toLowerCase()
      label.hidden = !input.checked && !terms.every((term) => text.includes(term))
    }
    count.textContent = format('compareCount', { count: chosen.length })
    preview.disabled = chosen.length < 2
  }
  find.oninput = update
  function show() {
    sheet(w.compareTitle, fact(w.drive, driveInfo(active)), el('p', '', w.compareScope),
      choices.length > 8 ? find : null, list, count,
      el('label', '', w.compareRepeat, repeat), el('label', 'option', blind, w.compareBlind),
      options, el('p', 'muted', w.comparePrivacy), error, actions(close(), preview))
  }
  async function start() {
    const fields = comparisonFields(selected().map((m) => m.id), repeat.value, blind.checked,
      key.value, version.value)
    if (!fields) {
      if (!repeat.validity.valid || !/^(?:[1-9]|10)$/.test(repeat.value)) {
        error.textContent = w.compareRepeat
        repeat.focus()
      } else {
        options.open = true
        error.textContent = w.compareTrust
        if (key.value.trim()) version.focus()
        else key.focus()
      }
      return
    }
    error.textContent = ''
    const plan = await request('compare', fields, w.compareWorking, (code) => {
      const checkKey = fields.key && code === 'IDENTITY_UNCONFIRMED'
      error.textContent = checkKey ? w.compareKeyInvalid : w.compareInvalid
      show()
      if (checkKey) {
        options.open = true
        key.focus()
      } else {
        error.tabIndex = -1
        error.focus()
      }
    })
    if (plan === false) return show()
    if (!plan) return
    if (!comparisonInventoryMatches(plan, fields)) return problem('CHECK_INCOMPLETE')
    sheet(w.compareTitle, el('section', 'compareResult',
      el('p', '', w.compareOnly),
      fact(w.compareEligible, format('compareRatio', { count: plan.eligible_count, total: plan.model_count })),
      fact(w.compareTasks, plan.task_count), fact(w.compareRounds, plan.repeat),
      fact(w.compareResponses, plan.generations), fact(w.compareTokens, plan.max_output_tokens),
      fact(w.compareOrder, plan.blind ? w.compareHidden : w.compareNamed),
      plan.inventory_match == null ? null : plan.inventory_match
        ? el('p', 'muted', w.compareInventoryOnly) : warning(w.drill_missing_runtime),
      plan.eligible_count < plan.model_count ? warning(w.compareReadiness) : null),
      actions(close(), button(w.adjust, show)))
  }
  update()
  show()
}
