// A client can learn these paths when it reads its own settings. The gallery
// receives only the redacted arguments for the exact look-only adapter.
const clientID = value => typeof value === 'string' &&
  /^[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(value)

function clientPlanScope(p, drive, client) {
  return clientID(drive) && p?.vault_id === drive && clientID(p.plan_id) && p.plan_id !== drive &&
    Number.isSafeInteger(p.created_at) && p.created_at > 0 && Number.isSafeInteger(p.expires_at) &&
    p.expires_at - p.created_at === 1800 && p.expires_at <= 8640000000000 &&
    typeof p.plan_hash === 'string' && /^[a-f0-9]{64}$/.test(p.plan_hash) &&
    (client === 'codex' ? p.destination === 'CODEX_HOME/config.toml' :
      client === 'claude-code' && ['CLAUDE_CONFIG_DIR/.claude.json','HOME/.claude.json'].includes(p.destination))
}

export function clientChangePhrase(client, change) {
  if (!['codex','claude-code'].includes(client)) return null
  if (change === 'disconnect') return 'DISCONNECT ' + client
  if (change === 'enable' || change === 'disable') return change.toUpperCase() + ' ' + client + ' INVENTORY'
  return null
}

export function clientChangeMatches(p, {drive, client, change}) {
  return !!clientChangePhrase(client,change) && clientPlanScope(p,drive,client) &&
    Object.keys(p).length === 10 && p.client === client && p.change === change &&
    typeof p.inventory_before === 'boolean' && (change === 'disconnect' ? p.inventory_after === null :
      p.inventory_before === (change === 'disable') && p.inventory_after === (change === 'enable'))
}

export function clientChangeReceipt(out, p) {
  return clientID(out?.operation_id) && out.operation_id === p?.plan_id &&
    clientID(out.vault_id) && out.vault_id === p.vault_id && Object.keys(out).length === 5 &&
    out.client === p.client && out.change === p.change && out.inventory === p.inventory_after
}

export function clientInstallPhrase(client, inventory) {
  if (!['codex','claude-code'].includes(client) || !['true','false'].includes(inventory)) return null
  return 'INSTALL ' + client + (inventory === 'true' ? ' INVENTORY' : '')
}

export function clientInstallMatches(p, {drive, client, inventory}) {
  const codex = client === 'codex', allowed = inventory === 'true'
  const input = p?.input, r = input?.registration
  if (!clientInstallPhrase(client,inventory) || !clientPlanScope(p,drive,client) ||
      p.version !== 1 || p.caller !== 'desktop' ||
      p.effect !== 'change' || p.trust_change !== true || p.disclosure !== true || p.offline !== true ||
      p.permanent !== false || p.execution !== false || p.network !== false ||
      p.copy_bytes !== 0 || p.download_bytes !== 0 || !Array.isArray(p.files) || p.files.length ||
      !Number.isSafeInteger(p.peak_bytes) || p.peak_bytes < 1 || p.peak_bytes > 2 ** 20 ||
      !Number.isSafeInteger(p.free_bytes) || p.free_bytes < p.peak_bytes + 2 ** 31 ||
      !Number.isInteger(p.device) || p.device < 0 || p.device >= 2 ** 64 ||
      !Number.isInteger(p.directory) || p.directory <= 0 || p.directory >= 2 ** 64 ||
      ![p.private_context,p.baseline].every(s => typeof s === 'string' && /^[a-f0-9]{64}$/.test(s)) ||
      Object.keys(p).length !== 25 || input?.action !== 'install_client' || Object.keys(input).length !== 2 ||
      r?.adapter_version !== 1 || r.client_scope !== 'user' || r.inventory !== allowed ||
      r.installed !== false || r.execution !== false || r.client !== (codex ? 'codex' : 'claude') ||
      r.tested_version !== (codex ? '0.138.0' : '2.1.358') || Object.keys(r).length !== 8) return false
  const expected = ['mcp','add',...(codex ? [] : ['--scope','user','--transport','stdio']),
    'reliquary','--','<program>','mcp','--vault','<vault>','--level','look']
  if (allowed) expected.push('--allow-inventory')
  return Array.isArray(r.arguments) && r.arguments.length === expected.length &&
    expected.every((arg, i) => r.arguments[i] === arg)
}

export function clientInstallReceipt(out, p) {
  return clientID(out?.operation_id) && out.operation_id === p?.plan_id &&
    clientID(out.vault_id) && out.vault_id === p.vault_id && out.model_id === null &&
    Object.keys(out).length === 3
}

function clientSetupFailure({error}) {
  const hint = ['PLAN_CHANGED','INVALID_INPUT'].includes(error) ? w.clientConflict : w.clientSetupFailed
  const message = el('p', 'error clientError', hint)
  message.role = 'alert'
  sheet(w.connectClient, message, el('p', 'muted', safe(error)), actions(close()))
}

function clientWriteFailure({error}) {
  const message = el('p', 'error clientError', w.clientWriteFailed)
  message.role = 'alert'
  sheet(w.connectClient, message, el('p', 'muted', safe(error)), actions(close()))
}

function clientChangeFailure({error}) {
  const message = el('p', 'error clientError', error === 'NOT_FOUND' ? w.clientChangeMissing : w.clientChangeFailed)
  message.role = 'alert'
  sheet(w.manageClient, message, el('p', 'muted', safe(error)), actions(close()))
}

function clientInventoryLabel(value) {
  return value === null ? w.clientDisconnected : value ? w.clientInventoryOn : w.clientInventoryOff
}

function clientChangeDetails(p) {
  return el('div', 'clientChangeDetails',
    fact(w.clientAction, w.clientChanges[p.change]),
    fact(w.clientBefore, clientInventoryLabel(p.inventory_before)),
    fact(w.clientAfter, clientInventoryLabel(p.inventory_after)),
    p.change === 'disconnect' ? warning(w.clientDisconnectRisk) :
      p.inventory_after ? warning(w.clientInventoryScope) : el('p', '', w.clientEmpty),
    warning(w.clientRestart))
}

function connectClient(d, managing = false) {
  const client = el('select', 'clientChoice', new Option(w.clientChoose, ''),
    new Option(w.clientCodex, 'codex'), new Option(w.clientClaude, 'claude-code'))
  const inventory = el('input', 'clientInventory')
  const change = el('select', 'clientChange', new Option(w.clientChangeChoose, ''))
  for (const id of ['enable','disable','disconnect']) change.add(new Option(w.clientChanges[id], id))
  change.disabled = true
  inventory.type = 'checkbox'
  inventory.autocomplete = client.autocomplete = change.autocomplete = 'off'
  const connected = () => drives.includes(d) && !d.trashed && d.free != null
  const review = managing ? w.reviewClientChange : w.reviewClient
  const submit = primary(review, async () => {
    if (busy || !submit.isConnected || submit.disabled || !connected()) return
    const fields = {drive:d.id, client:client.value,
      ...(managing ? {change:change.value} : {inventory:String(inventory.checked)})}
    const phrase = managing ? clientChangePhrase(fields.client,fields.change) :
      clientInstallPhrase(fields.client,fields.inventory)
    if (!phrase) return
    const failure = managing ? clientChangeFailure : clientSetupFailure
    const p = await request(managing ? 'changeclient' : 'installclient', fields, w.clientChecking, failure)
    if (p === undefined) return
    const matches = managing ? clientChangeMatches : clientInstallMatches
    const current = () => connected() && matches(p, fields) &&
      p.created_at <= Date.now()/1000 && Date.now()/1000 < p.expires_at
    async function discard(expired) {
      reviewing = false
      const result = await request('cancel', {}, null)
      if (result === undefined) return
      if (expired || !connected()) return failure({error:'PLAN_CHANGED'})
      show()
    }
    if (!current()) return discard(true)
    reviewing = true
    const cancel = button(w.cancel, () => {
      if (!busy && reviewing && cancel.isConnected) return discard(false)
    }, 'cancelClient')
    const r = p.input?.registration
    const typed = el('input', 'rename clientConfirmation')
    typed.autocomplete = 'off'
    typed.autocapitalize = 'off'
    typed.spellcheck = false
    const commit = async () => {
      if (busy || !reviewing || !approve.isConnected || approve.disabled || typed.value !== phrase) return
      if (!current()) return discard(true)
      reviewing = false
      approve.disabled = true
      const out = await request('approve', {hash:p.plan_hash,confirmation:typed.value}, w.clientWriting, clientWriteFailure)
      if (out === undefined) return
      const valid = managing ? clientChangeReceipt : clientInstallReceipt
      if (!valid(out,p)) return clientWriteFailure({error:'CHECK_INCOMPLETE'})
      const receipt = success(managing ? w.clientChanged : w.clientInstalled)
      receipt.classList.add(managing ? 'clientChanged' : 'clientInstalled')
      sheet(managing ? w.manageClient : w.connectClient, receipt, fact(w.clientName, name), fact(w.id, out.vault_id),
        managing ? fact(w.clientAfter, clientInventoryLabel(out.inventory)) : null,
        fact(w.destination, p.destination), fact(w.receipt, out.operation_id),
        el('p', '', managing ? w.clientRestart : w.clientNext), actions(button(w.done, dismiss)))
    }
    const approve = fields.change === 'disconnect' ? button(w.clientChanges.disconnect, commit, 'danger confirmAction') :
      primary(managing ? w.clientChanges[p.change] : w.approveClient, commit)
    const name = fields.client === 'codex' ? w.clientCodex : w.clientClaude
    approve.classList.add('approveClient')
    approve.disabled = true
    typed.oninput = () => { approve.disabled = typed.value !== phrase || !current() }
    sheet(review, el('section', 'clientReview',
      fact(w.drive, label(d)), fact(w.id, d.id), fact(w.clientName, name), fact(w.destination, p.destination),
      managing ? clientChangeDetails(p) : el('div', '',
        fact(w.clientTested, r.tested_version), el('p', '', w.clientScope),
        el('p', 'muted', w.clientEquivalent), el('pre', 'clientArguments', [r.client,...r.arguments].join(' ')),
        warning(w.clientPrivacy), r.inventory ? warning(w.clientInventoryScope) : el('p', '', w.clientEmpty)),
      fact(w.expiry, new Date(p.expires_at * 1000).toLocaleString('en-GB')),
      el('label', '', format(managing ? 'clientChangeType' : 'clientType', {phrase}), typed)),
      actions(cancel, approve))
    expireReview(approve,p.expires_at)
    cancel.focus({preventScroll:true})
  })
  submit.classList.add('reviewClient')
  submit.disabled = true
  change.onchange = () => { submit.disabled = !client.value || !change.value }
  client.onchange = () => {
    inventory.checked = false
    change.value = ''
    change.disabled = !client.value
    submit.disabled = managing || !client.value
  }
  function show() {
    if (managing) return sheet(w.manageClient, fact(w.drive, label(d)), fact(w.id, d.id),
      el('p', '', w.clientManageIntro), el('label', 'filterField', w.clientName, client),
      el('label', 'filterField', w.clientAction, change),
      actions(button(w.back, () => connectClient(d)), submit))
    sheet(w.connectClient, fact(w.drive, label(d)), fact(w.id, d.id), el('p', '', w.clientIntro),
      el('label', 'filterField', w.clientName, client),
      el('label', 'option', inventory, el('strong', '', w.clientInventory)),
      el('p', 'muted', w.clientInventoryHint),
      button(w.manageClient, () => connectClient(d,true), 'link manageClient', 'arrow'),
      actions(button(w.back, () => manageDrive(d)), submit))
  }
  show()
}

// A hypothetical external Ask has a separate version and permission scope
// from client installation. The renderer supplies no prompt or recipient.
const disclosureTools = ['list_models','list_drives','check_fit','plan_check','plan_remove','plan_set','plan_shrink']

export function disclosureMatches(result, fields) {
  const version = fields?.provider === 'codex' ? '0.138.0' : fields?.provider === 'claude' ? '2.1.153' : null
  if (!version || !clientID(fields.drive) || Object.keys(fields).length !== 3 ||
      !['true','false'].includes(fields.inventory)) return false
  const inventory = fields.inventory === 'true'
  const exact = (a,b) => Array.isArray(a) && a.length === b.length && b.every((s,i) => a[i] === s)
  return result?.vault_id === fields.drive && Object.keys(result).length === 14 &&
    result.provider === fields.provider && result.client_version === version && result.external === true &&
    result.offline === true && result.disclosed === false && result.qualified === false &&
    result.execution === false && result.inventory === inventory && result.recipient === null &&
    result.max_turns === 6 && result.review_each_turn === true &&
    exact(result.alternatives,['ollama','lmstudio']) && exact(result.permitted,inventory ? disclosureTools : [])
}

function clientDisclosure(d) {
  const provider = el('select', 'disclosureProvider', new Option(w.clientChoose, ''),
    new Option(w.clientCodex, 'codex'), new Option(w.clientClaude, 'claude'))
  const inventory = el('input', 'disclosureInventory')
  inventory.type = 'checkbox'
  provider.autocomplete = inventory.autocomplete = 'off'
  const connected = () => drives.includes(d) && !d.trashed && d.free != null
  const review = primary(w.reviewDisclosure, async () => {
    if (busy || !review.isConnected || review.disabled || !connected()) return
    const fields = {drive:d.id,provider:provider.value,inventory:String(inventory.checked)}
    if (!['codex','claude'].includes(fields.provider)) return
    const result = await request('disclosure', fields)
    if (result === undefined) return
    if (!connected() || !disclosureMatches(result,fields)) return problem('CHECK_INCOMPLETE')
    sheet(w.clientDisclosure,
      el('section','disclosureResult',
        el('p','',w.disclosureOffline), fact(w.drive,label(d)), fact(w.id,d.id),
        fact(w.clientName, result.provider === 'codex' ? w.clientCodex : w.clientClaude),
        fact(w.disclosureVersion,result.client_version), warning(w.disclosureRecipient),
        fact(w.disclosureTurns,result.max_turns), el('p','',w.disclosureReview),
        el('h3','',w.disclosureScope),
        el('p','muted',result.inventory ? w.disclosureData : w.disclosureQuestion),
        ...result.permitted.map(id => el('section','workItem disclosureTool',
          fact(w.disclosureTools[id],id))),
        el('p','muted',w.disclosureLimits)),
      actions(close(),button(w.adjust, () => clientDisclosure(d), 'adjustDisclosure')))
  })
  review.classList.add('reviewDisclosure')
  inventory.disabled = review.disabled = true
  provider.onchange = () => {
    inventory.checked = false
    inventory.disabled = review.disabled = !provider.value
  }
  sheet(w.clientDisclosure, fact(w.drive,label(d)), fact(w.id,d.id),
    el('p','',w.disclosureIntro),
    el('label','filterField',w.clientName,provider),
    el('label','option',inventory,el('strong','',w.disclosureInventory)),
    el('p','muted',w.disclosureLocal),
    actions(button(w.back, () => manageDrive(d)),review))
}

// Never ask for report contents, titles, paths, scores or timestamps here.
const reportToken = id => typeof id === 'string' && /^[a-f0-9]{64}$/.test(id)
function reportFields(row) {
  return reportToken(row?.id) && ['saved','trashed','purging'].includes(row.state) &&
    Number.isSafeInteger(row.bytes) && row.bytes > 0 && row.bytes <= 67108864
}

export function reportPageMatches(page, offset) {
  if (!Number.isSafeInteger(offset) || offset < 0 || offset > 100000 || offset % 16 ||
      page?.offset !== offset || Object.keys(page).length !== 4 || !Array.isArray(page.reports) ||
      !Number.isSafeInteger(page.unavailable) || page.unavailable < 0 || page.unavailable > 16) return false
  const total = page.reports.length + page.unavailable
  if (total > 16 || (page.next_offset !== null &&
      (total !== 16 || page.next_offset !== offset + 16 || page.next_offset > 100000))) return false
  let previous = ''
  for (const row of page.reports) {
    if (!reportFields(row) || Object.keys(row).length !== 3 || previous >= row.id) return false
    previous = row.id
  }
  return true
}

export function reportPhrase(row, action) {
  if (!reportFields(row)) return null
  if (row.state === 'saved' && action === 'trash') return 'TRASH ' + row.id
  if (row.state === 'trashed' && action === 'restore') return 'RESTORE ' + row.id
  if (row.state !== 'saved' && action === 'purge') return 'PURGE ' + row.id
  return null
}

export function reportReviewMatches(p, row, action) {
  return !!reportPhrase(row,action) && p?.id === row.id && Object.keys(p).length === 5 &&
    p.bytes === row.bytes && p.state === row.state && p.action === action && reportToken(p.hash)
}

export function reportReceiptMatches(receipt, p) {
  return reportReviewMatches(p,p,p?.action) && receipt?.id === p.id && receipt.done === true &&
    receipt.action === p.action && Object.keys(receipt).length === 3
}

function reportProblem(uncertain = false) {
  const message = el('p', 'error reportError', uncertain ? w.reportUncertain : w.reportUnavailable)
  message.role = 'alert'
  sheet(w.comparisonReports,message,actions(close(),button(w.refresh, () => comparisonReports(),'reportRefresh')))
}

function reportFacts(row) {
  const exact = row.bytes === 1 ? w.usageByte : format('sizeBytes',{count:row.bytes})
  return el('div','reportFacts',
    el('strong','reportState',w.reportStates[row.state]),
    fact(w.reportID,row.id),
    fact(w.reportSize,row.bytes < 1000 ? exact : format('usageAmount',{size:bytes(row.bytes),exact})))
}

export function reportLocationFields(row) {
  if (!reportFields(row) || Object.keys(row).length !== 3 || row.state === 'purging') return null
  return {id:row.id,state:row.state}
}

export function reportLocationStatus(result) {
  return result === true ? 'reportRevealed' : result === false ? 'reportRevealCancelled' : null
}

function reportFinder(row) {
  if (!reportLocationFields(row)) return null
  const notice = el('div','muted')
  notice.role = 'status'
  const reveal = button(w.reportReveal, async () => {
    if (busy || !dialog.open || !reveal.isConnected || reveal.disabled) return
    const fields = reportLocationFields(row)
    if (!fields) return reportProblem()
    notice.className = 'muted'
    notice.textContent = ''
    reveal.disabled = true
    const status = reportLocationStatus(await request('reportlocation',fields,null))
    if (!dialog.open || !reveal.isConnected) return
    if (!status) return reportProblem()
    reveal.disabled = false
    notice.classList.add(status)
    notice.textContent = w[status]
    reveal.focus({preventScroll:true})
  },'reportReveal')
  return el('div','driveChoices',reveal,notice)
}

async function comparisonReports(offset = 0) {
  if (busy) return
  reviewing = false
  const page = await request('reports',{offset:String(offset)})
  if (!reportPageMatches(page,offset)) return reportProblem()
  const list = el('div','reportPage',
    page.unavailable ? warning(format('reportHidden',{count:page.unavailable})) : null,
    !page.reports.length ? el('p','reportEmpty',w.reportEmpty) : null)
  for (const row of page.reports) {
    const review = action => () => reviewReport(row,action,offset)
    list.append(el('section','workItem reportRow',reportFacts(row),
      reportFinder(row),
      row.state === 'purging' ? warning(w.reportInterrupted) :
        el('details','reportLocate',el('summary','',w.reportLocate),el('p','muted',w.reportLocateHelp),
          el('pre','approvalCommand','rlq reports locate '+row.id)),
      el('div','driveChoices',
        row.state === 'saved' ? button(w.reportTrash,review('trash'),'reportTrash') : null,
        row.state === 'trashed' ? button(w.reportRestore,review('restore'),'reportRestore') : null,
        row.state !== 'saved' ? button(row.state === 'purging' ? w.reportFinish : w.reportPurge,
          review('purge'),'danger reportPurge') : null)))
  }
  sheet(w.comparisonReports,el('p','',w.reportScope),el('p','muted',w.reportLegacy),list,
    actions(close(),button(w.refresh, () => comparisonReports(offset),'reportRefresh'),
      offset ? button(w.reportPrevious, () => comparisonReports(offset-16),'reportPrevious') : null,
      page.next_offset === null ? null : button(w.reportNext, () => comparisonReports(page.next_offset),'reportNext')))
}

async function reviewReport(row, action, offset) {
  const phrase = reportPhrase(row,action)
  if (busy || !phrase) return
  const p = await request('reportreview',{id:row.id,action},w.pending)
  const matches = () => reportReviewMatches(p,row,action) && reportPhrase(row,action) === phrase
  async function discard(back) {
    reviewing = false
    await request('cancel',{},null)
    if (back) return comparisonReports(offset)
    reportProblem()
  }
  if (!matches()) return discard(false)
  reviewing = true
  const purge = action === 'purge'
  const caption = action === 'trash' ? w.reportTrash : action === 'restore' ? w.reportRestore :
    row.state === 'purging' ? w.reportFinish : w.reportPurge
  const cancel = button(w.cancel, () => {
    if (!busy && reviewing && cancel.isConnected) return discard(true)
  },'cancelReport')
  const typed = el('input','rename confirmation reportConfirmation')
  typed.autocomplete = 'off'
  typed.spellcheck = false
  async function apply() {
    if (busy || !reviewing || !approve.isConnected || approve.disabled || (purge && typed.value !== phrase)) return
    if (!matches()) return discard(false)
    reviewing = false
    approve.disabled = true
    const receipt = await request('reportapply',{hash:p.hash,confirmation:purge ? typed.value : phrase})
    if (!reportReceiptMatches(receipt,p)) return reportProblem(true)
    const done = success(w.reportOutcomes[action])
    done.classList.add('reportDone')
    sheet(w.comparisonReports,done,fact(w.reportID,row.id),
      actions(button(w.done,dismiss),button(w.comparisonReports, () => comparisonReports(),'reportList')))
  }
  const approve = purge ? button(caption,apply,'danger confirmAction') : primary(caption,apply)
  approve.classList.add('approveReport')
  approve.disabled = purge
  typed.oninput = () => { approve.disabled = typed.value !== phrase }
  sheet(w.reportReview,el('section','reportReview',reportFacts(row),
    purge ? warning(w.reportPermanent) : el('p','',action === 'trash' ? w.reportTrashHint : w.reportRestoreHint),
    el('p','muted',w.reportOnly),
    purge ? el('label','',format('reportConfirm',{phrase}),typed) : null),
    actions(cancel,approve))
  cancel.focus({preventScroll:true})
}

// Only signed job summaries reach this list. Read detailed status on demand.
async function agentJobs(offset = 0) {
  reviewing = false
  const page = await request('jobs', { offset: String(offset) })
  if (!page) return
  sheet(w.agentJobs,
    el('p', 'muted', w.jobsScope),
    button(w.pendingApprovals, () => pendingApprovals(offset), 'link pendingApprovals', 'arrow'),
    button(w.transferUsage, () => transferUsage(offset), 'link transferUsage', 'arrow'),
    el('div', 'jobsPage',
      page.unavailable ? warning(format('jobsHidden', { count: page.unavailable })) : null,
      !page.jobs.length ? el('p', '', w.jobsEmpty) : null,
      ...page.jobs.map((job) => el('section', 'workItem',
        fact(w.jobAction, w.jobActions[job.action] ?? job.action),
        fact(w.status, w.jobStates[job.state] ?? w.unknown),
        fact(w.jobID, job.job_id),
        fact(w.planID, job.plan_id),
        button(w.jobDetails, () => jobDetails(job.plan_id, offset), 'link jobDetails', 'arrow'),
      )),
    ),
    actions(close(), button(w.refresh, () => agentJobs(offset)),
      offset ? button(w.jobLater, () => agentJobs(Math.max(0, offset - 32))) : null,
      page.next_offset == null ? null : button(w.jobEarlier, () => agentJobs(page.next_offset)),
    ),
  )
}

export function transferUsageMatches(report, today = new Date().toISOString().slice(0,10)) {
  const day = report?.utc_day
  if (typeof day !== 'string' || day !== today || !/^\d{4}-\d{2}-\d{2}$/.test(day) ||
      Object.keys(report).length !== 5 || report.limit_bytes !== 50_000_000_000) return false
  const date = new Date(day + 'T00:00:00Z')
  if (!Number.isFinite(date.getTime()) || date.toISOString().slice(0,10) !== day) return false
  const {charged_bytes, reserved_bytes, remaining_bytes} = report
  if (![charged_bytes,reserved_bytes,remaining_bytes].every(n => Number.isSafeInteger(n) && n >= 0)) return false
  const total = charged_bytes + reserved_bytes
  return Number.isSafeInteger(total) && remaining_bytes === Math.max(0, report.limit_bytes - total)
}

function jobByteAmount(count) {
  const exact = count === 1 ? w.usageByte : format('sizeBytes', {count})
  return count < 1000 ? exact : format('usageAmount', {size:bytes(count),exact})
}

async function transferUsage(offset) {
  if (busy) return
  const report = await request('transferusage')
  const controls = actions(close(),
    button(w.agentJobs, () => agentJobs(offset), 'usageBack'),
    button(w.refresh, () => transferUsage(offset), 'usageRefresh'))
  if (!transferUsageMatches(report)) {
    const error = el('p', 'error usageUnavailable', w.usageUnavailable)
    error.role = 'alert'
    return sheet(w.transferUsage, error, controls)
  }
  const row = (key, count) => {
    const item = fact(w[key], jobByteAmount(count))
    item.classList.add(key)
    return item
  }
  sheet(w.transferUsage,
    el('strong', 'usageDay', format('usageDay', {day:report.utc_day})),
    el('p', 'muted', w.usageScope),
    el('section', 'workItem',
      row('usageLimit', report.limit_bytes),
      row('usageCharged', report.charged_bytes),
      row('usageReserved', report.reserved_bytes),
      row('usageRemaining', report.remaining_bytes)),
    el('p', '', w.usageApproval),
    el('p', 'muted', w.usageRollover),
    controls)
}

// Build terminal instructions only for the six scoped agent actions. Never
// accept free-form commands, arguments or caller text from a request record.
export function approvalPageMatches(page, offset) {
  const limit = 32
  if (!Number.isSafeInteger(offset) || offset < 0 || offset % limit ||
      !Array.isArray(page?.approvals) || Object.keys(page).length !== 3 ||
      !Number.isSafeInteger(page.unavailable) || page.unavailable < 0 ||
      page.approvals.length + page.unavailable > limit ||
      (page.next_offset !== null && (!Number.isSafeInteger(page.next_offset) ||
        page.next_offset !== offset + limit))) return false
  const ids = new Set()
  const effects = new Map([
    ['add','costly'], ['save','costly'], ['copy','costly'],
    ['check','change'], ['remove','change'], ['remove.now','permanent'],
  ])
  for (const item of page.approvals) {
    if (typeof item?.plan_id !== 'string' ||
      !/^[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(item.plan_id) ||
      Object.keys(item).length !== 5 || ids.has(item.plan_id) ||
      !effects.has(item.action) || item.effect !== effects.get(item.action) ||
      item.network !== (item.action === 'save') || !Number.isSafeInteger(item.expires_at) ||
      item.expires_at <= 0 || item.expires_at > 8640000000000) return false
    ids.add(item.plan_id)
  }
  return true
}

function pendingSummaryMatches(review, item, now) {
  const valid = row => approvalPageMatches({approvals:[row],next_offset:null,unavailable:0},0)
  return valid(item) && valid(review?.summary) && Object.keys(review).length === 2 &&
    Object.keys(item).every(key => item[key] === review.summary[key]) && now < item.expires_at * 1000
}

export function approvalEstimateMatches(review, item, now = Date.now()) {
  if (!pendingSummaryMatches(review,item,now) || item.action !== 'save') return false
  const e = review.estimate
  const fields = ['created_at','files','missing_count','download_bytes','peak_bytes','recovery_bytes','index_bytes']
  return !!e && Object.keys(e).length === fields.length &&
    fields.every(key => Number.isSafeInteger(e[key]) && e[key] >= 0) &&
    e.files > 0 && e.created_at > 0 && e.created_at * 1000 <= now
}

async function viewCachedEstimate(item, control, back) {
  if (busy || !control.isConnected || !dialog.open || item.action !== 'save') return
  if (Date.now() >= item.expires_at * 1000) return back()
  control.disabled = true
  const review = await request('approvalestimate',{id:item.plan_id},null)
  if (!control.isConnected || !dialog.open) return
  const controls = actions(close(),button(w.pendingApprovals,back,'estimateBack'))
  if (!approvalEstimateMatches(review,item)) {
    return sheet(w.cachedEstimate,warning(w.declineStale),controls)
  }
  const e = review.estimate
  const details = el('section','workItem cachedEstimate',
    fact(w.planID,item.plan_id),
    fact(w.estimateCreated,new Date(e.created_at * 1000).toLocaleString('en-GB')),
    fact(w.expiry,new Date(item.expires_at * 1000).toLocaleString('en-GB')),
    fact(w.downloadSize,jobByteAmount(e.download_bytes)),
    fact(w.peak,jobByteAmount(e.peak_bytes)),
    fact(w.estimateRecovery,jobByteAmount(e.recovery_bytes)),
    fact(w.estimateIndex,jobByteAmount(e.index_bytes)),
    fact(w.fileCount,String(e.files)),fact(w.estimateMissing,String(e.missing_count)))
  sheet(w.cachedEstimate,el('p','',w.estimateHistory),details,controls)
  const timer = setInterval(() => {
    if (!details.isConnected || !dialog.open) return clearInterval(timer)
    if (Date.now() >= item.expires_at * 1000) {
      clearInterval(timer)
      details.replaceWith(warning(w.approvalExpired))
    }
  },1000)
}

export function declineReviewMatches(review, item, now = Date.now()) {
  return pendingSummaryMatches(review,item,now) &&
    typeof review.binding === 'string' && /^[a-f0-9]{64}$/.test(review.binding)
}

export function declineFields(review, item, typed, now = Date.now()) {
  if (!declineReviewMatches(review,item,now) || typed !== item.plan_id) return null
  return {id:item.plan_id,binding:review.binding,typed}
}

function approvalSummary(item) {
  return el('div','approvalSummary',
    el('strong', '', w.jobActions[item.action]), fact(w.planID,item.plan_id),
    item.effect === 'permanent' ? warning(w.approvalEffects.permanent) :
      el('p', '', w.approvalEffects[item.effect]),
    item.network ? warning(w.approvalOnline) : el('p', 'muted', w.approvalOffline),
    fact(w.expiry, new Date(item.expires_at * 1000).toLocaleString('en-GB')))
}

async function reviewDecline(item, back) {
  if (busy) return
  if (Date.now() >= item.expires_at * 1000) return back()
  const p = await request('declinereview',{id:item.plan_id},w.pending)
  if (p === undefined) return
  async function discard(stale) {
    reviewing = false
    await request('cancel',{},null)
    if (stale) return sheet(w.pendingApprovals, warning(w.declineStale),
      actions(close(),button(w.refresh,back,'declineList')))
    return back()
  }
  if (!declineReviewMatches(p,item)) return discard(true)
  reviewing = true
  const typed = el('input','rename confirmation declineID')
  typed.autocomplete = 'off'
  typed.spellcheck = false
  const cancel = button(w.cancel, () => {
    if (!busy && reviewing && cancel.isConnected) return discard(false)
  },'cancelDecline')
  const confirm = button(w.declineRequest, async () => {
    if (busy || !reviewing || !confirm.isConnected || confirm.disabled) return
    const fields = declineFields(p,item,typed.value)
    if (!fields) return discard(true)
    confirm.disabled = true
    reviewing = false
    const result = await request('decline',fields)
    if (result === undefined) return
    if (result !== true) return sheet(w.pendingApprovals,warning(w.declineUncertain),
      actions(close(),button(w.refresh,back,'declineList')))
    const receipt = success(w.declinedRequest)
    receipt.classList.add('declinedRequest')
    sheet(w.pendingApprovals,receipt,fact(w.planID,item.plan_id),
      actions(button(w.done,dismiss),button(w.pendingApprovals,back,'declineList')))
  },'danger confirmAction confirmDecline')
  confirm.disabled = true
  typed.oninput = () => { confirm.disabled = !declineFields(p,item,typed.value) }
  sheet(w.declineReview,el('section','declineReview',
    el('p','',w.declineScope),approvalSummary(item),
    el('label','',w.declineType,typed)),actions(cancel,confirm))
  expireReview(confirm,item.expires_at)
  cancel.focus({preventScroll:true})
}

async function pendingApprovals(jobsOffset, offset = 0) {
  reviewing = false
  const page = await request('approvals', { offset: String(offset) })
  if (page === undefined) return
  if (!approvalPageMatches(page, offset)) return problem('CHECK_INCOMPLETE')
  const list = el('div', 'approvalsPage',
    page.unavailable ? warning(format('approvalsHidden', { count: page.unavailable })) : null,
    !page.approvals.length ? el('p', 'approvalsEmpty', w.approvalsEmpty) : null)
  const deadlines = new Map()
  for (const item of page.approvals) {
    const until = item.expires_at * 1000
    const instruction = el('pre', 'approvalCommand', 'rlq approve ' + item.plan_id)
    const decline = button(w.declineRequest, () => {
      if (decline.isConnected) return reviewDecline(item, () => pendingApprovals(jobsOffset,offset))
    },'danger declineRequest')
    const estimate = item.action === 'save' ? button(w.viewCachedEstimate,
      () => viewCachedEstimate(item,estimate,() => pendingApprovals(jobsOffset,offset)),
      'viewCachedEstimate') : null
    const controls = el('div','',instruction,el('div','driveChoices',estimate,decline))
    deadlines.set(controls, until)
    list.append(el('section', 'workItem approvalItem',approvalSummary(item),controls))
  }
  const expire = () => {
    for (const [node, until] of deadlines) if (Date.now() >= until) {
      node.replaceWith(el('p', 'muted', w.approvalExpired))
      deadlines.delete(node)
    }
  }
  expire()
  if (deadlines.size) {
    const timer = setInterval(() => {
      if (!dialog.open || !list.isConnected || !deadlines.size) return clearInterval(timer)
      expire()
    }, 1000)
  }
  const show = next => pendingApprovals(jobsOffset, next)
  sheet(w.pendingApprovals,
    el('p', '', w.approvalsScope), el('p', 'muted', w.approvalsTerminal), list,
    actions(close(), button(w.agentJobs, () => agentJobs(jobsOffset), 'approvalsBack'),
      button(w.refresh, () => show(offset), 'approvalsRefresh'),
      offset ? button(w.approvalsNewer, () => show(offset - 32)) : null,
      page.next_offset == null ? null : button(w.approvalsOlder, () => show(page.next_offset))))
}

async function jobDetails(plan, offset) {
  reviewing = false
  const job = await request('job', { plan })
  if (!job) return
  reviewing = true
  const refresh = () => jobDetails(plan, offset)
  const canStop = job.state === 'preflight' ||
    (job.state === 'applying' && job.total_bytes > 0 && job.phase !== 'sealing')
  const info = el('section', 'jobInfo',
    fact(w.jobCaller, job.caller),
    fact(w.jobAction, w.jobActions[job.action] ?? job.action),
    fact(w.planID, job.plan_id),
    fact(w.jobID, job.job_id),
    fact(w.status, w.jobStates[job.state] ?? w.unknown),
    job.phase ? fact(w.jobPhase, w.jobPhases[job.phase] ?? w.unknown) : null,
    job.total_bytes ? fact(w.jobPlanned, bytes(job.total_bytes)) : null,
    job.completed_bytes == null ? null : fact(w.jobTransferred, bytes(job.completed_bytes)),
    job.state === 'needs_review' ? warning(w.jobReview) : null,
  )
  function confirmStop() {
    const field = el('input', 'rename confirmation')
    field.autocomplete = 'off'
    field.spellcheck = false
    const stop = button(w.stopJob, async () => {
      if (busy || !stop.isConnected || field.value !== job.job_id) return
      reviewing = false
      stop.disabled = true
      const result = await request('stopjob', { confirmation: field.value })
      if (result) await refresh()
    }, 'danger confirmAction')
    stop.disabled = true
    field.oninput = () => { stop.disabled = field.value !== job.job_id }
    sheet(w.stopJob, info, warning(w.stopJobHint),
      el('label', '', w.typeStopJob, field), actions(button(w.cancel, refresh), stop))
    field.focus()
  }
  sheet(w.jobDetails, info, actions(close(),
    button(w.back, () => agentJobs(offset)), button(w.refresh, refresh, 'jobRefresh'),
    canStop ? button(w.stopJob, confirmStop, 'danger stopJob') : null))
}
