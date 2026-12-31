// Native pickers supply paths. Only the worker holds the parsed pack and approval plan.
function starterPacks() {
  sheet(w.starterPacks,
    el('p', '', w.packHint),
    fact(w.drive, driveInfo(active)),
    el('div', 'driveChoices',
      button(w.openPack, openPack, 'openPack'),
      button(w.exportPack, exportPack, 'exportPack'),
    ),
    el('p', 'muted', w.packExportHint),
    actions(close()),
  )
}

async function openPack() {
  const pack = await request('openpack', {}, null)
  if (!pack) return
  reviewing = true
  const check = (index) => {
    const b = index
      ? button(w.reviewEntry, () => reviewPack([pack.models[Number(index)-1]], index), 'link')
      : primary(w.reviewAllPack, () => reviewPack(pack.models))
    if (!index) b.classList.add('reviewPack')
    b.disabled = offline
    return b
  }
  sheet(w.openPack,
    el('h3', '', safe(pack.name)),
    el('p', '', safe(pack.description)),
    fact(w.drive, driveInfo(active)),
    warning(offline ? w.offlineSources : w.packContact),
    ...pack.models.map((m, i) => el('section', 'workItem packEntry',
      el('strong', '', safe(m.repo)),
      fact(w.revision, m.revision),
      fact(w.variant, m.variant),
      m.notes ? el('p', '', safe(m.notes)) : null,
      raw(w.files, m.files),
      pack.models.length > 1 ? check(String(i + 1)) : null,
    )),
    actions(button(w.cancel, dismiss), check()),
  )
}

async function exportPack() {
  if (!(await request('choose', {}, null))) return
  const p = await request('packexport', {}, w.pending)
  if (!p) return
  reviewing = true
  const approve = primary(w.exportPack, async () => {
    if (busy || !approve.isConnected) return
    reviewing = false
    const out = await request('approve', { hash: p.plan_hash, confirmation: p.destination })
    if (!out) return
    sheet(w.exportPack, success(w.packWritten), fact(w.destination, p.destination),
      fact(w.receipt, out.operation_id), actions(close()))
  })
  sheet(w.exportPack,
    fact(w.drive, driveInfo(active)),
    fact(w.destination, p.destination),
    fact(w.bytes, bytes(p.copy_bytes)),
    warning(w.packShare),
    fact(w.expiry, new Date(p.expires_at * 1000).toLocaleString('en-GB')),
    actions(button(w.cancel, dismiss), approve),
  )
  expireReview(approve, p.expires_at)
}

async function reviewPack(models, index) {
  if (busy || !reviewing || offline) return
  const drive = active
  reviewing = false
  const p = await request('reviewpack', index ? { index } : {}, w.pending)
  if (p) reviewGroup(p,drive,models)
}

async function reviewFamily(drive, family) {
  if (busy || reviewing || offline || drive !== active || !drives.includes(drive)) return
  const p = await request('reviewfamily', {drive:drive.id,alias:family.alias,variant:family.variant}, w.pending)
  if (p) reviewGroup(p,drive,family.models,family)
}

function reviewGroup(p,drive,models,family) {
  const valid = () => !offline && drive === active && drives.includes(drive) &&
    p.created_at <= Date.now()/1000 && Date.now()/1000 < p.expires_at &&
    (family ? familyReviewMatches(p,drive,family) : packReviewMatches(p,drive,models))
  const changed = async () => {
    await request('cancel', {}, null)
    problem('PLAN_CHANGED')
  }
  if (!valid()) return changed()
  reviewing = true
  const entries = p.remote ? [p.remote] : p.pack_items
  const approve = primary(format(entries.every((e) => e.reuse) ? 'reuseOn' : 'downloadTo',
    { drive: label(active) }), async () => {
    if (busy || !reviewing || !approve.isConnected || approve.disabled) return
    reviewing = false
    if (!valid()) return changed()
    sequence = -1
    operation = { id: p.plan_id, online: true, packCount: entries.length, family: !!family }
    const out = await request('approve', { hash: p.plan_hash }, w.downloading)
    const retained = operation.retained
    operation = null
    if (!out) return
    if (!packReceiptMatches(out,p,drive,models,family)) return problem('CHECK_INCOMPLETE')
    const finish = () => reload(drive.id, 'models')
    const savedEntry = (entry, i) => {
      if (!family && entries.length === 1) return el('p', 'workItem', safe(entry.source_url))
      const id = out.model_ids[i]
      const open = provider => reload(drive.id, 'models', id, undefined, copy => {
        const state = savedPackState(active,drives,p,out,models,i,collection,copy,family)
        if (!state) return problem('PLAN_CHANGED')
        return provider ? openSavedProvider(copy,state) : details(copy)
      })
      const choice = (title, style, provider) => {
        const b = receiptNext(title, style, finish, () => open(provider), button)
        b.setAttribute('aria-label', [title, safe(models[i].repo), safe(entry.variant), id].join(' · '))
        return b
      }
      return el('section',family ? 'workItem savedFamilyEntry' : 'workItem savedPackEntry',
        fact(w.source, entry.source_url), fact(w.variant, entry.variant), fact(w.identity, id),
        entry.reuse ? success(w.reusing) : null,
        el('div','driveChoices', choice(w.openSaved, 'openSaved', false),
          savedProviderWeight(models[i],entry) ? choice(w.providerCheck, 'savedProvider', true) : null))
    }
    sheet(family ? w['edition_'+family.variant] : w.starterPacks, success(format('savedOk', { drive: label(drive) })),
      fact(w.receipt, out.operation_id),
      ...entries.map(savedEntry),
      retained ? warning(retained) : null,
      raw(w.technical, out), savedRuntimeOffer(drive,p,out,finish),
      actions(button(w.done, dismiss),
        !family && entries.length === 1 ? openSavedButton(drive.id,out.model_id,finish) : null,
        savedProviderButton(drive,p,out,finish)))
    afterReceipt = finish
  })
  approve.classList.add(family ? 'approveFamily' : 'approvePack')
  sheet(w.reviewDownload,
    fact(w.drive, driveInfo(active)),
    fact(w.downloadSize, bytes(p.download_bytes)),
    fact(w.peak, bytes(p.peak_bytes)),
    fact(w.available, bytes(p.free_bytes)),
    el('p', 'muted', w.reserve),
    family ? fact(w.variant,w['edition_'+family.variant]) : null,
    entries.length > 1 ? warning(family ? w.editionPartial : w.packPartial) : null,
    ...entries.map((r, i) => el('section', 'workItem',
      fact(w.source, r.source_url),
      family ? fact(w.uploader,r.uploader) : null,
      fact(w.revision, r.revision),
      fact(w.variant, r.variant),
      fact(w.licence, r.licence || w.unknown),
      el('p', 'muted', safe(r.licence_review.summary)),
      r.reuse ? success(w.reusing) : fact(w.downloadSize, bytes(r.bytes)),
      r.missing.length ? warning(w.incompleteSource + ' ' + safe(r.missing.join(', '))) : null,
      raw(w.files, family ? r.selected : p.remote ? p.input.expected : p.input.pack.models[i].files),
    )),
    raw(w.technical, p),
    fact(w.expiry, new Date(p.expires_at * 1000).toLocaleString('en-GB')),
    actions(button(w.cancel, dismiss, family ? 'cancelFamily' : ''), approve),
  )
  expireReview(approve, p.expires_at)
}

function interruptedPack(reply, total, family) {
  sheet(w.failed,
    warning(reply.sealed.length === total ? w.packReceiptFailed : family ? w.editionPartial : w.packPartial),
    el('p', '', w[reply.error] || w.wrong),
    el('p', 'muted', safe(reply.error)),
    el('h3', '', w.packKept),
    ...reply.sealed.map((url) => el('p', 'workItem', safe(url))),
    actions(button(w.done, dismiss)),
  )
  afterReceipt = () => reload(active.id, 'models')
}
