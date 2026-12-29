// Only opaque model IDs and options cross the web view boundary.
// The native host chooses the task file for each preview.
function comparisonID(value) {
  return typeof value === 'string' &&
    /^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(value)
}

export function comparisonJudges(models, selected) {
  const ids = new Set(selected.map(m => m.id))
  const content = new Set(selected.map(m => m.content_id))
  const seen = new Set()
  const candidates = []
  for (const m of models) {
    if (!comparisonID(m?.id) || seen.has(m.id) || typeof m.content_id !== 'string' ||
        !/^[0-9a-f]{64}$/.test(m.content_id)) return []
    seen.add(m.id)
    if (m.confirmed === true && !ids.has(m.id) && !content.has(m.content_id)) candidates.push(m)
  }
  return candidates
}

export function comparisonFields(ids, repeat, blind, key, version, judge) {
  if (ids.length < 2 || ids.length > 8 || new Set(ids).size !== ids.length ||
      !/^(?:[1-9]|10)$/.test(repeat) || !!key.trim() !== !!version.trim()) return null
  const fields = { models: JSON.stringify(ids), repeat, blind: String(blind) }
  if (key.trim()) Object.assign(fields, { key: key.trim(), version: version.trim() })
  if (judge !== undefined) {
    if (!fields.key || !comparisonID(judge) || ids.includes(judge) || !ids.every(comparisonID)) return null
    fields.judge = judge
  }
  return fields
}

export function comparisonInventoryMatches(plan, fields) {
  if (plan?.execution !== false || plan.runtime_verified !== false ||
    Object.keys(plan).some(k => !['execution','runtime_verified','inventory_match','review_id',
      'eligible_count','model_count','task_count','repeat','blind','generations','max_output_tokens'].includes(k)))
    return false
  if ('judge' in fields && (!comparisonID(fields.judge) || !fields.key || !fields.version)) return false
  if ('review_id' in plan && (plan.inventory_match !== true || !fields.key || !fields.version))
    return false
  return fields.key && fields.version ? typeof plan.inventory_match === 'boolean'
    : !fields.key && !fields.version && !('inventory_match' in plan)
}

// Only the native review can authorize a run or approve saving its report.
export function comparisonRunFields(plan, fields, drive) {
  if (!comparisonInventoryMatches(plan, fields) || !comparisonID(drive) || !comparisonID(plan.review_id) ||
    plan.review_id === drive || Object.keys(plan).length !== 11 ||
    typeof fields.key !== 'string' || !fields.key.trim() ||
    typeof fields.version !== 'string' || !fields.version.trim() ||
    typeof fields.models !== 'string' || typeof fields.repeat !== 'string' ||
    !/^(?:[1-9]|10)$/.test(fields.repeat) || plan.repeat !== Number(fields.repeat) ||
    typeof plan.blind !== 'boolean' || fields.blind !== String(plan.blind)) return null
  let models
  try { models = JSON.parse(fields.models) } catch { return null }
  if (!Array.isArray(models) || models.length < 2 || models.length > 8 ||
    !models.every(comparisonID) || new Set(models).size !== models.length ||
    models.includes(drive) || models.includes(plan.review_id) ||
    (fields.judge && [drive, plan.review_id, ...models].includes(fields.judge)) ||
    plan.model_count !== models.length || plan.eligible_count !== models.length ||
    !Number.isInteger(plan.task_count) || plan.task_count < 1 || plan.task_count > 100 ||
    plan.generations !== models.length * plan.repeat * plan.task_count ||
    plan.generations > 1000) return null
  const limit = plan.max_output_tokens / plan.generations
  if (!Number.isSafeInteger(plan.max_output_tokens) ||
    !Number.isInteger(limit) || limit < 1 || limit > 8192) return null
  return { drive, review: plan.review_id }
}

export function comparisonReceiptMatches(result) {
  return typeof result?.saved === 'boolean' && Object.keys(result).length === 1
}

function compareModels() {
  const drive = active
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
  const models = choices.map(c => c.m)
  const judge = el('select', 'rename compareJudge')
  const hint = el('p', 'muted compareJudgeHint')
  hint.id = 'compareJudgeHint'
  hint.role = 'status'
  judge.setAttribute('aria-describedby', hint.id)
  const key = el('input', 'rename runtimeKey')
  const version = el('input', 'rename runtimeVersion')
  for (const field of [key, version]) {
    field.autocomplete = 'off'
    field.spellcheck = false
    field.maxLength = 128
  }
  const trust = el('p', 'muted', w.compareTrust)
  const summary = el('summary', '', w.drillOptional)
  const options = el('details', 'runtimeOptions', summary,
    trust, el('label', '', w.runtimeKey, key),
    el('label', '', w.compareVersion, version))
  const error = el('p', 'error')
  error.role = 'alert'
  const preview = primary(w.comparePreview, start)
  preview.classList.add('comparePreview')
  const selected = () => choices.filter((c) => c.input.checked).map((c) => c.m)
  function judgeChanged() {
    summary.textContent = judge.value ? w.compareRuntimeRequired : w.drillOptional
    trust.textContent = judge.value ? w.compareJudgeTrust : w.compareTrust
    hint.textContent = judge.disabled ? w.compareJudgeEmpty : judge.value ? w.compareJudgeScope : w.compareJudgeHint
    if (judge.value) options.open = true
  }
  judge.onchange = judgeChanged
  function refreshJudge(chosen) {
    const previous = judge.value
    const candidates = comparisonJudges(models, chosen)
    const none = el('option', '', w.compareJudgeNone)
    none.value = ''
    judge.replaceChildren(none)
    for (const m of candidates) {
      const option = el('option', '', modelLabel(m))
      option.value = m.id
      option.selected = previous === m.id
      judge.append(option)
    }
    judge.disabled = !candidates.length
    judgeChanged()
    if (previous && !judge.value) hint.textContent = w.compareJudgeCleared
  }
  function update(event) {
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
    if (event?.target !== find) refreshJudge(chosen)
  }
  find.oninput = update
  function show() {
    sheet(w.compareTitle, fact(w.drive, driveInfo(active)), el('p', '', w.compareScope),
      choices.length > 8 ? find : null, list, count,
      el('label', '', w.compareRepeat, repeat), el('label', 'option', blind, w.compareBlind),
      nativeComparison ? el('label', '', w.compareJudge, judge) : null, nativeComparison ? hint : null, options,
      el('p', 'muted', w.comparePrivacy), error, actions(close(), preview))
  }
  async function start() {
    if (busy || !dialog.open || !preview.isConnected) return
    if (active !== drive) return problem('PLAN_CHANGED')
    const chosen = selected()
    if (judge.selectedIndex < 0 || judge.value && !comparisonJudges(models, chosen).some(m => m.id === judge.value))
      return problem('PLAN_CHANGED')
    const fields = comparisonFields(chosen.map((m) => m.id), repeat.value, blind.checked,
      key.value, version.value, judge.value || undefined)
    if (!fields) {
      if (!repeat.validity.valid || !/^(?:[1-9]|10)$/.test(repeat.value)) {
        error.textContent = w.compareRepeat
        repeat.focus()
      } else {
        options.open = true
        error.textContent = judge.value ? w.compareJudgeTrust : w.compareTrust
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
    const offer = comparisonRunFields(plan, fields, drive.id)
    if (active !== drive || !comparisonInventoryMatches(plan, fields) ||
      ('review_id' in plan && !offer)) {
      await request('cancel', {}, null)
      return problem('CHECK_INCOMPLETE')
    }
    reviewing = !!offer
    const adjust = button(w.adjust, async () => {
      if (busy || !dialog.open || !adjust.isConnected) return
      if (offer) {
        reviewing = false
        await request('cancel', {}, null)
      }
      show()
    })
    const run = offer ? primary(w.compareReview, async () => {
      if (busy || !reviewing || !dialog.open || !run.isConnected) return
      if (active !== drive || drive.id !== offer.drive) return problem('PLAN_CHANGED')
      reviewing = false
      const stop = interruptButton(true)
      stop.textContent = w.compareStop
      const status = el('div', 'progress', w.compareRunning, el('progress', ''))
      status.role = 'status'
      sheet(w.compareReview, status, actions(stop))
      const result = await request('comparerun', offer, null)
      if (!dialog.open || !status.isConnected) return
      if (active !== drive || drive.id !== offer.drive) return problem('PLAN_CHANGED')
      if (!comparisonReceiptMatches(result)) return problem('CHECK_INCOMPLETE')
      sheet(w.compareReview, result.saved ? success(w.compareSaved) : el('p', '', w.compareUnsaved),
        actions(close()))
    }) : null
    if (run) run.classList.add('compareRun')
    sheet(w.compareTitle, el('section', 'compareResult',
      el('p', '', offer ? w.compareReady : w.compareOnly),
      fact(w.compareEligible, format('compareRatio', { count: plan.eligible_count, total: plan.model_count })),
      fact(w.compareTasks, plan.task_count), fact(w.compareRounds, plan.repeat),
      fact(w.compareResponses, plan.generations), fact(w.compareTokens, plan.max_output_tokens),
      fact(w.compareOrder, plan.blind ? w.compareHidden : w.compareNamed),
      fields.judge ? el('p', 'muted', offer ? w.compareJudgeScope : w.compareJudgePreview) : null,
      offer || plan.inventory_match == null ? null : plan.inventory_match
        ? el('p', 'muted', w.compareInventoryOnly) : warning(w.drill_missing_runtime),
      plan.eligible_count < plan.model_count ? warning(w.compareReadiness) : null),
      actions(close(), adjust, run))
  }
  update()
  show()
}
