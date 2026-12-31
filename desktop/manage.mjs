// Use registered IDs only. The worker resolves paths and retains each single-use review.
function manageDrive(d) {
  const review = (op) => managementReview(op, d)
  const connected = d.free != null
  const current = d === active
  sheet(
    label(d),
    fact(w.id, d.id),
    fact(w.location, d.path),
    d.trashed ? warning(d.purging ? w.purging : w.trashedHint) : null,
    el(
      'div',
      'driveChoices',
      !d.trashed ? button(w.driveHistory, () => driveHistory(d), 'driveHistory', 'restore') : null,
      !d.trashed && connected
        ? button(w.runtimeInventory, () => runtimeInventory(d), 'runtimeInventory', 'layers')
        : null,
      connected && !d.trashed ? button(w.helpers, () => helpers(d), 'helpers', 'layers') : null,
      !d.trashed && connected ? button(w.recoveryKits, () => recoveryKits(d), 'recoveryKits', 'layers') : null,
      !d.trashed && connected ? button(w.connectClient, () => connectClient(d), 'connectClient', 'arrow') : null,
      !d.trashed && connected ? button(w.clientDisclosure, () => clientDisclosure(d), 'clientDisclosure', 'arrow') : null,
      !d.trashed && connected && !current
        ? button(
            w.openManage,
            async () => {
              await reload(d.id, 'drives')
              if (active?.id === d.id) manageDrive(active)
            },
            '',
            'drive',
          )
        : null,
      current && connected && collection.models.length
        ? button(w.backupAll, () => destinations(null), 'backupAll', 'layers')
        : null,
      current && connected && collection.models.length
        ? button(w.verifyAll, () => destinations(null, 'verify'), 'verifyAll', 'check')
        : null,
      current && connected && collection.models.length
        ? button(w.fitAll, () => memoryReview(), 'fitAll', 'layers')
        : null,
      current && connected && (collection.models.length || collection.capacity_saved)
        ? button(w.fitSettings, fitSettings, 'fitSettings', 'layers')
        : null,
      current && connected && collection.models.length
        ? button(w.drill, drillReview, 'drill', 'check')
        : null,
      current && collection.organizer
        ? button(w.rename, () => editLabel(), 'renameDrive', 'edit')
        : null,
      current
        ? button(
            d.default ? w.clearDefault : w.setDefault,
            () => review('defaultvault'),
            '',
            'check',
          )
        : null,
      current
        ? button(w.modelTrash + ' · ' + collection.trash.length, modelTrash, 'openTrash', 'layers')
        : null,
      !d.trashed && d.default ? el('p', 'muted', w.defaultHint) : null,
      !d.trashed && !d.default
        ? button(w.forget, () => review('forget'), 'forget', 'disconnect')
        : null,
      !d.trashed && !d.default && connected
        ? button(w.toTrash, () => review('trashvault'), 'danger trashVault', 'trash')
        : null,
      d.trashed && !d.purging
        ? button(w.restoreVault, () => review('restorevault'), 'restoreVault', 'restore')
        : null,
      d.trashed ? button(w.erase, () => review('purgevault'), 'danger purgeVault', 'trash') : null,
    ),
    actions(close()),
  )
}
function editLabel(m) {
  const input = el('input', 'rename')
  input.maxLength = 48
  input.autocomplete = 'off'
  input.value = m ? m.name : label(active)
  const change = m
    ? { change: 'label_model', content: m.content_id }
    : { change: 'label_vault', vault: active.id }
  const save = async (name) => {
    const result = await request('organize', {
      ...change,
      name,
      revision: collection.organizer.revision,
    })
    if (result) await reload(active.id)
  }
  const apply = primary(w.rename, () => save(input.value.trim()))
  input.oninput = () => {
    apply.disabled = !input.value.trim()
  }
  input.onkeydown = (e) => {
    if (e.key === 'Enter' && !e.isComposing) apply.click()
  }
  sheet(
    w.rename,
    el('label', '', w.displayName, input),
    el('p', 'muted', m ? w.aliasModel : w.aliasDrive),
    fact(w.originalName, m ? m.originalName : active.label || active.id),
    actions(
      close(),
      button(w.resetName, () => save(''), 'link'),
      apply,
    ),
  )
  input.select()
}
function modelTrash() {
  sheet(
    w.modelTrash,
    el('p', 'muted', w.trashedHint),
    collection.trash.length ? null : el('p', '', w.emptyTrashHint),
    ...collection.trash.map((m) =>
      el(
        'article',
        'option',
        el('strong', '', safe(m.name)),
        fact(w.identity, m.id),
        fact(w.size, bytes(m.total_bytes)),
        actions(
          button(w.restoreModel, () => managementReview('restore', active, m), 'restoreModel'),
          button(w.erase, () => managementReview('purge', active, m), 'danger purgeModel'),
        ),
      ),
    ),
    actions(close()),
  )
}
function unfinishedWork() {
  const entries = el('div', '')
  for (const model of collection.interrupted_deletions) {
    entries.append(el('section', 'workItem deletionHint',
      el('h3', '', w.work_delete),
      fact(w.identity, model),
      el('p', 'muted', w.deletionHint),
      button(w.reviewDeletion, () => finishDeletion(active, model), 'reviewDeletion'),
    ))
  }
  for (const { operation_id, action } of collection.unfinished) {
    const item = el(
      'section', 'workItem',
      el('h3', '', w['work_' + action] || w.unfinished),
      fact(w.jobID, operation_id),
      el('p', 'muted', w['next_' + action] || w.again),
    )
    if (action === 'staging') {
      item.append(button(w.checkCleanup, () =>
        managementReview('discardrepair', active, null, { job: operation_id }), 'checkCleanup'))
    }
    entries.append(item)
  }
  const shortcut = collection.unfinished.some(item => item.action === 'download')
    ? button(w.savedHub, openSavedHub, 'link savedHubWork') : null
  sheet(w.unfinished, fact(w.drive, driveInfo(active)), warning(w.history), shortcut, entries, actions(close()))
}
// A folder name alone never establishes an eligible deletion. The worker
// must rederive the selection and bind the model to the current vault.
export function deletionReviewKind(plan, vault, model) {
  if (!model || !vault || plan?.vault_id !== vault || plan.input?.action !== 'finish_deletion' ||
      plan.input.model !== model || plan.caller !== 'desktop' || plan.permanent !== true ||
      plan.offline !== true || plan.network !== false || plan.execution !== false ||
      plan.disclosure !== false || plan.trust_change !== false || !Array.isArray(plan.files)) return null
  if (plan.destination === 'RELIQUARY_HOME/drives.json')
    return plan.files.length ? null : 'record'
  const match = /^VAULT\/\.reliquary\/staging\/delete-([a-f0-9-]{36})-([a-f0-9-]{36})$/.exec(plan.destination)
  if (match?.[2] !== model) return null
  return plan.files.length ? 'files' : 'folder'
}

async function finishDeletion(drive, model) {
  const p = await request('finishdeletion', { model }, w.pending)
  if (!p) return
  const kind = deletionReviewKind(p, drive.id, model)
  if (!kind || drive !== active) {
    await request('cancel', {}, null)
    return problem('PLAN_CHANGED')
  }
  reviewing = true
  const record = kind === 'record'
  const title = record ? w.clearDeletion : w.finishDeletion
  const input = el('input', 'rename confirmation')
  input.autocomplete = 'off'
  input.spellcheck = false
  const apply = button(title, async () => {
    if (busy || !apply.isConnected || input.value !== model) return
    apply.disabled = true
    reviewing = false
    const out = await request('approve', { hash: p.plan_hash, confirmation: input.value })
    if (!out) return
    sheet(w.managementDone, success(title), fact(w.identity, model), fact(w.receipt, out.operation_id),
      actions(button(w.done, dismiss)))
    afterReceipt = () => reload(drive.id, page)
  }, 'danger confirmAction')
  apply.disabled = true
  input.oninput = () => { apply.disabled = input.value !== model }
  function show(start) {
    const files = p.files.slice(start, start + 32)
    const end = start + files.length
    sheet(title,
      fact(w.drive, driveInfo(drive)),
      fact(w.identity, model),
      fact(w.destination, p.destination),
      warning(w['deletion_' + kind]),
      files.length ? fact(w.fileCount, format('savedRange', { start: start + 1, end, total: p.files.length })) : null,
      ...files.map((f) => el('section', 'workItem deletionFile',
        fact(w.name, f.path), fact(w.size, bytes(f.size)), fact(w.checksum, f.sha256))),
      p.files.length > 32 ? actions(
        start ? button(w.savedPrevious, () => show(start - 32)) : null,
        end < p.files.length ? button(w.savedNext, () => show(end)) : null,
      ) : null,
      raw(w.technical, p),
      el('label', '', record ? w.typeClearDeletion : w.typeModel, input),
      actions(button(w.cancel, dismiss), apply),
    )
  }
  show(0)
}

const chatID = id => typeof id === 'string' && /^[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(id)
const chatDigest = value => typeof value === 'string' && /^[a-f0-9]{64}$/.test(value)
const chatSummary = row => chatID(row?.id) && typeof row.partial === 'boolean' &&
  Number.isSafeInteger(row.size) && row.size >= 0 && row.size <= 2097152 &&
  chatDigest(row.sha256) && Object.keys(row).length === 4

export function savedChatRows(data) {
  if (!Array.isArray(data?.chats) || Object.keys(data).length !== 1 || data.chats.length > 4096) return null
  const ids = new Set()
  for (const row of data.chats) {
    if (!chatSummary(row) || ids.has(row.id)) return null
    ids.add(row.id)
  }
  return data.chats.slice().sort((a,b) => a.id > b.id ? -1 : a.id < b.id ? 1 : 0)
}

export function chatLocationFields(row) {
  return chatSummary(row) && !row.partial && row.size > 0 ? {chat:row.id,digest:row.sha256} : null
}

function chatFinder(row) {
  const fields = chatLocationFields(row)
  if (!fields) return null
  const notice = el('div','muted')
  notice.role = 'status'
  const reveal = button(w.reportReveal, async () => {
    if (busy || reviewing || !dialog.open || !reveal.isConnected || reveal.disabled) return
    reveal.disabled = true
    notice.className = 'muted'
    notice.textContent = ''
    const result = await request('chatlocation',fields,null)
    if (!dialog.open || !reveal.isConnected) return
    if (typeof result !== 'boolean') return problem('CHECK_INCOMPLETE')
    const status = result ? 'chatRevealed' : 'reportRevealCancelled'
    notice.classList.add(status)
    notice.textContent = w[status]
    reveal.disabled = false
    reveal.focus({preventScroll:true})
  },'revealSavedChat')
  reveal.setAttribute('aria-label',w.reportReveal + ' · ' + row.id)
  return el('div','driveChoices',reveal,notice)
}

export function chatRemovalMatches(plan, row, now = Math.floor(Date.now()/1000)) {
  if (!chatSummary(row) || plan?.version !== 1 || plan.caller !== 'desktop' ||
      plan.vault_id !== null || plan.destination !== 'RELIQUARY_HOME/chat-history' ||
      plan.input?.action !== 'remove_chat' || plan.input.chat !== row.id || plan.input.partial !== row.partial ||
      Object.keys(plan.input).length !== 3 || plan.effect !== 'permanent' || plan.permanent !== true ||
      plan.offline !== true || plan.network !== false || plan.execution !== false ||
      plan.disclosure !== false || plan.trust_change !== false || plan.download_bytes !== 0 ||
      plan.copy_bytes !== 0 || plan.peak_bytes !== 0 || !chatID(plan.plan_id) || plan.plan_id === row.id ||
      ![plan.private_context,plan.baseline,plan.plan_hash].every(chatDigest) ||
      ![plan.created_at,plan.expires_at,now].every(Number.isSafeInteger) ||
      plan.expires_at - plan.created_at !== 1800 || now < plan.created_at || now >= plan.expires_at ||
      !Array.isArray(plan.files) || plan.files.length !== 1) return false
  // Reject other effects, including batch operations, without showing raw plans.
  const keys = ['version','plan_id','created_at','expires_at','caller','private_context','input','destination',
    'vault_id','device','directory','baseline','effect','offline','network','execution','disclosure','trust_change',
    'permanent','download_bytes','copy_bytes','peak_bytes','free_bytes','files','plan_hash']
  const [file] = plan.files
  return Object.keys(plan).length === keys.length && keys.every(key => Object.hasOwn(plan,key)) &&
    [plan.device,plan.directory,plan.free_bytes].every(n => Number.isInteger(n) && n >= 0) &&
    file?.path === 'chat-' + row.id + (row.partial ? '.partial' : '.json') &&
    Object.keys(file).length === 3 && file.size === row.size && file.sha256 === row.sha256
}

export function chatRemovalReceipt(out, plan) {
  return out?.removed === 1 && chatID(out.operation_id) && out.operation_id === plan?.plan_id &&
    Object.keys(out).length === 2
}

function chatDetails(row) {
  const time = parseInt(row.id.slice(0,13).replace('-',''),16)
  return el('div','',el('strong','',row.partial ? w.savedChatPartial : w.savedChatComplete),
    fact(w.savedChatTime,new Date(time).toLocaleString('en-GB')),
    fact(w.savedChatID,row.id),fact(w.size,bytes(row.size)))
}

function savedChatsButton() {
  return button(w.reviewSavedChats, reviewSavedChats, 'reviewSavedChats', 'layers')
}

async function reviewSavedChats() {
  if (busy || reviewing) return
  const result = await request('savedchats',{},w.pending)
  if (result === undefined) return
  const rows = savedChatRows(result)
  if (!rows) return problem('CHECK_INCOMPLETE')
  const limit = 10
  function show(start) {
    const visible = rows.slice(start,start+limit)
    const end = start + visible.length
    const entries = visible.map(row => {
      const review = button(w.reviewRemoveChat, () => {
        if (!busy && !reviewing && review.isConnected) return reviewRemoveChat(row)
      },'reviewRemoveChat','trash')
      review.setAttribute('aria-label',w.reviewRemoveChat + ' · ' + row.id)
      return el('section','workItem savedChat',chatDetails(row),actions(chatFinder(row),review))
    })
    sheet(w.reviewSavedChats, rows.length ? el('p','muted',w.savedChatsScope) :
      el('p','savedChatsEmpty',w.savedChatsEmpty),
      rows.length ? el('p','',format('savedRange',{start:start+1,end,total:rows.length})) : null,
      ...entries, actions(button(w.back,localData),
        start ? button(w.savedPrevious,()=>show(start-limit),'savedChatsPrevious') : null,
        end < rows.length ? button(w.savedNext,()=>show(end),'savedChatsNext') : null, close()))
  }
  show(0)
}

async function reviewRemoveChat(row) {
  const p = await request('removechat',{chat:row.id,digest:row.sha256,kind:row.partial?'partial':'saved'},w.pending)
  if (p === undefined) return
  async function reject() {
    reviewing = false
    await request('cancel',{},null)
    problem('PLAN_CHANGED')
  }
  if (!chatRemovalMatches(p,row)) return reject()
  reviewing = true
  const typed = el('input','rename confirmation removeChatID')
  typed.autocomplete = 'off'
  typed.spellcheck = false
  const cancel = button(w.cancel,dismiss,'cancelRemoveChat')
  const apply = button(w.removeChat,async () => {
    if (busy || !reviewing || !apply.isConnected || apply.disabled || typed.value !== row.id) return
    if (!chatRemovalMatches(p,row)) return reject()
    reviewing = false
    apply.disabled = true
    const out = await request('approve',{hash:p.plan_hash,confirmation:typed.value})
    if (out === undefined) return
    if (!chatRemovalReceipt(out,p))
      return sheet(w.localData,warning(w.removeChatUncertain),actions(close(),savedChatsButton()))
    const done = success(w.removedChat)
    done.classList.add('removedChat')
    sheet(w.localData,done,fact(w.savedChatID,row.id),fact(w.receipt,out.operation_id),
      actions(button(w.done,dismiss),savedChatsButton()))
  },'danger confirmAction confirmRemoveChat')
  apply.disabled = true
  typed.oninput = () => { apply.disabled = typed.value !== row.id || !chatRemovalMatches(p,row) }
  sheet(w.removeChat,el('section','removeChatReview',chatDetails(row),fact(w.checksum,row.sha256),
    warning(w.removeChatDanger),el('label','',w.typeSingleChat,typed)),actions(cancel,apply))
  cancel.focus({preventScroll:true})
  expireReview(apply,p.expires_at)
}

function localData() {
  sheet(
    w.localData,
    el('p', 'muted', w.chatScope),
    actions(
      close(),
      savedChatsButton(),
      button(w.clearChats, () => managementReview('clearchats'), 'danger'),
    ),
  )
}
async function managementReview(op, d, m, extra = {}) {
  const chats = op === 'clearchats'
  const cleanup = op === 'discardrepair'
  const fields = m
    ? { model: m.id }
    : op === 'defaultvault'
      ? { choice: d.default ? 'none' : 'current' }
      : chats || cleanup || extra.repo
        ? {}
        : { drive: d.id }
  const p = await request(op, { ...fields, ...extra }, w.pending)
  if (!p) return
  reviewing = true
  const [title, note] = {
    discardrepair: [w.discardRepair, p.files.length ? w.repairCleanup : w.emptyCleanup],
    clearchats: [w.clearChats, w.chatDanger],
    wish: [w.addWish, w.wishHint],
    updatewish: [extra.replacement ? w.edit : w.remove, w.wishHint],
    priority: [m?.high_priority ? w.normalPriority : w.highPriority, w.settingHint],
    copies: [w.setGoal, w.settingHint],
    remove: [w.toTrash, w.moveModelHint],
    restore: [w.restoreModel, w.restoreHint],
    purge: [w.erase, w.eraseModelHint],
    trashvault: [w.toTrash, w.moveVaultHint],
    restorevault: [w.restoreVault, w.restoreHint],
    purgevault: [
      w.erase,
      p.destination === 'RELIQUARY_HOME/drives.json' ? w.vaultRemoved : w.eraseVaultHint,
    ],
    forget: [w.forget, w.forgetHint],
    defaultvault: [d?.default ? w.clearDefault : w.setDefault, w.defaultReview],
  }[op]
  const target = chats ? p.plan_id : cleanup ? extra.job : (m?.id ?? d.id)
  const input = el('input', 'rename confirmation')
  input.autocomplete = 'off'
  input.spellcheck = false
  const apply = button(
    title,
    async () => {
      if (p.permanent && input.value !== target) return
      reviewing = false
      const out = await request('approve', {
        hash: p.plan_hash,
        ...(p.permanent ? { confirmation: input.value } : {}),
      })
      if (!out) return
      sheet(
        w.managementDone,
        success(title),
        fact(w.id, target),
        fact(w.receipt, out.operation_id),
        actions(button(w.done, dismiss)),
      )
      afterReceipt = () => {
        if (extra.repo) return reload(d.id, 'sources')
        if (cleanup) return reload(d.id, page)
        return reload(m ? d.id : chats ? active?.id : undefined, m ? 'models' : 'drives')
      }
    },
    p.permanent ? 'danger confirmAction' : 'primary confirmAction',
  )
  apply.disabled = p.permanent
  input.oninput = () => {
    apply.disabled = input.value !== target
  }
  const files = Object.entries(p.vault_contents ?? {})
  sheet(
    title,
    chats ? fact(w.fileCount, p.files.length) : fact(w.drive, driveInfo(d)),
    extra.repo ? fact(w.repository, extra.repo) : null,
    extra.replacement ? fact(w.newRepository, extra.replacement) : null,
    op === 'copies' ? fact(w.goal, extra.count ?? w.defaultGoal) : null,
    m ? fact(w.name, m.name) : null,
    m?.originalName && m.originalName !== m.name ? fact(w.originalName, m.originalName) : null,
    m ? fact(w.size, bytes(m.total_bytes)) : null,
    files.length
      ? fact(w.fileCount, files.length + ' · ' + bytes(files.reduce((n, [, v]) => n + v, 0)))
      : null,
    fact(w.destination, p.destination),
    warning(note),
    files.length ? raw(w.reviewFiles, p.vault_contents) : null,
    raw(w.technical, p),
    cleanup ? fact(w.fileCount, p.files.length) : null,
    ...(cleanup ? p.files.map((file) => el('section', 'workItem',
      fact(w.name, file.path), fact(w.size, bytes(file.size)), fact(w.checksum, file.sha256),
    )) : []),
    fact(chats ? w.confirmationId : cleanup ? w.jobID : m ? w.identity : w.id, target),
    p.permanent ? el('label', '', chats ? w.typeChat : cleanup ? w.typeJob : m ? w.typeModel : w.typeVault, input) : null,
    actions(button(w.cancel, dismiss), apply),
  )
}

function modelSettings(m) {
  const count = el('input', 'rename')
  count.type = 'number'
  count.min = '1'
  count.max = '4294967295'
  count.placeholder = w.defaultGoal
  count.value = m.copy_goal ?? ''
  const save = primary(w.setGoal, () => {
    if (!count.reportValidity()) return
    managementReview('copies', active, m, count.value ? { count: count.value } : {})
  })
  sheet(
    w.modelSettings,
    fact(w.name, m.name),
    el('p', 'muted', w.settingHint),
    button(
      m.high_priority ? w.normalPriority : w.highPriority,
      () => managementReview('priority', active, m, { level: m.high_priority ? 'normal' : 'high' }),
      'link',
    ),
    el('label', '', w.goal, count),
    actions(close(), save),
  )
}
function wishes() {
  sheet(
    w.wishes,
    el('p', 'muted', w.wishHint),
    ...collection.wishes.map((repo) =>
      el(
        'div',
        '',
        el('strong', '', safe(repo)),
        actions(
          !offline && sourceIntent(repo)?.repo === repo
            ? button(w.openRepo, () => repository(sourceIntent(repo)), 'link')
            : null,
          button(w.edit, () => editWish(repo), 'link'),
          button(w.remove, () => managementReview('updatewish', active, null, { repo }), 'danger'),
        ),
      ),
    ),
    actions(
      close(),
      primary(w.addWish, () => editWish()),
    ),
  )
}
function editWish(repo) {
  const input = el('input', 'rename')
  input.placeholder = w.repoExample
  input.value = repo ?? ''
  const error = el('div', 'error')
  error.role = 'alert'
  const next = primary(repo ? w.edit : w.addWish, () => {
    const value = input.value.trim()
    if (sourceIntent(value)?.repo !== value || collection.wishes.includes(value)) {
      error.textContent = w.wishInvalid
      input.focus()
      return
    }
    managementReview(
      repo ? 'updatewish' : 'wish',
      active,
      null,
      repo ? { repo, replacement: value } : { repo: value },
    )
  })
  sheet(
    w.wishes,
    el('label', '', w.repository, input),
    error,
    actions(button(w.cancel, wishes), next),
  )
  input.select()
}
