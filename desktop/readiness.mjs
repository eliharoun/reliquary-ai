// Offline inspections. Only the worker reads model headers and system memory.
function memoryReview(model) {
  const machine = el('input', 'rename machine')
  machine.placeholder = w.thisMac
  machine.maxLength = 128
  machine.autocomplete = 'off'
  machine.spellcheck = false
  const tokens = el('input', 'rename tokens')
  tokens.type = 'number'
  tokens.min = '1'
  tokens.step = '1'
  tokens.placeholder = w.autoContext
  const issue = el('p', 'error')
  issue.role = 'alert'
  const show = () => sheet(
    w.memoryFit,
    model ? modelInfo(model) : fact(w.drive, driveInfo(active)),
    el('p', '', w.fitScope),
    el('label', '', w.machine, machine),
    el('p', 'muted', w.machineExamples),
    el('label', '', w.fitContext, tokens),
    issue,
    actions(close(), primary(w.estimateFit, estimate)),
  )
  async function estimate() {
    if (!tokens.validity.valid || (tokens.value && !Number.isSafeInteger(tokens.valueAsNumber))) {
      issue.textContent = w.invalidTokens
      tokens.focus()
      return
    }
    issue.textContent = ''
    const fields = {}
    if (model) fields.model = model.id
    if (machine.value.trim()) fields.on = machine.value.trim()
    if (tokens.value) fields.context = String(tokens.valueAsNumber)
    const report = await request('fit', fields, w.estimateFit, (limit) => {
      issue.textContent = limit ? format('contextOver', limit) : w.invalidMachine
      show()
      if (limit) tokens.focus()
      else machine.focus()
    })
    if (!report) return
    const h = report.hardware
    const names = new Map(collection.models.map((m) => [m.id, m.name]))
    sheet(
      w.memoryFit,
      fact(w.machine, fields.on || w.thisMac),
      fact(h.unified ? w.unifiedMemory : w.systemMemory, bytes(h.total_bytes)),
      h.available_bytes == null ? null : fact(w.availableMemory, bytes(h.available_bytes)),
      h.graphics_bytes ? fact(w.graphicsMemory, bytes(h.graphics_bytes)) : null,
      el('p', 'muted', w.estimateOnly),
      ...report.estimates.map((row) => fitResult(row, names)),
      raw(w.technical, report),
      actions(close(), button(w.adjust, show)),
    )
  }
  show()
}

function fitResult(row, names) {
  const section = el(
    'section', 'workItem fitRow',
    el('h3', '', safe(names.get(row.model_id) || row.name)),
    fact(w.identity, row.model_id),
    row.variant ? fact(w.variant, row.variant) : null,
    fact(w.chatInput, w['input_' + row.chat_input] || w.unknown),
  )
  const e = row.estimate
  if (!e) {
    section.append(warning(row.context_exceeded ? format('contextOver', row.context_exceeded) : w.noEstimate))
    return section
  }
  section.append(
    e.rating === 'too_large' ? warning(w.fitTooLarge) : e.qualified ? warning(w.floorOnly)
      : el('strong', '', e.rating === 'graphics' ? w.fitGraphics : w.fitSystem),
    fact(w.memoryMinimum, bytes(e.minimum_bytes)),
    fact(w.fitContext, e.context),
    fact(w.kvCache, e.kv_bytes == null ? w.unknown : bytes(e.kv_bytes)),
    fact(w.usableSystem, bytes(e.usable_system_bytes)),
  )
  if (e.usable_graphics_bytes) section.append(fact(w.usableGraphics, bytes(e.usable_graphics_bytes)))
  if (e.shortfall_bytes) section.append(fact(w.memoryShortfall, bytes(e.shortfall_bytes)))
  if (e.shorter_context) section.append(fact(w.suggestTokens, e.shorter_context))
  const other = row.smaller_model
  if (other) section.append(fact(w.suggestModel, names.get(other.model_id) || other.name))
  return section
}

function drillReview() {
  const key = el('input', 'rename runtimeKey')
  const version = el('input', 'rename runtimeVersion')
  for (const field of [key, version]) {
    field.autocomplete = 'off'
    field.spellcheck = false
    field.maxLength = 128
  }
  const error = el('p', 'error')
  error.role = 'alert'
  const options = el(
    'details', 'runtimeOptions',
    el('summary', '', w.drillOptional),
    el('p', 'muted', w.drillTrust),
    el('label', '', w.runtimeKey, key),
    el('label', '', w.runtimeVersion, version),
    error,
  )
  function show() {
    sheet(w.drill, fact(w.drive, driveInfo(active)), el('p', '', w.drillScope),
      options, actions(close(), primary(w.drillStart, start)))
  }
  function invalid() {
    show()
    options.open = true
    error.textContent = w.runtimeInvalid
    key.focus()
  }
  async function start() {
    const fields = {}
    if (key.value.trim()) fields.key = key.value.trim()
    if (version.value.trim()) fields.version = version.value.trim()
    if (fields.version && !fields.key) return invalid()
    error.textContent = ''
    const report = await request('drill', fields, w.drillWorking, invalid)
    if (!report) return
    const names = new Map(collection.models.map((m) => [m.id, m.name]))
    const rows = report.outcomes.map((row) => {
      const status = w['drill_' + row.status] || w.unknown
      const failed = ['failed_verification', 'runtime_verification_failed', 'identity_unconfirmed'].includes(row.status)
      const item = el(
        'section', 'workItem drillRow',
        el('h3', '', safe(names.get(row.model_id) || row.model_id || w.unknown)),
        row.model_id ? fact(w.identity, row.model_id) : null,
        failed ? warning(status) : el('p', '', status),
        row.inputs ? fact(w.fitContext, row.inputs.context) : null,
        row.runtime ? fact(w.runtimeChecked, row.runtime.version) : null,
      )
      const read = row.drive_read
      if (read) {
        item.append(fact(w.drillSpeed, bytes(read.bytes_per_second)))
        if (read.below_threshold) {
          item.append(fact(w.localRequired, bytes(read.required_local_bytes)))
          if (read.local_shortfall_bytes) item.append(fact(w.shortfall, bytes(read.local_shortfall_bytes)))
        }
      }
      return item
    })
    sheet(w.drillResults, fact(w.drive, driveInfo(active)),
      warning(w.drillPending),
      fields.key ? null : el('p', 'muted', w.drillSkipped),
      fact(w.drillKit, w['kit_' + report.recovery_kit] || w.unknown),
      ...rows, raw(w.technical, report), actions(close(), button(w.adjust, show)))
  }
  show()
}
