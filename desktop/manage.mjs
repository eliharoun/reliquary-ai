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
  sheet(w.unfinished, fact(w.drive, driveInfo(active)), warning(w.history), entries, actions(close()))
}
function localData() {
  sheet(
    w.localData,
    el('p', 'muted', w.chatScope),
    actions(
      close(),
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
