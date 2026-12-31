// Offline inspections. Only the worker reads model headers and system memory.
export function shorterChatContext(report, row, fields, model) {
  const positive = n => Number.isSafeInteger(n) && n > 0
  if (report?.hypothetical !== false || report.measured !== false || 'supplied_device' in report ||
      fields?.on !== undefined || !shrinkID(fields?.model) || model?.id !== fields.model ||
      model.confirmed !== true || row?.model_id !== model.id || row.chat_input !== 'declared' ||
      !positive(row.weight_files) || 'context_exceeded' in row || !Array.isArray(report.estimates) ||
      !report.estimates.includes(row) || report.estimates.some(other => other?.model_id !== model.id) ||
      report.estimates.filter(other => other.chat_input === 'declared').length !== 1) return null
  const e = row.estimate
  if (e?.rating !== 'too_large' || e.qualified !== false || !positive(e.kv_bytes) ||
      !positive(e.shortfall_bytes) || !positive(e.context) || e.context > 4294967295 ||
      (fields.context !== undefined && String(e.context) !== fields.context) ||
      !positive(e.shorter_context) || e.shorter_context >= e.context) return null
  return e.shorter_context
}

function memoryReview(model, shrink = false, hint = {}) {
  const drive = active
  const held = collection
  const title = shrink ? w.shrinkCheck : w.memoryFit
  const submit = shrink ? w.checkBudget : w.estimateFit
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
  if (hint.context !== undefined) tokens.value = String(hint.context)
  const issue = el('p', 'error')
  issue.role = 'alert'
  const show = () => sheet(
    title,
    model ? modelInfo(model) : fact(w.drive, driveInfo(active)),
    el('p', '', shrink ? w.shrinkScope : w.fitScope),
    el('label', '', w.machine, machine),
    el('p', 'muted', w.machineExamples),
    el('label', '', w.fitContext, tokens),
    issue,
    actions(close(), primary(submit, estimate)),
  )
  async function estimate() {
    if (active !== drive || collection !== held) return problem('PLAN_CHANGED')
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
    const report = await request(shrink ? 'shrink' : 'fit', fields, shrink ? w.ready : submit, (limit) => {
      issue.textContent = limit ? format('contextOver', limit) : w.invalidMachine
      show()
      if (limit) tokens.focus()
      else machine.focus()
    })
    if (!report) return
    if (active !== drive || collection !== held) return problem('PLAN_CHANGED')
    if (shrink) return shrinkResult(model, report, fields, show)
    const h = report.hardware
    const names = new Map(collection.models.map((m) => [m.id, m.name]))
    sheet(
      w.memoryFit,
      fact(w.machine, fields.on || w.thisMac),
      fact(h.unified ? w.unifiedMemory : w.systemMemory, bytes(h.total_bytes)),
      h.available_bytes == null ? null : fact(w.availableMemory, bytes(h.available_bytes)),
      h.graphics_bytes ? fact(w.graphicsMemory, bytes(h.graphics_bytes)) : null,
      el('p', 'muted', w.estimateOnly),
      ...report.estimates.map(row => {
        const section = fitResult(row, names)
        const context = shorterChatContext(report,row,fields,model)
        if (!context) return section
        const check = button(w.checkShorterContext, () => {
          if (busy || reviewing || currentChat || !dialog.open || !check.isConnected) return
          const copy = savedModel(rows,model.id)
          if (active !== drive || collection !== held || held.id !== drive.id ||
              !fitCopyMatches(drive,model,active,copy)) return problem('PLAN_CHANGED')
          runCheckForm(copy,context,undefined,hint.provider)
        },'checkShorterContext','arrow')
        section.append(el('p','muted',w.shorterContextHint),actions(check))
        return section
      }),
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

// WebKit may reorder object keys. Require every result and its array position
// to match the original drill, including the technical evidence.
function sameDrillData(a, b, depth = 0) {
  if (depth > 16) return false
  if (a === b) return true
  if (!a || !b || typeof a !== 'object' || typeof b !== 'object' ||
      Array.isArray(a) !== Array.isArray(b)) return false
  const keys = Object.keys(a)
  return keys.length === Object.keys(b).length &&
    keys.every(k => Object.hasOwn(b,k) && sameDrillData(a[k],b[k],depth+1))
}

// An export can contain the exact inspection or the exact measured report.
// Never let a historical result stand in for a measurement from this drill.
function drillReportScope(report) {
  const only = (value, names) => value && typeof value === 'object' && !Array.isArray(value) &&
    Object.keys(value).every(k => names.includes(k))
  const channels = ['tcp4','tcp6','udp4','udp6','inherited','dns','resolver_socket','unrelated_ipc']
  const evidence = report?.isolation
  if (!only(report,['offline','recovery_kit','isolation_verified','capability_passes','protection','isolation','outcomes']) ||
      report.offline !== true || !Array.isArray(report.outcomes) ||
      !only(evidence,['method','application_offline','private_ipc',...channels]) ||
      evidence.application_offline !== true) return false
  let passed = 0
  const measured = new Set()
  for (const row of report.outcomes) {
    if (!only(row,['execution','history','model_id','status','inputs','drive_read','runtime','measurement']) ||
        row.history !== false || (row.model_id !== '' && !shrinkID(row.model_id))) return false
    if (!['chat_passed','chat_failed'].includes(row.status)) {
      if (row.execution !== false || 'measurement' in row) return false
      continue
    }
    const m = row.measurement
    if (row.execution !== true || !row.model_id || measured.has(row.model_id) ||
        row.runtime?.qualification !== 'matched' || row.runtime.target !== 'macos-arm64-metal' ||
        row.runtime.cache_verified !== true || row.runtime.local_space_sufficient !== true ||
        !shrinkHash(row.inputs?.inputs_sha256) || !shrinkHash(row.runtime.manifest_sha256) ||
        !only(m,['visible_tokens','measured_millitokens_per_second']) ||
        !Number.isSafeInteger(m.visible_tokens) || m.visible_tokens < 8 || m.visible_tokens > 64 ||
        !Number.isSafeInteger(m.measured_millitokens_per_second) || m.measured_millitokens_per_second < 1) return false
    measured.add(row.model_id)
    if (row.status === 'chat_passed') passed++
  }
  if (report.capability_passes !== passed || report.isolation_verified !== (measured.size > 0)) return false
  return measured.size ? report.protection === 'enforced' && evidence.method === 'mac_sandbox' &&
    evidence.private_ipc === true && channels.every(k => evidence[k] === 'blocked')
    : report.protection === 'missing' && evidence.method === 'none'
}

export function drillExportMatches(p, drive, report, external) {
  const validPath = path => typeof path === 'string' && path.startsWith('/') &&
    !/[\u0000-\u001f\u007f-\u009f\u061c\u200b-\u200f\u2028-\u202e\u2066-\u2069]/u.test(path) &&
    (path === '/' || path.slice(1).split('/').every(s => s && s !== '.' && s !== '..'))
  if (!shrinkID(drive?.id) || !validPath(drive.path) || p?.vault_id !== drive.id ||
      !shrinkID(p.id) || p.id === drive.id || !shrinkHash(p.hash) || p.folder !== 'drill-' + p.id ||
      !Number.isSafeInteger(p.bytes) || p.bytes <= 0 || p.bytes > 32 * 1024 * 1024 || typeof external !== 'boolean' ||
      p.external !== external || Object.keys(p).length !== (external ? 8 : 7) ||
      (external && (!validPath(p.destination) || p.destination === drive.path ||
        p.destination.startsWith(drive.path + '/')))) return false
  return drillReportScope(report) && sameDrillData(report,p.report)
}

export function drillSavedMatches(receipt, p) {
  return shrinkID(p?.id) && p.folder === 'drill-' + p.id && receipt?.saved === true &&
    receipt.folder === p.folder && Object.keys(receipt).length === 2
}

async function exportDrill(drive, held, report, external, restore) {
  const current = () => active === drive && collection === held && drive.id === held.id
  if (busy || reviewing || !dialog.open) return
  if (!current()) return problem('PLAN_CHANGED')
  const p = await request('drillexport', external ? {external:'true'} : {}, w.pending)
  if (p === false && external) return current() ? restore() : problem('PLAN_CHANGED')
  if (p === undefined) return
  const matches = () => current() && drillExportMatches(p,drive,report,external)
  async function reject() {
    reviewing = false
    await request('cancel', {}, null)
    problem('PLAN_CHANGED')
  }
  if (!matches()) return reject()
  reviewing = true
  const measured = report.isolation_verified
  const base = external ? p.destination : drive.path
  const destination = (base === '/' ? '' : base) + '/' + p.folder
  const cancel = button(w.cancel, dismiss, 'cancelDrillSave')
  const approve = primary(w.drillSaveApprove, async () => {
    if (!reviewing || busy || approve.disabled || !approve.isConnected) return
    if (!matches()) return reject()
    reviewing = false
    approve.disabled = true
    const receipt = await request('drillsave', {hash:p.hash})
    if (receipt === undefined) return
    if (!current() || !drillSavedMatches(receipt,p)) return problem('CHECK_INCOMPLETE')
    const revisit = button(w.drillRevisit, () => {
      if (busy || !dialog.open || !revisit.isConnected) return
      if (!current()) return problem('PLAN_CHANGED')
      restore(true)
    }, 'drillRevisit')
    sheet(measured ? w.drillChatResults : w.drillResults,
      el('section', 'drillSaved', success(measured ? w.drillChatSaved : w.drillSaved), fact(w.destination, destination),
        el('p', 'muted', w.drillContents)),
      actions(button(w.done,dismiss), revisit))
  })
  approve.classList.add('approveDrillSave')
  sheet(w.drillSaveReview,
    el('section', 'drillExportReview',
      fact(w.drive, driveInfo(drive)), fact(w.destination, destination),
      el('p', '', w.drillContents), fact(w.bytes, format('sizeBytes',{count:p.bytes})),
      warning(w.drillDisclosure), el('p', 'muted', measured ? w.drillChatExport : w.drillPending),
      raw(w.technical, report)),
    actions(cancel,approve))
  cancel.focus({preventScroll:true})
}

// Failed scans can have no ID. Never infer their source from position, a
// display name, or a sibling with the same content.
export function drillFollowups(outcomes, models) {
  const links = new Map()
  if (!Array.isArray(outcomes) || !Array.isArray(models)) return links
  const byID = new Map()
  for (const model of models) {
    if (shrinkID(model?.id)) byID.set(model.id, byID.has(model.id) ? null : model)
  }
  const seen = new Set()
  for (const row of outcomes) {
    const id = row?.model_id, model = byID.get(id)
    if (!model) continue
    if (seen.has(id)) {
      links.delete(id)
      continue
    }
    seen.add(id)
    if (row.execution !== false || row.history !== false || !shrinkHash(model.content_id) ||
      typeof model.location !== 'string' || !model.location || typeof model.confirmed !== 'boolean') continue
    if (row.status === 'identity_unconfirmed' ? model.confirmed :
      row.status !== 'failed_verification' && !model.confirmed) continue
    let action
    switch (row.status) {
      case 'identity_unconfirmed': action = 'adoptRecords'; break
      case 'too_large': case 'unsupported': action = 'memoryFit'; break
      case 'missing_runtime': case 'runtime_checks_pending': action = 'runCheck'; break
      case 'runtime_verification_failed': action = 'runtimeInventory'; break
      case 'failed_verification': case 'archive_only': case 'incomplete': action = 'openSaved'; break
      default: continue
    }
    links.set(id, {action, model})
  }
  return links
}

function drillFollowupButton(drive, held, {action, model}) {
  const open = button(w[action], () => {
    if (busy || reviewing || !dialog.open || !open.isConnected) return
    if (active !== drive || collection !== held) return problem('PLAN_CHANGED')
    return reload(drive.id, 'models', model.id, model.content_id, copy => {
      if (active.path !== drive.path || copy.location !== model.location ||
        copy.confirmed !== model.confirmed) return problem('PLAN_CHANGED')
      switch (action) {
        case 'adoptRecords': return adoptRecords(copy)
        case 'memoryFit': return memoryReview(copy)
        case 'runCheck': return runCheckForm(copy)
        case 'runtimeInventory': return runtimeInventory(active)
        case 'openSaved': return details(copy)
      }
    })
  }, 'link drillNext', 'arrow')
  return open
}

function drillReview() {
  const drive = active
  const held = collection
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
    if (!drive || active !== drive || collection !== held || held?.id !== drive.id)
      return problem('PLAN_CHANGED')
    const fields = {}
    if (key.value.trim()) fields.key = key.value.trim()
    if (version.value.trim()) fields.version = version.value.trim()
    if (fields.version && !fields.key) return invalid()
    error.textContent = ''
    const report = await request('drill', fields, w.drillWorking, invalid)
    if (!report) return
    if (drive !== active || held !== collection || !drillRuntimeMatches(report, fields))
      return problem('CHECK_INCOMPLETE')
    present(report, fields, false)
  }
  function present(report, fields, tested) {
    const selection = tested ? null : drillChatFields(report, fields, held)
    const review = selection && button(w.drillChatReview, async () => {
      if (busy || reviewing || !dialog.open || !review.isConnected) return
      if (drive !== active || held !== collection || selection.drive !== drive.id)
        return problem('PLAN_CHANGED')
      const stop = interruptButton(true)
      stop.textContent = w.drillChatStop
      const status = el('div', 'progress', w.drillChatWorking, el('progress', ''))
      status.role = 'status'
      sheet(w.drillChatTitle, fact(w.drive, driveInfo(drive)), status, actions(stop))
      const reply = await request('drillchat', selection, null)
      if (drive !== active || held !== collection || !drillChatMatches(reply, selection, report)) {
        if (reply !== undefined) problem('CHECK_INCOMPLETE')
        const note = warning(w.drillChatUncertain)
        dialog.querySelector('.actions')?.before(note)
        return
      }
      present(reply.report,fields,true)
    }, 'reviewDrillChat', 'arrow')
    const links = drillFollowups(report.outcomes, held.models)
    const names = new Map(held.models.map(m => [m.id,m.name]))
    const rows = report.outcomes.map((row) => {
      const link = links.get(row.model_id)
      const status = w['drill_' + row.status] || w.unknown
      const failed = ['failed_verification', 'runtime_verification_failed', 'identity_unconfirmed','chat_failed'].includes(row.status)
      const item = el(
        'section', 'workItem drillRow',
        el('h3', '', safe(link?.model.name || (row.execution && names.get(row.model_id)) || row.model_id || w.unknown)),
        row.model_id ? fact(w.identity, row.model_id) : null,
        failed ? warning(status) : el('p', '', status),
        row.execution ? fact(w.runVisible, row.measurement.visible_tokens) : null,
        row.execution ? fact(w.runRate, row.measurement.measured_millitokens_per_second / 1000) : null,
        row.inputs ? fact(w.fitContext, row.inputs.context) : null,
        row.runtime ? fact(w.runtimeChecked, row.runtime.version) : null,
        row.runtime ? qualificationView(row.runtime) : null,
      )
      const read = row.drive_read
      if (read) {
        item.append(fact(w.drillSpeed, bytes(read.bytes_per_second)))
        if (read.below_threshold) {
          item.append(fact(w.localRequired, bytes(read.required_local_bytes)))
          if (read.local_shortfall_bytes) item.append(fact(w.shortfall, bytes(read.local_shortfall_bytes)))
        }
      }
      if (link) item.append(drillFollowupButton(drive, held, link))
      return item
    })
    // Returning from the receipt reuses the displayed snapshot only. The
    // worker has consumed the export review and cannot save it a second time.
    const results = (saved = false) => sheet(tested ? w.drillChatResults : w.drillResults, fact(w.drive, driveInfo(drive)),
      tested ? el('section', 'workItem drillChatResults',
        report.isolation_verified ? fact(w.drillChatPassed, report.capability_passes) : null,
        el('p', '', report.isolation_verified ? w.drillChatMeasured : w.drillChatNone)) : warning(w.drillPending),
      fields.key ? null : el('p', 'muted', w.drillSkipped),
      fact(w.drillKit, w['kit_' + report.recovery_kit] || w.unknown),
      saved ? el('p', 'muted', tested ? w.drillChatSnapshot : w.drillSnapshot) :
        links.size ? el('p', 'muted', w.drillLeave) : null,
      !saved && review ? el('section', 'workItem', el('h3', '', w.drillChatTitle),
        el('p', '', w.drillChatScope), el('p', 'muted', w.drillChatLeave), actions(review)) : null,
      ...rows, raw(w.technical, report),
      saved ? null : el('section', 'workItem',
        el('h3', '', w.drillSave), el('p', 'muted', report.isolation_verified ? w.drillChatOptionalSave : w.drillOptionalSave),
        el('div', 'driveChoices',
          button(w.drillSaveVault, () => exportDrill(drive, held, report, false, results), 'drillSaveVault'),
          button(w.drillSaveFolder, () => exportDrill(drive, held, report, true, results), 'drillSaveFolder'))),
      actions(close(), button(w.adjust, show)))
    results()
  }
  show()
}

const shrinkID = s => typeof s === 'string' && /^[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(s)
const shrinkHash = s => typeof s === 'string' && /^[a-f0-9]{64}$/.test(s)

// The worker checks signed parent evidence. Never resolve a missing ID to
// another copy with the same name or content, even on the selected drive.
export function shrinkChildren(data, models, parent, target) {
  if (!shrinkHash(parent.content_id) || data?.parent_content_id !== parent.content_id ||
    !Array.isArray(data.children) || !Array.isArray(models)) return null
  const byID = new Map(models.map(m => [m.id,m]))
  const original = byID.get(parent.id)
  if (byID.size !== models.length || original?.confirmed !== true || original.content_id !== parent.content_id) return null
  const seen = new Set()
  const children = []
  for (const item of data.children) {
    if (!shrinkID(item?.id) || item.id === parent.id || seen.has(item.id) ||
      !shrinkHash(item.content_id) || item.content_id === parent.content_id) return null
    seen.add(item.id)
    const child = byID.get(item.id)
    if (child?.confirmed === true && item.content_id === child.content_id &&
      Number.isSafeInteger(child.total_bytes) && child.total_bytes > target.retained_bytes) children.push(child)
  }
  return children
}

// A valid lower bound can rule out a candidate, never establish that one exists.
export function shrinkLayout(target) {
  const minimum = target?.minimum_layout_bytes, ceiling = target?.weight_ceiling_bytes
  if (!Number.isSafeInteger(ceiling) || ceiling < 0) return null
  if (minimum === null) return 'unsupported'
  if (!Number.isSafeInteger(minimum) || minimum <= 0) return null
  return minimum > ceiling ? 'blocked' : 'possible'
}

function shrinkLayoutFacts(t, state) {
  if (state === 'unsupported') return el('div', 'shrinkLayoutBlocked', warning(w.shrinkNoEncoding))
  return el('div', 'shrinkLayoutMinimum', fact(w.shrinkLayoutMinimum, bytes(t.minimum_layout_bytes)),
    el('p', 'muted', w.shrinkLayoutHint),
    state === 'blocked' ? el('div', 'shrinkLayoutBlocked', warning(w.shrinkOverBudget)) : null)
}

export function shrinkOutputMatches(r, {model,content,on,context,child,childContent,childBytes}) {
  const t = r?.target, c = r?.candidate, e = c?.estimate
  const count = n => Number.isSafeInteger(n) && n >= 0
  const reserve = 2 ** 31
  if (!t || !e || !shrinkID(model) || r.model_id !== model ||
    !shrinkHash(content) || r.parent_content_id !== content || r.input_kind !== 'gguf' ||
    r.eligible_precision !== true || r.execution !== false || r.quantizer_verified !== false ||
    r.conversion_kit_verified !== false || r.workspace_bytes !== null || c.measured !== false ||
    !shrinkHash(c.sha256) || !shrinkHash(c.projected_content_id) || c.projected_content_id === content ||
    typeof r.matrix_check_available !== 'boolean' ||
    Object.keys(r).length !== 17 || Object.keys(c).length !== (child === undefined ? 6 : 7) ||
    Object.keys(t).length !== 9 || shrinkLayout(t) !== 'possible' || Object.keys(e).length !== 11 ||
    ![r.original_bytes,r.weight_bytes,r.tensor_count,r.free_bytes,r.output_bytes,t.context,t.kv_bytes,
      t.memory_ceiling_bytes,t.weight_ceiling_bytes,t.retained_bytes,t.repair_at_ceiling_bytes,
      t.peak_with_reserve_bytes,c.repair_bytes,c.peak_with_reserve_bytes,e.minimum_bytes,
      e.usable_system_bytes,e.usable_graphics_bytes].every(count)) return false
  if (r.output_bytes < t.minimum_layout_bytes || r.output_bytes > t.weight_ceiling_bytes || t.weight_ceiling_bytes > t.memory_ceiling_bytes ||
    t.memory_ceiling_bytes >= r.weight_bytes || r.weight_bytes + t.retained_bytes > r.original_bytes ||
    r.budget_bytes !== r.free_bytes - reserve || t.peak_with_reserve_bytes > r.free_bytes ||
    !c.repair_bytes || c.repair_bytes > t.repair_at_ceiling_bytes ||
    c.peak_with_reserve_bytes > t.peak_with_reserve_bytes ||
    c.peak_with_reserve_bytes < reserve + r.output_bytes + t.retained_bytes + c.repair_bytes ||
    t.hypothetical !== Boolean(on) || !t.context || e.context !== t.context || e.kv_bytes !== t.kv_bytes ||
    (context !== undefined && String(context) !== String(t.context)) ||
    e.weights_bytes !== r.output_bytes || e.auxiliary_bytes !== 0 || e.qualified !== false ||
    e.shorter_context !== null || e.shortfall_bytes !== 0 ||
    e.minimum_bytes < r.output_bytes + 2 ** 30 + t.kv_bytes ||
    (e.rating === 'graphics' ? e.minimum_bytes > e.usable_graphics_bytes :
      e.rating !== 'system' || e.minimum_bytes > e.usable_system_bytes)) return false
  return child === undefined ? !('derived_model_id' in c) && childContent === undefined && childBytes === undefined :
    shrinkID(child) && child !== model && c.derived_model_id === child &&
    c.projected_content_id === childContent && childBytes === r.output_bytes + t.retained_bytes
}

const matrixDigest = value => typeof value === 'string' && /^[0-9a-fA-F]{64}$/.test(value)
  ? value.toLowerCase() : null

export function shrinkMatrixMatches(r, fields) {
  const {model,content,on,context} = fields
  const compare = 'model_sha256' in fields || 'imatrix_sha256' in fields
  const m = r?.importance_matrix
  const count = n => Number.isSafeInteger(n) && n >= 0
  const positive = n => count(n) && n > 0
  if (!m || !shrinkID(model) || r.model_id !== model || !shrinkHash(content) || r.parent_content_id !== content ||
    r.input_kind !== 'gguf' || r.eligible_precision !== true || r.matrix_check_available !== true ||
    r.execution !== false || r.quantizer_verified !== false || r.conversion_kit_verified !== false ||
    r.workspace_bytes !== null || r.output_bytes !== null || !count(r.free_bytes) ||
    r.budget_bytes !== Math.max(0,r.free_bytes - 2 ** 31) || !positive(r.tensor_count) ||
    !positive(r.weight_bytes) || !positive(r.original_bytes) || r.original_bytes < r.weight_bytes ||
    Object.keys(r).length !== ('target' in r ? 17 : 16) || Object.keys(m).length !== 10 ||
    !shrinkHash(m.model_sha256) || m.hashes_matched !== compare ||
    (compare && (matrixDigest(fields.model_sha256) !== m.model_sha256 || matrixDigest(fields.imatrix_sha256) !== m.sha256)) ||
    !shrinkHash(m.sha256) || !positive(m.bytes) || m.bytes > 2 ** 30 ||
    !shrinkHash(m.private_sha256) || !positive(m.private_bytes) || m.private_bytes > m.bytes ||
    !positive(m.entries) || m.entries !== m.matched_tensors || m.entries > r.tensor_count ||
    !positive(m.chunk_count) || m.chunk_count >= 2 ** 32 || !positive(m.chunk_size) || m.chunk_size >= 2 ** 32)
    return false
  if (!('target' in r)) return true
  const t = r.target
  return Boolean(t && Object.keys(t).length === 9 && shrinkLayout(t) && t.hypothetical === Boolean(on) && positive(t.context) &&
    (context === undefined || String(context) === String(t.context)) &&
    [t.kv_bytes,t.memory_ceiling_bytes,t.weight_ceiling_bytes,t.retained_bytes,
      t.repair_at_ceiling_bytes,t.peak_with_reserve_bytes].every(count))
}

function shrinkResult(model, report, fields, adjust, expected = {}) {
  if (model.id !== fields.model || report.model_id !== model.id || report.parent_content_id !== model.content_id ||
    report.original_bytes !== model.total_bytes || report.execution !== false || report.output_bytes !== null ||
    report.workspace_bytes !== null || report.conversion_kit_verified !== false || report.quantizer_verified !== false ||
    typeof report.matrix_check_available !== 'boolean' ||
    (report.matrix_check_available && (report.input_kind !== 'gguf' || report.eligible_precision !== true)) ||
    ['conversion_kit','quantizer','candidate','importance_matrix'].some(k => k in report)) return problem('CHECK_INCOMPLETE')
  const t = report.target
  const gguf = report.input_kind === 'gguf'
  const tool = report.input_kind === 'safetensors' ? 'conversion' :
    gguf && report.eligible_precision === true ? 'quantizer' : null
  const layout = shrinkLayout(t)
  if ('target' in report && (tool !== 'quantizer' || !layout || Object.keys(t).length !== 9))
    return problem('CHECK_INCOMPLETE')
  const unavailable = report.input_kind === 'safetensors' ? w.needConversionKit
    : !gguf ? w.noWeights : report.eligible_precision ? w.noShrinkTarget : w.noShrinkVariant
  sheet(w.shrinkCheck,
    modelInfo(model),
    fact(w.machine, fields.on || w.thisMac),
    fact(w.originalSize, bytes(report.original_bytes)),
    fact(w.weightSize, bytes(report.weight_bytes)),
    fact(w.tensors, report.tensor_count),
    fact(w.afterReserve, bytes(report.budget_bytes)),
    t ? el('section', 'workItem shrinkTarget',
      fact(w.fitContext, t.context),
      fact(w.kvCache, bytes(t.kv_bytes)),
      fact(w.memoryCeiling, bytes(t.memory_ceiling_bytes)),
      fact(w.weightCeiling, bytes(t.weight_ceiling_bytes)),
      shrinkLayoutFacts(t,layout),
      t.weight_ceiling_bytes > 0
        ? el('div', '',
            fact(w.retainedSize, bytes(t.retained_bytes)),
            fact(w.ceilingRepair, bytes(t.repair_at_ceiling_bytes)),
            fact(w.requiredSpace, bytes(t.peak_with_reserve_bytes)),
            el('p', 'muted', w.ceilingNote))
        : el('div', 'noBudget', warning(t.memory_ceiling_bytes ? w.noDiskRoom : w.noMemoryRoom)),
    ) : warning(unavailable),
    tool === 'quantizer' && layout === 'possible'
      ? shrinkOutputOptions(active, model, report, fields, adjust) : null,
    report.matrix_check_available ? matrixOptions(active, model, report, fields, adjust, expected) : null,
    el('p', 'muted', w.shrinkQuality),
    raw(w.technical, report),
    actions(close(), tool ? button(tool === 'conversion' ? w.shrinkConversion : w.shrinkQuantizer,
      () => shrinkToolForm(active, model, report, fields, tool, adjust), 'shrinkTool') : null,
      button(w.adjust, adjust)),
  )
}

function matrixOptions(d, model, report, fields, adjust, expected) {
  const weights = el('input', 'rename matrixModelHash')
  const matrix = el('input', 'rename matrixFileHash')
  const error = el('p', 'error matrixHashError')
  error.role = 'alert'
  weights.value = expected.model_sha256 || ''
  matrix.value = expected.imatrix_sha256 || ''
  const options = el('details', 'runtimeOptions matrixHashes', el('summary', '', w.matrixCompare),
    el('p', 'muted', w.matrixCompareHint), el('label', '', w.matrixModelHash, weights),
    el('label', '', w.matrixFileHash, matrix), error)
  options.open = Boolean(weights.value || matrix.value)
  for (const field of [weights,matrix]) {
    field.spellcheck = false
    field.autocomplete = 'off'
    field.oninput = () => {
      error.textContent = ''
      field.removeAttribute('aria-invalid')
    }
  }
  function choose() {
    const pair = {}
    if (weights.value || matrix.value) {
      for (const field of [weights,matrix]) {
        if (!matrixDigest(field.value)) {
          options.open = true
          error.textContent = w.matrixHashError
          field.setAttribute('aria-invalid','true')
          field.focus()
          return
        }
      }
      pair.model_sha256 = matrixDigest(weights.value)
      pair.imatrix_sha256 = matrixDigest(matrix.value)
    }
    return inspectMatrix(d, model, report, fields, adjust, pair)
  }
  return el('section', 'workItem', el('h3', '', w.matrixTitle), el('p', '', w.matrixHint),
    options, button(w.matrixChoose, choose, 'link shrinkMatrix', 'arrow'))
}

async function inspectMatrix(d, model, report, fields, adjust, expected) {
  const back = () => shrinkResult(model, report, fields, adjust, expected)
  const returnButton = () => button(w.back, back, 'backShrink')
  const current = () => active === d && collection?.id === d.id
  const failed = reply => sheet(w.matrixTitle, modelInfo(model),
    el('div', 'matrixError', warning(expected.model_sha256 && reply.error === 'PLAN_CHANGED'
      ? w.matrixChanged : w.matrixError)), el('p', 'muted', safe(reply.error)),
    actions(close(), returnButton(), button(w.adjust, adjust)))
  if (!current()) return failed({error:'PLAN_CHANGED'})
  const result = await request('shrinkmatrix', {...fields,...expected,drive:d.id}, w.matrixInspecting, failed)
  if (result === undefined) return
  if (result === false) return back()
  if (!current() || !shrinkMatrixMatches(result, {...fields,...expected,content:model.content_id}) ||
    ['weight_bytes','original_bytes','tensor_count'].some(k => result[k] !== report[k]) ||
    ['context','kv_bytes','retained_bytes','minimum_layout_bytes'].some(k => result.target?.[k] !== report.target?.[k]))
    return failed({error:'PLAN_CHANGED'})
  const m = result.importance_matrix
  sheet(w.matrixTitle, modelInfo(model), fact(w.content, model.content_id),
    el('section', 'workItem matrixResult', success(w.matrixChecked),
      m.hashes_matched ? el('p', 'matrixMatchedHashes', w.matrixMatchedHashes)
        : el('p', 'muted matrixNoHashes', w.matrixNoHashes),
      fact(w.matrixModelHash, m.model_sha256), fact(w.matrixFileHash, m.sha256), fact(w.matrixSize, bytes(m.bytes)),
      fact(w.matrixEntries, m.entries), fact(w.matrixMatched, m.matched_tensors),
      fact(w.tensors, result.tensor_count), fact(w.matrixChunks, m.chunk_count),
      fact(w.matrixChunkSize, m.chunk_size),
      el('div', 'matrixPrivateCopy', el('h3', '', w.matrixPrivateTitle), el('p', 'muted', w.matrixPrivateHint),
        fact(w.matrixPrivateHash, m.private_sha256), fact(w.matrixPrivateSize, bytes(m.private_bytes))),
      warning(w.matrixLimits)),
    actions(close(), returnButton()))
}

function shrinkOutputOptions(d, model, report, fields, adjust) {
  const back = () => shrinkResult(model, report, fields, adjust)
  const returnButton = () => button(w.back, back, 'backShrink')
  const current = () => active === d && collection?.id === d.id
  const failed = reply => sheet(w.shrinkOutputTitle, modelInfo(model),
    el('div', 'shrinkOutputError', warning(w.shrinkOutputError)),
    el('p', 'muted', safe(reply.error)), actions(close(), returnButton(), button(w.adjust, adjust)))
  async function inspect(child) {
    if (!current()) return failed({error:'PLAN_CHANGED'})
    const params = {...fields,drive:d.id}
    if (child) params.child = child.id
    const checked = await request(child ? 'shrinkderived' : 'shrinkfolder', params, w.shrinkInspecting, failed)
    if (checked === false && !child) return back()
    if (checked === undefined) return
    if (!current() || !shrinkOutputMatches(checked, {...params, content:model.content_id,
      childContent:child?.content_id,childBytes:child?.total_bytes}) ||
      ['weight_bytes','original_bytes','tensor_count'].some(k => checked[k] !== report[k]) ||
      ['context','kv_bytes','retained_bytes','minimum_layout_bytes'].some(k => checked.target[k] !== report.target[k]))
      return failed({error:'PLAN_CHANGED'})
    const c = checked.candidate, e = c.estimate
    sheet(w.shrinkOutputTitle, modelInfo(model), fact(w.content, model.content_id),
      el('section', 'workItem shrinkOutput',
        success(child ? w.shrinkSavedChecked : w.shrinkFolderChecked),
        child ? fact(w.shrinkSavedID, child.id) : null,
        fact(w.shrinkProjected, c.projected_content_id), fact(w.shrinkOutputHash, c.sha256),
        fact(w.weightSize, bytes(checked.weight_bytes)), fact(w.shrinkNewWeight, bytes(checked.output_bytes)),
        fact(w.retainedSize, bytes(checked.target.retained_bytes)), fact(w.repairBytes, bytes(c.repair_bytes)),
        fact(w.requiredSpace, bytes(c.peak_with_reserve_bytes)), fact(w.machine, fields.on || w.thisMac),
        fact(w.fitContext, e.context), fact(w.memoryMinimum, bytes(e.minimum_bytes)),
        el('p', '', e.rating === 'graphics' ? w.fitGraphics : w.fitSystem),
        warning(w.shrinkOutputLimits)),
      raw(w.technical, checked), actions(close(), returnButton()))
  }
  async function saved() {
    if (!current()) return failed({error:'PLAN_CHANGED'})
    const data = await request('shrinkchildren', {drive:d.id,model:model.id}, w.ready, failed)
    if (data === undefined) return
    const t = report.target
    const children = current() && shrinkChildren(data, collection.models, model, t)
    if (!children) return failed({error:'PLAN_CHANGED'})
    if (!children.length) return sheet(w.shrinkDerived, modelInfo(model),
      el('p', 'noShrinkChildren', w.noShrinkChildren), actions(close(), returnButton()))
    const select = el('select', 'rename childSelection')
    const placeholder = el('option', '', w.chooseShrinkChild)
    placeholder.value = ''
    select.append(placeholder)
    const eligible = new Map()
    for (const child of children) {
      const weight = child.total_bytes - t.retained_bytes
      const option = el('option', '', [safe(child.name),bytes(weight),child.id].join(' · '))
      option.value = child.id
      option.disabled = weight < t.minimum_layout_bytes || weight > t.weight_ceiling_bytes
      if (!option.disabled) eligible.set(child.id,child)
      select.append(option)
    }
    const check = primary(w.checkShrinkChild, () => {
      const child = eligible.get(select.value)
      if (child) return inspect(child)
    })
    check.classList.add('checkShrinkChild')
    check.disabled = true
    select.onchange = () => { check.disabled = !eligible.has(select.value) }
    sheet(w.shrinkDerived, modelInfo(model),
      el('p', '', w.shrinkSavedHint), fact(w.shrinkLayoutMinimum, bytes(t.minimum_layout_bytes)),
      fact(w.weightCeiling, bytes(t.weight_ceiling_bytes)),
      el('label', '', w.shrinkSavedSelection, select),
      eligible.size < children.length ? warning(w.shrinkChildTooLarge) : null,
      actions(returnButton(), button(w.adjust, adjust), check))
  }
  return el('section', 'workItem', el('h3', '', w.shrinkOutputTitle), el('p', '', w.shrinkFolderHint),
    button(w.shrinkFolder, () => inspect(), 'link shrinkFolder', 'arrow'),
    button(w.shrinkDerived, saved, 'link shrinkDerived', 'arrow'))
}

async function shrinkToolForm(d, model, report, fields, tool, adjust) {
  const data = await request('engines', {drive:d.id}, w.ready)
  if (!data) return
  const choices = shrinkChoices(data, d.id, tool)
  if (!choices || d !== active) return problem('CHECK_INCOMPLETE')
  const kit = tool === 'conversion'
  const title = kit ? w.shrinkConversion : w.shrinkQuantizer
  const back = () => shrinkResult(model, report, fields, adjust)
  const manage = () => button(w.runtimeInventory, () => runtimeInventory(d), 'shrinkRuntimes')
  if (!choices.length) return sheet(title, modelInfo(model),
    el('p', 'noShrinkTools', kit ? w.noShrinkKit : w.noQuantizer),
    actions(close(), button(w.back, back), manage()))
  const selection = el('select', 'rename toolSelection')
  const placeholder = el('option', '', w.selectShrinkTool)
  placeholder.value = ''
  selection.append(placeholder)
  choices.forEach(({version,target},index) => {
    const option = el('option', '', version + ' · ' + (kit ? w.kitPlatforms[target] : w.installTargets[target]) + ' · ' + target)
    option.value = String(index)
    selection.append(option)
  })
  const field = el('input', 'rename toolKey')
  field.autocomplete = 'off'
  field.spellcheck = false
  const error = el('p', 'error toolError')
  error.role = 'alert'
  const show = () => sheet(title, modelInfo(model),
    el('p', '', kit ? w.shrinkKitScope : w.shrinkQuantizerScope),
    el('label', '', w.shrinkToolSelection, selection), el('label', '', w.runtimeKey, field),
    el('p', 'muted', w.installKeyHint), error, actions(button(w.back, back), manage(), check))
  const check = primary(w.checkShrinkTool, async () => {
    if (busy || !check.isConnected || selection.value === '' || d !== active) return
    const choice = choices[Number(selection.value)]
    if (!choice) return
    const key = kitPublicKey(field.value)
    if (!key) {
      field.setAttribute('aria-invalid', 'true')
      error.textContent = w.kitKeyInvalid
      field.focus()
      return
    }
    const params = {...fields, ...choice, tool, drive:d.id, key}
    const result = await request('shrinktool', params, w.checkingShrinkTool, reply => {
      error.textContent = w.shrinkToolFailed + ' ' + safe(reply.error)
      show()
    })
    if (result === undefined) return
    const {check:verified, signer} = result || {}
    if (active !== d || !shrinkToolMatches(verified, {...params, signer, content:model.content_id}) ||
      ['original_bytes','weight_bytes','tensor_count','input_kind'].some(k => verified[k] !== report[k]) ||
      verified.target?.context !== report.target?.context ||
      verified.target?.minimum_layout_bytes !== report.target?.minimum_layout_bytes) return problem('CHECK_INCOMPLETE')
    const proof = kit ? verified.conversion_kit : verified.quantizer
    const resultView = () => sheet(title, modelInfo(model), fact(w.content, model.content_id),
      el('section', 'workItem shrinkToolResult', success(w.shrinkToolChecked),
        fact(w.runtimeTag, proof.release), fact(w.conversionTarget, proof.target),
        fact(w.installSigner, signer), fact(w.runtimeManifest, proof.manifest_sha256),
        fact(w.shrinkSourceHash, proof.source_sha256),
        kit ? fact(w.shrinkPython, proof.python) : fact(w.runtimeQuantizer, proof.executable_sha256),
        proof.companion_sha256 ? fact(w.shrinkCompanion, proof.companion_sha256) : null,
        kit ? null : fact(w.runtimeDependencies, proof.imports_matched ? w.dependencies_matched : w.dependencies_unresolved),
        kit ? null : el('section', 'quantizerQualification',
          el('h3', '', w.releaseReview),
          proof.qualification === 'matched'
            ? el('div', '', fact(w.quantizerBuild, proof.build), el('p', '', w.quantizerReleaseNotes.matched))
            : warning(w.quantizerReleaseNotes[proof.qualification]),
          el('p', 'muted', w.quantizerReleaseScope)),
        kit ? null : proof.session_peak_bytes === null ? el('p', 'muted', w.quantizerStagingUnknown) :
          el('div', 'quantizerStaging',
            fact(w.quantizerLibraries, proof.startup_library_count),
            fact(w.shrinkStartup, bytes(proof.startup_code_bytes)),
            fact(w.quantizerStaging, bytes(proof.session_peak_bytes)),
            el('p', 'muted', w.quantizerStagingHint)),
        kit ? null : quantizerCacheView(d, data, proof, key),
        warning(w.shrinkStatic), el('p', 'muted', kit ? w.conversionLimits : w.quantizerLimits)),
      fact(w.machine, fields.on || w.thisMac),
      verified.target ? fact(w.fitContext, verified.target.context) : null,
      raw(w.technical, verified),
      canReviewSize(verified) ? actions(
        button(w.sizeReview, () => sizeForm(d, model, verified, fields, key, resultView), 'sizeReview'),
        button(w.convertReview, () => sizeForm(d, model, verified, fields, key, resultView, true), 'convertReview')) : null,
      actions(close(), button(w.back, back), button(w.adjust, show, 'adjustShrinkTool')))
    resultView()
  })
  check.classList.add('checkShrinkTool')
  check.disabled = true
  selection.onchange = field.oninput = () => {
    field.removeAttribute('aria-invalid')
    error.textContent = ''
    check.disabled = selection.value === ''
  }
  show()
}

function quantizerCacheView(d, inventory, proof, key) {
  if (proof.cache_verified === null) return el('p', 'quantizerCacheUnknown', w.quantizerCachePair)
  const row = inventory.engine_versions.find(v => v.version === proof.release)
  const eligible = proof.imports_matched && row?.directories.includes(proof.target)
  const manage = button(w.manageEngineCache, () => {
    if (!eligible || d !== active) return
    // Keep the selected archive fixed. Any copy or removal needs its own review.
    engineCacheForm(d, {...row, directories:[proof.target]}, key)
  }, 'quantizerCacheManage')
  return el('div', 'quantizerCache',
    fact(w.runtimeCache, proof.cache_verified ? w.cacheReady : w.quantizerCacheMissing),
    proof.cache_verified ? null : fact(w.runtimeCacheCost, bytes(proof.cache_peak_bytes)),
    eligible ? el('p', 'muted', proof.cache_verified ? w.quantizerCacheVerified : w.quantizerCacheCopy) :
      warning(w.cacheUnsupported),
    eligible ? manage : null)
}

// Remember only the installed capacity of this host. Hypothetical settings
// and single-model filters from the estimate dialog never reach this review.
function fitSettings() {
  const saved = collection.capacity_saved
  sheet(w.fitSettings, fact(w.drive, driveInfo(active)),
    el('p', '', saved ? w.fitNext : w.fitFirst),
    el('p', 'muted', w.fitLocal),
    el('div', 'driveChoices',
      collection.models.length
        ? button(saved ? w.fitUpdate : w.fitRemember, () => fitReview(false), 'rememberFit', 'layers')
        : null,
      saved ? button(w.fitClear, () => fitReview(true), 'danger clearFit', 'trash') : null),
    actions(close()))
}

export function fitPlanMatches(plan, id, clear, now) {
  return shrinkID(id) && plan?.vault_id === id && shrinkID(plan.plan_id) && plan.plan_id !== id &&
    shrinkHash(plan.plan_hash) && plan.caller === 'desktop' && plan.offline === true &&
    plan.destination === 'RELIQUARY_HOME/drives.json' && plan.network === false &&
    plan.execution === false && plan.permanent === false && plan.disclosure === false &&
    plan.input?.action === (clear ? 'clear_fit' : 'remember_fit') && Object.keys(plan.input).length === 1 &&
    Number.isSafeInteger(plan.created_at) && Number.isSafeInteger(plan.expires_at) &&
    plan.created_at <= now && plan.expires_at > now
}

// A display name may be a private organizer alias. Bind the receipt to the
// original name and exact copy, even when several rows share the same bytes.
export function fitReceiptModels(receipt, plan, held, clear) {
  if (!shrinkID(held?.id) || plan?.vault_id !== held.id || receipt?.vault_id !== held.id ||
      !shrinkID(plan.plan_id) || receipt.operation_id !== plan.plan_id || receipt.model_id !== null ||
      plan.input?.action !== (clear ? 'clear_fit' : 'remember_fit')) return null
  if (clear) return 'newly_fitting' in receipt || 'fitting_models' in receipt ? null : []
  const names = receipt.newly_fitting, items = receipt.fitting_models
  if (!Array.isArray(names)) return null
  if (!names.length) return 'fitting_models' in receipt ? null : []
  if (!Array.isArray(items) || names.length !== items.length || !Array.isArray(held.models)) return null
  const copies = new Map()
  for (const m of held.models) if (m) copies.set(m.id, copies.has(m.id) ? null : m)
  const models = []
  for (const [index,item] of items.entries()) {
    const m = copies.get(item?.model_id)
    if (!m || !shrinkID(m.id) || m.id === held.id || m.confirmed !== true ||
        !shrinkHash(item.content_id) || item.content_id !== m.content_id ||
        typeof item.name !== 'string' || !item.name || item.name !== names[index] ||
        item.name !== (m.originalName ?? m.name) || Object.keys(item).length !== 3 ||
        typeof m.location !== 'string' || !m.location) return null
    models.push(m)
    copies.delete(m.id)
  }
  return models
}

export function fitCopyMatches(drive, model, refreshed, copy) {
  const name = model?.originalName ?? model?.name
  return shrinkID(drive?.id) && refreshed?.id === drive.id && typeof drive.path === 'string' &&
    drive.path.startsWith('/') && refreshed.path === drive.path &&
    shrinkID(model?.id) && model.id !== drive.id && copy?.id === model.id &&
    model.confirmed === true && copy.confirmed === true &&
    shrinkHash(model.content_id) && copy.content_id === model.content_id &&
    typeof model.location === 'string' && model.location.length > 0 && copy.location === model.location &&
    typeof name === 'string' && name.length > 0 && (copy.originalName ?? copy.name) === name
}

async function fitReview(clear) {
  const drive = active
  const held = collection
  const current = () => active === drive && collection === held && held.id === drive.id
  const title = clear ? w.fitClear : collection.capacity_saved ? w.fitUpdate : w.fitRemember
  const plan = await request(clear ? 'clearfit' : 'rememberfit', {}, w.pending)
  if (!plan) return
  const matches = () => current() && fitPlanMatches(plan,drive.id,clear,Date.now()/1000)
  async function reject() {
    reviewing = false
    await request('cancel', {}, null)
    problem(plan.expires_at <= Date.now()/1000 ? 'PLAN_EXPIRED' : 'PLAN_CHANGED')
  }
  if (!matches()) return reject()
  reviewing = true
  const confirm = button(title, async () => {
    if (!reviewing || busy || confirm.disabled || !confirm.isConnected) return
    if (!matches()) return reject()
    reviewing = false
    const receipt = await request('approve', { hash: plan.plan_hash })
    if (!receipt) return
    const models = fitReceiptModels(receipt,plan,held,clear)
    if (!current() || !models) return problem('CHECK_INCOMPLETE')
    const finish = () => reload(drive.id, 'drives')
    function notice(model) {
      const check = receiptNext(w.runCheck, 'fitRunCheck', finish, () => {
        if (!current()) return problem('PLAN_CHANGED')
        return reload(drive.id, 'models', model.id, model.content_id, copy =>
          fitCopyMatches(drive,model,active,copy) ? runCheckForm(copy) : problem('PLAN_CHANGED'))
      })
      check.setAttribute('aria-label', [w.runCheck,safe(model.name),model.id].join(' · '))
      return el('section', 'workItem fitNewModel', el('h4', '', safe(model.name)),
        fact(w.identity, model.id), actions(check))
    }
    sheet(w.managementDone,
      el('section', 'fitReceipt',
        success(clear ? w.fitCleared : w.fitRemembered),
        clear ? null : models.length
          ? el('div', '', el('h3', '', w.fitNew),
            el('p', 'muted', w.fitNewReview), ...models.map(notice))
          : el('p', '', w.fitNoNew),
        fact(w.receipt, receipt.operation_id)),
      actions(button(w.done, dismiss)))
    afterReceipt = finish
  }, clear ? 'danger confirmAction fitConfirm' : 'primary confirmAction fitConfirm')
  sheet(title, fact(w.drive, driveInfo(drive)), fact(w.destination, plan.destination),
    clear ? warning(w.fitClearNote) : el('p', '', w.fitLocal),
    fact(w.expiry, new Date(plan.expires_at * 1000).toLocaleString('en-GB')),
    actions(button(w.cancel, dismiss), confirm))
  expireReview(confirm, plan.expires_at)
}

// Separate from the static tool inspection. Only the native sheet can authorize a dry run.
export function canReviewSize(check) {
  return check?.input_kind === 'gguf' && check.eligible_precision === true && check.execution === false &&
    check.matrix_check_available === true && check.quantizer?.target === 'macos-arm64-metal' &&
    shrinkLayout(check.target) === 'possible'
}

export function sizeReviewMatches(p, fields, check) {
  if (!p || Object.keys(p).length !== 17 || !shrinkID(p.id) ||
    p.id === p.drive || p.id === p.model || !canReviewSize(check)) return false
  const q = check.quantizer, t = check.target
  if (!shrinkID(p.drive) || p.drive !== fields.drive || !shrinkID(p.model) || p.model !== fields.model ||
    p.model !== check.model_id || p.content_id !== check.parent_content_id || !shrinkHash(p.content_id) ||
    p.release !== fields.version || p.release !== q.release || p.target !== fields.target || p.target !== q.target ||
    p.manifest_sha256 !== fields.manifest || ['signer_sha256','manifest_sha256','executable_sha256'].some(
      k => !shrinkHash(p[k]) || p[k] !== q[k]) ||
    !shrinkHash(p.model_sha256) || p.model_sha256 !== fields.model_sha256 ||
    !shrinkHash(p.imatrix_sha256) || p.imatrix_sha256 !== fields.imatrix_sha256 ||
    !shrinkHash(p.private_sha256) || !Number.isSafeInteger(p.private_bytes) ||
    p.private_bytes <= 0 || p.private_bytes > 2 ** 30 ||
    t.hypothetical !== Boolean(fields.on) || p.context !== t.context ||
    (fields.context !== undefined && String(p.context) !== fields.context) ||
    !Number.isSafeInteger(p.target_bytes) || p.target_bytes < 0 || p.target_bytes > t.weight_ceiling_bytes) return false
  if (q.session_peak_bytes === null ? p.temporary_bytes !== null :
    !Number.isSafeInteger(p.temporary_bytes) || p.temporary_bytes > Number.MAX_SAFE_INTEGER - 2 ** 31 ||
    p.temporary_bytes < q.session_peak_bytes + p.private_bytes)
    return false
  if (q.qualification !== 'matched')
    return ['unqualified','mismatch'].includes(q.qualification) && p.status === q.qualification
  if (p.status === 'unsupported') return true
  if (q.imports_matched !== true || p.temporary_bytes === null) return false
  if (q.cache_verified !== true) return q.cache_verified === false && p.status === 'cache_missing'
  if (p.target_bytes < t.minimum_layout_bytes) return p.status === 'no_budget'
  return p.status === 'no_space' || p.status === 'ready'
}

export function sizeReceiptMatches(receipt, plan) {
  return plan?.status === 'ready' && !!receipt && Object.keys(receipt).length === 4 &&
    shrinkID(receipt.id) && receipt.id === plan.id && receipt.target_bytes === plan.target_bytes &&
    Number.isSafeInteger(receipt.minimum_tensor_bytes) && receipt.minimum_tensor_bytes > 0 &&
    Number.isSafeInteger(receipt.maximum_tensor_bytes) && receipt.maximum_tensor_bytes >= receipt.minimum_tensor_bytes &&
    receipt.maximum_tensor_bytes <= plan.target_bytes
}

// The write review includes the complete sizing evidence. A successful sizing
// check alone never establishes that the writer or its space was approved.
export function conversionReviewMatches(plan, fields, check) {
  const p = plan?.sizing
  if (!sizeReviewMatches(p,fields,check) || Object.keys(plan).length !== 9 ||
    !Number.isSafeInteger(plan.original_bytes) || plan.original_bytes !== check.weight_bytes ||
    plan.original_bytes <= p.target_bytes || typeof plan.requantize !== 'boolean' ||
    (plan.status === 'ready' ? !shrinkHash(plan.hash) : plan.hash !== '')) return false
  const noSpaceReview = plan.temporary_bytes === null && plan.vault_bytes === null && plan.shared_volume === null
  if (p.status !== 'ready') return plan.status === p.status && plan.build === null && noSpaceReview
  if (typeof plan.build !== 'string' || !/^b[1-9][0-9]{0,9}$/.test(plan.build) ||
    plan.build !== check.quantizer.build) return false
  if (plan.status === 'writer_unqualified') return noSpaceReview
  const reserve = 2 ** 31, t = check.target
  if (!Number.isSafeInteger(plan.temporary_bytes) || !Number.isSafeInteger(plan.vault_bytes) ||
    typeof plan.shared_volume !== 'boolean' || !Number.isSafeInteger(t.retained_bytes) ||
    plan.temporary_bytes <= p.temporary_bytes + p.target_bytes ||
    plan.vault_bytes <= reserve + p.target_bytes + t.retained_bytes ||
    !Number.isSafeInteger(plan.temporary_bytes + (plan.shared_volume ? plan.vault_bytes : reserve))) return false
  // The writer's file cap must cover journal and recovery records as well.
  return plan.status === 'no_space' || plan.status === (p.target_bytes < 64 * 2 ** 20 ? 'no_budget' : 'ready')
}

export function conversionReceiptMatches(r, plan, minimum = 1) {
  const p = plan?.sizing
  return plan?.status === 'ready' && p?.status === 'ready' && shrinkHash(plan.hash) &&
    !!r && Object.keys(r).length === 8 && r.id === p.id && r.drive === p.drive && r.parent === p.model &&
    shrinkID(r.model) && ![p.model,p.drive,p.id].includes(r.model) &&
    shrinkHash(r.content_id) && r.content_id !== p.content_id && shrinkHash(r.sha256) && r.sha256 !== p.model_sha256 &&
    Number.isSafeInteger(r.bytes) && r.bytes >= minimum && r.bytes <= p.target_bytes && typeof r.created === 'boolean'
}

function sizeForm(d, model, check, fields, key, back, convert = false) {
  const q = check.quantizer
  const weights = el('input', convert ? 'rename convertModelHash' : 'rename sizeModelHash')
  const matrix = el('input', convert ? 'rename convertMatrixHash' : 'rename sizeMatrixHash')
  const error = el('p', convert ? 'error convertError' : 'error sizeError')
  error.role = 'alert'
  for (const input of [weights,matrix]) {
    input.autocomplete = 'off'
    input.spellcheck = false
    input.oninput = () => {
      error.textContent = ''
      input.removeAttribute('aria-invalid')
    }
  }
  const show = () => sheet(convert ? w.convertReview : w.sizeReview, modelInfo(model),
    convert ? el('p', '', w.convertIntro) : null, el('p', '', w.sizeIntro),
    el('label', '', w.matrixModelHash, weights), el('label', '', w.matrixFileHash, matrix),
    error, actions(button(w.back, back), choose))
  const choose = primary(w.matrixChoose, async () => {
    if (busy || !choose.isConnected || active !== d) return
    for (const field of [weights,matrix]) {
      if (!matrixDigest(field.value)) {
        error.textContent = w.sizeInvalid
        field.setAttribute('aria-invalid','true')
        field.focus()
        return
      }
    }
    const params = {...fields,drive:d.id,version:q.release,target:q.target,key,manifest:q.manifest_sha256,
      model_sha256:matrixDigest(weights.value),imatrix_sha256:matrixDigest(matrix.value)}
    const p = await request(convert ? 'convertreview' : 'sizereview', params, w.matrixInspecting, reply => {
      error.textContent = (reply.error === 'PLAN_CHANGED' ? w.matrixChanged : w.matrixError) + ' ' + safe(reply.error)
      show()
    })
    if (p === undefined) return
    if (p === false) return show()
    const validate = convert ? conversionReviewMatches : sizeReviewMatches
    if (active !== d || !validate(p, params, check)) {
      await request('cancel', {}, null)
      return problem('PLAN_CHANGED')
    }
    sizePlanView(d, model, p, params, show, convert, check.target.minimum_layout_bytes)
  })
  choose.classList.add(convert ? 'chooseConvertMatrix' : 'chooseSizeMatrix')
  show()
}

function showConversionReceipt(d, receipt) {
  const finish = () => reload(d.id, 'models')
  sheet(w.convertFinished, el('section', 'convertReceipt',
    success(receipt.created ? w.convertCreated : w.convertReused),
    fact(w.receipt, receipt.id), fact(w.drive, driveInfo(d)), fact(w.convertParent, receipt.parent),
    fact(w.convertChild, receipt.model), fact(w.content, receipt.content_id),
    fact(w.convertDigest, receipt.sha256), fact(w.convertBytes, format('sizeBytes', {count:receipt.bytes})),
    el('p', 'muted', w.convertQuality)), actions(button(w.done, dismiss, 'convertDone'),
    openSavedButton(d.id, receipt.model, finish, receipt.content_id)))
  afterReceipt = finish
}

function showConversionUncertain(d) {
  const error = el('p', 'error convertError', w.convertUncertain)
  error.role = 'alert'
  const refresh = primary(w.convertRefresh, () => {
    if (busy || !dialog.open || !refresh.isConnected) return
    return reload(d.id, 'models')
  })
  refresh.classList.add('convertRefresh')
  const fault = dialog.open && dialog.querySelector('.error')
  const controls = dialog.querySelector('.actions')
  if (fault && controls) {
    // Retain the specific problem, including its code and any space details.
    fault.after(error)
    controls.replaceChildren(close(), refresh)
  } else sheet(w.convertReview, error, actions(close(), refresh))
}

function sizePlanView(d, model, plan, fields, back, convert, minimum) {
  const p = convert ? plan.sizing : plan
  const title = convert ? w.convertReview : w.sizeReview
  const ready = plan.status === 'ready'
  reviewing = ready
  const exact = count => format('sizeBytes', {count})
  const adjust = button(w.back, async () => {
    if (busy || !adjust.isConnected) return
    reviewing = false
    if (ready) await request('cancel', {}, null)
    back()
  }, convert ? 'convertBack' : 'sizeBack')
  const approve = primary(w.sizeApprove, async () => {
    if (busy || !ready || !reviewing || !approve.isConnected) return
    reviewing = false
    if (active !== d || p.drive !== d.id || p.model !== model.id || p.content_id !== model.content_id) {
      await request('cancel', {}, null)
      return problem('PLAN_CHANGED')
    }
    const status = el('div', 'progress', convert ? w.convertWaiting : w.sizeWaiting, el('progress', ''))
    status.role = 'status'
    const stop = interruptButton(true)
    if (convert) stop.textContent = w.convertStop
    sheet(title, status, actions(stop))
    // Only the native dialog accepts the full hash from the owner.
    const receipt = await request(convert ? 'convertapprove' : 'sizeapprove', {drive:p.drive,model:p.model,id:p.id}, null)
    if (receipt === false && active === d) return back()
    if (active !== d || !(convert ? conversionReceiptMatches(receipt,plan,minimum) : sizeReceiptMatches(receipt,p))) {
      // A worker error already consumed the review. Keep its exact message.
      if (!convert || receipt !== undefined) await request('cancel', {}, null)
      if (convert) return showConversionUncertain(d)
      const error = el('p', 'error sizeError', w.sizeUncertain)
      error.role = 'alert'
      const fault = dialog.querySelector('.error')
      if (fault) fault.after(error)
      else sheet(title, error, actions(close()))
      return
    }
    if (convert) return showConversionReceipt(d, receipt)
    sheet(w.sizeFinished, el('section', 'sizeReceipt', modelInfo(model), fact(w.receipt, receipt.id),
      fact(w.weightCeiling, exact(receipt.target_bytes)), fact(w.sizeMinimum, exact(receipt.minimum_tensor_bytes)),
      fact(w.sizeMaximum, exact(receipt.maximum_tensor_bytes)), el('p', 'muted', w.sizeLimits)), actions(close()))
  })
  approve.classList.add(convert ? 'convertApprove' : 'sizeApprove')
  sheet(title, modelInfo(model), el('section', convert ? 'workItem convertPlan' : 'workItem sizePlan',
    convert ? el('p', 'convertStatus', w.convertStatus[plan.status] ?? w.sizeStatus[plan.status])
      : el('p', 'sizeStatus', w.sizeStatus[p.status]),
    el('p', '', convert ? w.convertScope : w.sizeScope),
    fact(w.planID, p.id), fact(w.drive, driveInfo(d)), fact(w.content, p.content_id), fact(w.machine, fields.on || w.thisMac),
    fact(w.fitContext, p.context), fact(w.weightCeiling, exact(p.target_bytes)),
    convert ? conversionFacts(plan, exact) : el('div', '',
      fact(w.sizeStaging, p.temporary_bytes === null ? w.unknown : exact(p.temporary_bytes)),
      el('p', 'muted', w.sizeReserve)),
    fact(w.runtimeTag, p.release), fact(w.conversionTarget, p.target),
    fact(w.installSigner, p.signer_sha256), fact(w.runtimeManifest, p.manifest_sha256),
    fact(w.runtimeQuantizer, p.executable_sha256), fact(w.matrixModelHash, p.model_sha256),
    fact(w.matrixFileHash, p.imatrix_sha256), el('h3', '', w.matrixPrivateTitle),
    fact(w.matrixPrivateHash, p.private_sha256), fact(w.matrixPrivateSize, exact(p.private_bytes)),
    warning(convert ? w.convertRisks : w.sizeRisks)), actions(close(), adjust, ready ? approve : null))
}

function conversionFacts(plan, exact) {
  return el('div', '', fact(w.weightSize, exact(plan.original_bytes)),
    plan.requantize ? warning(w.convertAgain) : null,
    plan.build ? fact(w.quantizerBuild, plan.build) : null,
    plan.shared_volume === null ? el('p', 'muted', w.convertUnknown) : el('div', '',
      fact(w.convertTemporary, exact(plan.temporary_bytes)), fact(w.convertVault, exact(plan.vault_bytes)),
      el('p', 'muted', plan.shared_volume ? w.convertShared : w.convertSeparate)),
    plan.hash ? fact(w.convertHash, plan.hash) : null)
}
