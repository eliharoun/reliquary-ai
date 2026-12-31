// Bundled with library.mjs and the trusted local assets by Host.swift.
const w = words
for (const [key, path] of Object.entries({
  trash: 'M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7M14 10v7',
  restore: 'M3 4v6h6M3.5 10A9 9 0 1 1 6 19M12 7v5l3 2',
  edit: 'M15 5l4 4M4 16L17 3a2 2 0 0 1 3 3L7 19l-4 1z',
  disconnect: 'M10 4H4v16h6M9 12h12m-5-5 5 5-5 5',
}))
  assets.icons[key] =
    `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="${path}"/></svg>`
assets.icons.star =
  '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linejoin="round" stroke-width="1.8"><path d="m12 2.8 3 6.1 6.7 1-4.85 4.7 1.15 6.7-6-3.15L6 21.3l1.15-6.7L2.3 9.9l6.7-1Z"/></svg>'
assets.icons.filters =
  '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-width="1.8"><path d="M3 7h4m5 0h9M3 17h9m5 0h4"/><circle cx="9.5" cy="7" r="2.5"/><circle cx="14.5" cy="17" r="2.5"/></svg>'
const format = (key, fields) => w[key].replace(/\{(\w+)\}/g, (_, k) => safe(fields[k]))
function bytes(n) {
  if (!Number.isSafeInteger(n) || n < 0) return w.unknown
  const unit = Math.min(4, Math.floor(Math.log10(Math.max(n, 1)) / 3))
  return (n / 1000 ** unit).toLocaleString('en', { maximumFractionDigits: 1 }) + ' ' + w.units[unit]
}
const calendar = new Intl.DateTimeFormat('en-GB', {
  day: 'numeric',
  month: 'short',
  year: 'numeric',
})
const date = (n) => (n == null ? w.never : calendar.format(n * 1000))
const label = (d) => safe(d?.display_name || d?.label || d?.id || w.choose)
function el(tag, cls, ...children) {
  const node = document.createElement(tag)
  node.className = cls
  node.append(...children.filter((x) => x != null))
  return node
}
function icon(key) {
  const span = el('span', 'icon')
  span.setAttribute('aria-hidden', 'true')
  span.innerHTML = assets.icons[key] // Only bundled SVG constants.
  return span
}
function button(text, action, cls = '', glyph) {
  const b = el('button', cls, glyph ? icon(glyph) : null, text)
  b.type = 'button'
  b.onclick = action
  return b
}
function primary(text, action, glyph) {
  return button(el('span', 'face', glyph ? icon(glyph) : null, text), action, 'primary')
}
const fact = (k, v) => el('div', 'fact', el('span', 'muted', k), el('bdi', '', safe(v)))
function success(text) {
  const result = el('div', 'success', icon('check'), el('strong', '', text))
  result.role = 'status'
  return result
}
const warning = (text) => el('div', 'caution', icon('warning'), text)
const raw = (title, value) => {
  const details = el('details', '', el('summary', '', title))
  details.ontoggle = () => {
    if (details.open && !details.querySelector('pre'))
      details.append(el('pre', '', JSON.stringify(value, null, 2).split('\n').map(safe).join('\n')))
  }
  return details
}
const root = document.documentElement
const scheme = matchMedia('(prefers-color-scheme: dark)')
let mode = 'system',
  page = 'models',
  order = 'needs',
  query = '',
  rows = [],
  active,
  drives = [],
  collection
let popup,
  trigger,
  busy = false,
  operation,
  sequence = -1
const header = el('header', ''),
  main = el('main', 'wrap'),
  dialog = el('dialog', '')
const live = el('div', 'sr')
live.role = 'status'
document.title = w.brand
document.body.append(header, main, live, dialog)
dialog.setAttribute('aria-labelledby', 'sheetTitle')
let reviewing = false
window.ollamaDelta = event => currentChat?.delta(event) ?? false
window.addEventListener('pagehide', () => currentChat?.close())
dialog.oncancel = (e) => {
  e.preventDefault()
  dismiss()
}
document.addEventListener('pointerdown', (e) => {
  if (!dialog.open) e.target.closest('button')?.focus({ preventScroll: true })
})
async function dismiss() {
  if (currentChat) return currentChat.close()
  if (interruptOllamaMemory) return interruptOllamaMemory()
  if (busy) return
  if (emergencyOpen) {
    emergencyOpen = false
    reviewing = false
    await request('emergencyReset', {}, null)
  } else if (reviewing) {
    reviewing = false
    await request('cancel', {}, null)
  }
  dialog.close()
  // Release the interrupted direct-link editor on both Close and Escape.
  if (dialog.querySelector('.reviewInterruptedWeb')) dialog.replaceChildren()
  if (trigger?.isConnected) trigger.focus({ preventScroll: true })
  else main.querySelector('h1')?.focus({ preventScroll: true })
}
function sheet(title, ...body) {
  closeMenu()
  if (!dialog.open) trigger = document.activeElement
  const h = el('h2', '', title)
  h.id = 'sheetTitle'
  h.tabIndex = -1
  const thumb = body
    .find((item) => item instanceof Element && item.querySelector('.thumb'))
    ?.querySelector('.thumb')
  dialog.replaceChildren(...[thumb, h, ...body].filter(Boolean))
  if (!dialog.open) dialog.showModal()
  h.focus({ preventScroll: true })
  dialog.scrollTop = 0
}
const actions = (...buttons) => el('div', 'actions', ...buttons)
const close = () => button(w.close, dismiss)
function problem(code, edit, detail, online = false, adjustPlan = false) {
  const advice =
    {
      NOT_ENOUGH_SPACE: w.spaceHint,
      NOT_FOUND: w.checkHint,
      CHECK_INCOMPLETE: w.checkHint,
      VAULT_BUSY: w.busyHint,
      PLAN_CHANGED: w.sourceHint,
      PLAN_EXPIRED: w.sourceHint,
    }[code] || (online ? w.retrySource : w.again)
  const recover =
    online && code !== 'NOT_ENOUGH_SPACE'
      ? edit
        ? button(w.adjust, edit, 'link')
        : null
      : code === 'INVALID_INPUT' && edit
        ? button(w.fixName, edit, 'link')
        : button(w.refreshDrives, () => reload(active?.id, 'drives'), 'link')
  const msg = el(
    'div',
    'error',
    online && code === 'INVALID_INPUT' ? w.invalidSource : w[code] || w.wrong,
  )
  msg.role = 'alert'
  const space =
    code === 'NOT_ENOUGH_SPACE' && detail?.shortfall_bytes > 0
      ? [
          fact(w.requiredSpace, bytes(detail.needed_bytes)),
          fact(w.available, bytes(detail.free_bytes)),
          fact(w.shortfall, bytes(detail.shortfall_bytes)),
        ]
      : []
  sheet(
    w.failed,
    msg,
    ...space,
    el('p', '', advice),
    el('p', 'muted', safe(code)),
    actions(close(), adjustPlan && edit ? button(w.adjustPlan, edit, 'editSpace') : recover),
  )
}
let sourceWorkerUsed = false
async function request(op, fields = {}, text = w.working, edit) {
  if (busy) return
  busy = true
  const online = onlineOps.has(op) || (op === 'approve' && operation?.online)
  if (!offline && online && !operation?.ollama) sourceWorkerUsed = true
  if (op === 'list' && sourceWorkerUsed) fields = {...fields, fresh:'1'}
  try {
    if (text) {
      const status = el('div', 'progress', online ? w.contact : w.wait, el('progress', ''))
      status.role = 'status'
      sheet(text, operation?.summary, status, online ? actions(interruptButton(op === 'checkengines' || op === 'fetchengine' || operation?.checking)) : null)
    }
    const reply = await window.webkit.messageHandlers.library.postMessage({ op, ...fields })
    if (reply.error) {
      if (['providerloaded','askpreview','askestimates'].includes(op) && providerReviewExpired(reply))
        return expiredInquiry
      if (op === 'rememberhub') return { error: reply.error }
      if (op === 'transferusage' || op === 'approvalestimate' ||
          ((op === 'askestimates' || op === 'ollamarecover') && reply.error !== 'WORKER_STOPPED')) return null
      if (op === 'approve' && !reply.result && operation?.reopenDownload?.(reply.error)) return
      if (['reports','reportreview','reportapply','reportlocation'].includes(op)) return null
      if ((op === 'installclient' && edit === clientSetupFailure) ||
          (op === 'changeclient' && edit === clientChangeFailure) ||
          (op === 'approve' && edit === clientWriteFailure)) return edit(reply)
      if (reply.error === 'WORKER_STOPPED') {
        reviewing = false
        // Keep the destination and possible leftovers on an interrupted import.
        if (op === 'approve' && operation?.ollama && edit) return edit(reply)
        const message = el('p', 'error workerStopped', w.WORKER_STOPPED)
        message.role = 'alert'
        sheet(w.failed, message, actions(close()))
        return
      }
      if (op === 'servetext' && reply.error === 'SOURCE_RESTRICTED') {
        sheet(w.servingUnavailable, el('p', 'error', w.servingRequirements),
          el('p', 'muted', safe(reply.error)), actions(close()))
        return
      }
      if (op === 'servetext' && reply.error === 'CANCELLED') {
        sheet(w.reviewServing, el('p', '', w.servingStopped), actions(close()))
        return
      }
      if (op === 'drillchat' && reply.error === 'CANCELLED') {
        sheet(w.drillChatTitle, el('p', '', w.drillChatStopped), actions(close()))
        return
      }
      if (op === 'comparerun' && reply.error === 'CANCELLED') {
        sheet(w.compareTitle, el('p', '', w.compareStopped), actions(close()))
        return
      }
      // A stop may race publication. The conversion view offers a fresh
      // inventory check instead of promising resumable download progress.
      if (op === 'convertapprove' && reply.error === 'CANCELLED') return
      if (edit && ((op === 'approve' && operation?.ollama) ||
        (op === 'ollamaimport' && reply.error !== 'NOT_ENOUGH_SPACE'))) {
        edit(reply)
        return
      }
      if (edit === reopenSettings && ['PLAN_CHANGED', 'PLAN_USED', 'PLAN_EXPIRED'].includes(reply.error)) {
        reopenSettings()
        return
      }
      if (edit && ['cacheengine','fetchengine'].includes(op) && reply.error !== 'NOT_ENOUGH_SPACE') {
        edit(reply)
        return
      }
      if (op === 'save' && fields.mode === 'chat' && ['INVALID_INPUT', 'DAMAGED'].includes(reply.error)) {
        const error = el('div', 'error chatFolderError', w.chatFolderRequirement)
        error.role = 'alert'
        sheet(w.addChatFolder, error, el('p', '', w.chatFolderFallback),
          el('p', 'muted', safe(reply.error)),
          actions(close(), edit && reply.error === 'INVALID_INPUT' ? button(w.fixName, edit) : null,
            primary(w.chooseChatFolder, () => choose('save', 'chat'))))
        return
      }
      if (op === 'hub' && edit && (fields.include || fields.exclude) && reply.error === 'INVALID_INPUT') {
        const error = el('p','error hubFilterError',w.hubFilterRejected)
        error.role = 'alert'
        sheet(w.failed, error, el('p','muted',safe(reply.error)),
          actions(close(),button(w.adjust,edit,'link editHub')))
        return
      }
      if (edit && (['helperevidence','sizereview','convertreview','shrinkmatrix','shrinkfolder','shrinkchildren','shrinkderived'].includes(op) ||
        op === 'runcheck' || op === 'shrinktool' || op === 'providercheck' || op === 'lmstudiofolder' || op === 'providerloaded' || op === 'discover' || op === 'discoverfolder' ||
        op === 'removeengine' || op === 'engines' || op === 'checkengines' || op === 'emergency' || op === 'vaultinspect' || op === 'vaulttrial' || op === 'inspectsealed' || op === 'inspectdonors' || op === 'testrecovery' ||
        (op === 'copy' && fields.donors && reply.error !== 'NOT_ENOUGH_SPACE'))) {
        edit(reply)
        return
      }
      if (['addengine','addconversion','repairengine','engineexport','enginerecordrepair'].includes(op) && edit && ['IDENTITY_UNCONFIRMED','DAMAGED','INVALID_INPUT','ALTERED','PLAN_CHANGED','NOT_FOUND'].includes(reply.error)) {
        edit(reply)
        return
      }
      if (op === 'undo' && reply.error === 'NOT_FOUND') {
        sheet(w.undoChange, el('p', 'undoEmpty', w.undoEmpty), actions(close()))
        return
      }
      if (op === 'stopjob') {
        sheet(w.stopUnavailable, el('p', '', w.stopUnavailableHint),
          actions(close(), button(w.agentJobs, () => agentJobs())))
        return
      }
      if (operation?.packCount && reply.sealed?.length) {
        interruptedPack(reply, operation.packCount, operation.family)
        return
      }
      if (op === 'packexport' && ['INVALID_INPUT', 'UNSUPPORTED'].includes(reply.error)) {
        sheet(w.exportPack, warning(w.packIneligible), actions(close()))
        return
      }
      if ((op === 'checksources' || (op === 'reviewalerts' && fields.enabled === 'on')) &&
          reply.error === 'INVALID_INPUT') {
        sheet(w.sourceChanges, el('p', '', w.sourceScopeLimit), actions(close()))
        return
      }
      if (operation?.checking && reply.error === 'CANCELLED') {
        sheet(w.checkStopped, el('p', '', w.checkStoppedHint), actions(close()))
        return
      }
      if (['verifykit', 'addkit'].includes(op) && edit && ['INVALID_INPUT', 'IDENTITY_UNCONFIRMED'].includes(reply.error)) {
        edit()
        return
      }
      if (op === 'compare' && edit && ['INVALID_INPUT', 'IDENTITY_UNCONFIRMED'].includes(reply.error)) {
        edit(reply.error)
        return
      }
      if (op === 'drill' && edit && ['INVALID_INPUT', 'IDENTITY_UNCONFIRMED'].includes(reply.error)) {
        edit()
        return
      }
      if (['fit', 'shrink'].includes(op) && edit && reply.error === 'INVALID_INPUT') {
        edit(reply.context_exceeded)
        return
      }
      problem(reply.error, edit, reply, online, op === 'runtimeplan')
      return
    }
    if (op === 'ollamarecover') return Object.keys(reply).length === 1 ? reply.result ?? null : null
    if (['providercheck','providerloaded','ollamaimport'].includes(op) && !reply.result)
      return problem('CHECK_INCOMPLETE')
    if (edit && op === 'approve' && operation?.ollama && !reply.result)
      return edit({error:'CHECK_INCOMPLETE'})
    if (op === 'direct' || op === 'alternative') return {plan:reply.result,sourceDigest:reply.source_digest}
    if (op === 'list') {
      if (typeof reply.result?.offline !== 'boolean' || !Array.isArray(reply.result.drives) ||
          (fields.fresh && reply.result.offline)) return problem('CHECK_INCOMPLETE')
      sourceWorkerUsed = false
    }
    return reply.result
  } catch {
    if (op === 'rememberhub') return { error: 'CHECK_INCOMPLETE' }
    if (op === 'transferusage' || op === 'approvalestimate' || op === 'askestimates' || op === 'ollamarecover') return null
    if (['reports','reportreview','reportapply','reportlocation'].includes(op)) return null
    if ((op === 'installclient' && edit === clientSetupFailure) ||
        (op === 'changeclient' && edit === clientChangeFailure) ||
        (op === 'approve' && edit === clientWriteFailure)) return edit({error:'CHECK_INCOMPLETE'})
    if (edit && op === 'approve' && operation?.ollama) return edit({error:'CHECK_INCOMPLETE'})
    if (op === 'runtimeplan') return problem('CHECK_INCOMPLETE', edit, null, false, true)
    problem('CHECK_INCOMPLETE')
  } finally {
    busy = false
  }
}
window.progress = (e, message) => {
  if (!operation || operation.id !== e.operation_id || e.sequence <= sequence) return
  sequence = e.sequence
  if (e.phase === 'transfer-retained') operation.retained = message
  const status = dialog.querySelector('.progress')
  if (!status) return
  status.replaceChildren(
    safe(message || w.phase),
    ' ',
    e.completed_bytes == null ? '' : bytes(e.completed_bytes),
  )
  if (e.total_bytes > 0 && e.completed_bytes != null) {
    const bar = el('progress', '')
    bar.max = e.total_bytes
    bar.value = e.completed_bytes
    status.append(' / ' + bytes(e.total_bytes), bar)
  } else status.append(el('progress', ''))
}
function closeMenu(restore = false) {
  if (!popup) return
  popup.anchor.setAttribute('aria-expanded', 'false')
  popup.menu.remove()
  if (restore) popup.anchor.focus()
  popup = null
}
function menuButton(text, title, options, selected, cls = '') {
  const b = button(
    text,
    () => {
      if (popup?.anchor === b) {
        closeMenu(true)
        return
      }
      closeMenu()
      const menu = el('div', 'menu')
      const items = options.map(([key, caption, fn]) => {
        const item = button(caption, () => {
          closeMenu(true)
          fn()
        })
        item.role = selected ? 'menuitemradio' : 'menuitem'
        if (selected) item.setAttribute('aria-checked', String(key === selected))
        if (key === selected) item.append(icon('check'))
        return item
      })
      menu.role = 'menu'
      menu.setAttribute('aria-label', title)
      menu.append(...items)
      document.body.append(menu)
      const rect = b.getBoundingClientRect()
      menu.style.left =
        Math.max(8, Math.min(innerWidth - menu.offsetWidth - 8, rect.right - menu.offsetWidth)) +
        'px'
      menu.style.top =
        Math.max(
          8,
          rect.bottom + menu.offsetHeight > innerHeight
            ? rect.top - menu.offsetHeight
            : rect.bottom,
        ) + 'px'
      b.setAttribute('aria-expanded', 'true')
      popup = { menu, anchor: b }
      menu.onkeydown = (e) => {
        if (e.key === 'Tab') {
          closeMenu(true)
          return
        }
        if (!['ArrowUp', 'ArrowDown', 'Home', 'End'].includes(e.key)) return
        e.preventDefault()
        const index = items.indexOf(document.activeElement)
        if (e.key === 'Home') items[0].focus()
        else if (e.key === 'End') items.at(-1).focus()
        else items.at((index + (e.key === 'ArrowUp' ? -1 : 1)) % items.length)?.focus()
      }
      ;(menu.querySelector('[aria-checked=true]') || items[0]).focus()
    },
    cls,
  )
  b.title = title
  b.setAttribute('aria-label', title)
  b.setAttribute('aria-haspopup', 'menu')
  b.setAttribute('aria-expanded', 'false')
  return b
}
for (const type of ['pointerdown', 'focusin'])
  document.addEventListener(type, (e) => {
    if (popup && !popup.menu.contains(e.target) && !popup.anchor.contains(e.target)) closeMenu()
  })
window.addEventListener('resize', () => closeMenu(true))
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && popup) {
    e.preventDefault()
    closeMenu(true)
  } else if (!dialog.open && (e.metaKey || e.ctrlKey) && e.key === 'f') {
    e.preventDefault()
    document.querySelector('input[type=search]')?.select()
  }
})
function theme() {
  const current = mode === 'system' ? (scheme.matches ? 'dark' : 'light') : mode
  root.style.colorScheme = current
  for (const [key, color] of Object.entries(tokens[current]))
    if (key !== 'name') root.style.setProperty('--' + key, color)
  const appearance = menuButton(
    icon(current === 'light' ? 'sun' : 'moon'),
    w.appearance + ' · ' + w[current],
    ['system', 'light', 'dark'].map((key) => [
      key,
      w[key],
      () => {
        mode = key
        theme()
        header.querySelector('.theme').focus()
      },
    ]),
    mode,
    'theme',
  )
  appearance.title = w.appearance + ' · ' + w[current]
  header.querySelector('.theme')?.replaceWith(appearance)
}
scheme.onchange = () => {
  if (mode === 'system') theme()
}
function go(key) {
  if (key === 'sources') {
    browseQuery = ''
    listing = null
  }
  page = key
  render()
  main.querySelector('h1').focus()
  window.scrollTo(0, 0)
}
function render() {
  const nav = el('nav', '')
  for (const key of ['models', 'sources', 'drives', 'checks']) {
    const tab = button(w[key], () => go(key))
    tab.dataset.page = key
    if (page === key) tab.setAttribute('aria-current', 'page')
    nav.append(tab)
  }
  const drive = button(label(active), () => go('drives'), 'drive', 'drive')
  if (active) drive.append(el('span', 'muted', format('free', { size: bytes(active.free) })))
  drive.title = drive.textContent
  drive.setAttribute('aria-label', drive.title)
  header.replaceChildren(
    el(
      'div',
      'wrap bar',
      el('div', 'brand', icon('layers'), w.brand),
      nav,
      el('div', 'tools', drive, el('span', 'theme')),
    ),
  )
  theme()
  const h = el('h1', '', w[page])
  h.tabIndex = -1
  const title = el('div', 'title', h)
  main.replaceChildren(title)
  if (page === 'sources') return sourcePage(title)
  if (page === 'drives' || !active) {
    title.append(button(w.refresh, () => reload(active?.id)))
    main.append(el('div', 'sourceTools',
      active ? button(w.undoChange, reviewUndo, 'link undoChange') : null,
      active ? button(w.profileSettings, profileSettings, 'link profileSettings') : null,
      button(w.localData, localData, 'link localData'),
      button(w.agentJobs, () => agentJobs(), 'link agentJobs'),
      button(w.comparisonReports, () => comparisonReports(), 'link comparisonReports'),
    ))
    if (!active) main.append(el('h2', '', drives.length ? w.choose : w.where), el('p', '', w.first))
    for (const d of drives) {
      const row = el(
        'article',
        'driveRow',
        el(
          'div',
          '',
          el('h3', '', icon('drive'), label(d)),
          el('p', 'muted', safe(d.path), ' · ', d.id),
          d.trashed
            ? w.inTrash
            : d.free == null
              ? w.unavailable + ' · ' + w.seen + ' ' + date(d.seen)
              : format('free', { size: bytes(d.free) }),
        ),
      )
      if (d.free != null)
        row.append(
          button(d === active ? w.active : w.view, () => reload(d.id, 'models'), 'link', 'arrow'),
        )
      row.append(button(w.manage, () => manageDrive(d), 'manageDrive'))
      main.append(row)
    }
    main.append(
      el('p', 'muted', w.folder),
      actions(
        button(w.register, () => choose('register')),
        button(w.verifyRecords, verifyRecords, 'verifyRecords'),
        button(w.emergency, emergencyRestore, 'emergency'),
        primary(w.create, () => choose('create'), 'plus'),
      ),
    )
    return
  }
  title.classList.add('browse')
  const field = el('input', '')
  field.type = 'search'
  field.autocomplete = 'off'
  field.value = query
  field.placeholder = w.search
  field.setAttribute('aria-label', w.search)
  field.oninput = () => {
    query = field.value
    if (scrollY > title.offsetTop) window.scrollTo(0, title.offsetTop)
    draw()
  }
  field.onkeydown = (e) => {
    if (e.key === 'Escape') {
      field.value = ''
      field.oninput()
    }
  }
  title.append(
    el(
      'div',
      'tools',
      el('label', 'search', icon('search'), field),
      page === 'models'
        ? primary(w.save, () => go('sources'), 'plus')
        : button(w.refresh, () => reload(active.id)),
    ),
  )
  if (page === 'checks' && collection.models.length)
    main.append(button(w.inspectAll, inspectAllReview, 'inspectAll', 'check'))
  if (collection.trash.length)
    main.append(
      button(w.modelTrash + ' · ' + collection.trash.length, modelTrash, 'link openTrash'),
    )
  if (collection.unfinished.length || collection.interrupted_deletions.length)
    main.append(button(w.unfinished, unfinishedWork, 'unfinished', 'warning'))
  const issue = notice(rows)
  if (issue && page === 'models') {
    const { model, action } = issue
    const risk = action === 'backup'
    const summary = el(
      'div',
      'notice',
      icon('warning'),
      el('strong', '', format(risk ? 'needsBackup' : 'attention', model)),
      el('span', 'muted', risk ? format('consequence', { drive: label(active) }) : w.problem),
    )
    const count = rows.filter((m) => notice([m])).length
    if (count > 1)
      summary.append(
        button(
          format('moreIssues', { count }),
          () => {
            query = ''
            filters = {}
            go('checks')
          },
          'link',
        ),
      )
    const next = button(w[action], () => (risk ? destinations(model) : details(model)), 'link')
    next.append(icon('arrow'))
    summary.append(next)
    main.append(summary)
  }
  const top = el('div', 'subhead'),
    grid = el('ul', page === 'models' ? 'grid' : 'checks')
  const applied = el('div', '')
  if (!collection.organizer) main.append(warning(w.unavailableOrganizer))
  main.append(top, applied, grid)
  const tiles = new Map()
  function cachedTile(m) {
    if (!tiles.has(m.id)) tiles.set(m.id, tile(m))
    return tiles.get(m.id)
  }
  redraw = draw
  function draw(invalidate = false) {
    if (invalidate) tiles.clear()
    const filtered = Object.values(filters).some(Boolean)
    const list = search(rows, query, order, filters, collection.organizer)
    const count =
      query.trim() || filtered
        ? format('matches', { count: list.length, total: rows.length })
        : String(list.length)
    live.textContent = w.saved + ' ' + count
    const sort = menuButton(
      el('span', 'sort', w[order], icon('chevron')),
      w.sort + ' · ' + w[order],
      ['needs', 'checked', 'name', 'size'].map((key) => [
        key,
        w[key],
        () => {
          order = key
          draw()
          top.querySelector('.sort').parentElement.focus()
        },
      ]),
      order,
    )
    top.replaceChildren(el('h2', '', w.saved, el('span', 'muted', count)), toolbar(sort))
    applied.replaceChildren(activeFilters())
    grid.replaceChildren(...list.map(cachedTile))
    if (!list.length)
      grid.append(
        el(
          'li',
          'empty',
          icon(query || filtered ? 'search' : 'layers'),
          el('h3', '', filtered ? w.noMatch : query ? w.none : w.empty),
          el('p', 'muted', filtered ? w.filterHint : query ? w.hint : w.startHere),
          filtered
            ? button(w.resetAll, resetView, 'link')
            : query
              ? button(
                  w.clear,
                  () => {
                    field.value = ''
                    field.oninput()
                    field.focus()
                  },
                  'link',
                )
              : button(w.save, () => go('sources'), 'link', 'plus'),
        ),
      )
  }
  draw()
  main.append(el('footer', '', offline ? w.offline : w.localLibrary, el('span', '', w.dates)))
}
// One decoded resource per illustration for the lifetime of this document.
// Short URLs keep base64 data out of every tile and search redraw.
const artURLs = new Map()
for (const [key, src] of Object.entries(assets.covers)) {
  const binary = atob(src.split(',').pop())
  const pixels = Uint8Array.from(binary, (c) => c.charCodeAt(0))
  artURLs.set(key, URL.createObjectURL(new Blob([pixels], { type: 'image/png' })))
}
function cover(m) {
  const img = el('img', '')
  img.alt = ''
  img.loading = 'lazy'
  const key = (m.originalName ?? m.name).toLowerCase()
  if (Object.hasOwn(assets.covers, key) && artURLs.has(key) && !m.duplicate)
    img.src = artURLs.get(key)
  else {
    if (!artURLs.has(m.content_id))
      artURLs.set(
        m.content_id,
        URL.createObjectURL(new Blob([landscape(m.content_id)], { type: 'image/svg+xml' })),
      )
    img.src = artURLs.get(m.content_id)
  }
  return img
}
function tile(m) {
  const identity = modelLabel(m)
  const open = button(safe(m.name), () => details(m), 'model')
  if (m.duplicate) {
    open.append(el('span', 'muted', safe(m.shortId)))
    open.setAttribute('aria-label', identity)
  }
  open.onpointerdown = () => open.focus({ preventScroll: true })
  const more = menuButton(
    icon('more'),
    w.more + ' · ' + identity,
    [
      ['inspect', w.inspect, () => details(m)],
      ['backup', w.backup, () => destinations(m)],
      ['details', w.details, () => details(m)],
      ...(m.confirmed && collection.organizer ? [['rename', w.rename, () => editLabel(m)]] : []),
      ...(m.confirmed ? [['remove', w.toTrash, () => managementReview('remove', active, m)]] : []),
      ...(m.confirmed ? [['specs', w.specs, () => specifications(m)]] : []),
      ...(collection.organizer && m.confirmed
        ? [['membership', w.addCollection, () => openCollections(m)]]
        : []),
    ],
    null,
    'more',
  )
  const li = el('li', 'tile')
  li.dataset.id = m.id
  if (page === 'models') {
    const art = button(cover(m), () => details(m), 'cover')
    art.setAttribute('aria-label', identity)
    li.append(art)
  }
  const risk = notice([m])?.action === 'inspect'
  const other = drives.find((d) => m.remembered_vaults?.includes(d.id))
  const action = risk
    ? button(w[m.status] || w.issue, () => details(m), 'risk', 'warning')
    : other?.free != null
      ? button(w.verify + ' · ' + label(other), () => verifyReview(m, other), 'link')
      : other
        ? button(label(other) + ' · ' + w.unavailable, () => go('drives'), 'risk')
        : button(w.risk, () => destinations(m), 'risk', 'warning')
  action.setAttribute('aria-label', action.textContent + ' · ' + identity)
  li.append(
    el(
      'div',
      'name',
      el('h3', '', open),
      collection.organizer && m.confirmed ? favorite(m) : null,
      more,
    ),
    el(
      'div',
      'muted',
      bytes(m.total_bytes),
      '　·　',
      m.last_full ? w.checked + ' ' + date(m.last_full) : w.never,
    ),
    action,
  )
  if (page === 'checks') {
    const check = button(w.inspect, () => details(m), 'link')
    check.setAttribute('aria-label', w.inspect + ' · ' + identity)
    li.append(check)
  }
  return li
}
async function reload(drive, next = page, openModel, expectedContent, onReady) {
  const data = await request('list', drive ? { drive } : {}, w.loading)
  if (!data) {
    if (!main.children.length) {
      render()
      main.replaceChildren(
        el('h1', '', w.models),
        button(w.refresh, () => reload(), 'link'),
      )
    }
    return
  }
  offline = data.offline !== false
  drives = data.drives
  if (collection?.id !== data.collection?.id) {
    filters = {}
    query = ''
  }
  collection = data.collection
  if (collection)
    for (const m of [...collection.models, ...collection.trash]) {
      m.originalName = m.name
      m.name = collection.organizer?.model_names?.[m.content_id] ?? m.name
    }
  for (const [key, url] of artURLs)
    if (key.length === 64) {
      URL.revokeObjectURL(url)
      artURLs.delete(key)
    }
  active = drives.find((d) => d.id === collection?.id)
  rows = collection ? inventory(collection) : []
  page = next
  render()
  if (data.issue) return problem(data.issue)
  if (onReady && (!drive || active?.id !== drive || collection?.id !== drive))
    return problem('PLAN_CHANGED')
  if (openModel !== undefined) {
    if (active?.id !== drive || collection?.id !== drive) return problem('PLAN_CHANGED')
    const copy = savedModel(rows, openModel)
    if (!copy || (expectedContent !== undefined && copy.content_id !== expectedContent))
      return problem('PLAN_CHANGED')
    return onReady ? onReady(copy) : details(copy)
  }
  if (onReady) return onReady()
  dismiss()
}
function receiptNext(title, style, finish, next, control = primary) {
  const open = control(title, () => {
    if (busy || reviewing || !open.isConnected || !dialog.open || afterReceipt !== finish) return
    afterReceipt = null
    query = ''
    filters = {}
    return next()
  })
  open.classList.add(style)
  return open
}
function savedRuntimeOffer(d, plan, out, finish) {
  if (!savedRuntimeDrive(d, drives, plan, out)) return null
  const open = button(w.savedRuntimes, () => {
    if (busy || reviewing || !open.isConnected || !dialog.open || afterReceipt !== finish) return
    if (!savedRuntimeDrive(d, drives, plan, out)) return problem('PLAN_CHANGED')
    // Keep the receipt's single library refresh when the inventory closes.
    return runtimeInventory(d)
  }, 'link savedRuntimes', 'arrow')
  return el('section','workItem savedRuntimeOffer',
    el('strong','',w.savedRuntimeTitle),
    el('p','muted',format('savedRuntimeHint',{drive:label(d)})), open)
}
function openSavedButton(drive, model, finish, content) {
  return receiptNext(w.openSaved, 'openSaved', finish, () => reload(drive, 'models', model, content))
}
function savedProviderButton(drive, plan, out, finish) {
  if (!savedProviderEligible(drive,drives,plan,out)) return null
  return receiptNext(w.providerCheck, 'savedProvider', finish, () =>
    reload(drive.id, 'models', out.model_id, undefined, copy =>
      openSavedProvider(copy,savedProviderState(active,drives,plan,out,collection,copy))), button)
}
function openSavedProvider(copy, state) {
  if (state === 'check') return providerForm(copy)
  if (state !== 'inspect') return problem('PLAN_CHANGED')
  const check = primary(w.inspect, () => {
    if (!busy && !reviewing && check.isConnected && dialog.open) return inspect(copy)
  })
  check.classList.add('inspectSaved')
  sheet(w.providerCheck, modelInfo(copy), warning(w.savedProviderUnavailable), actions(close(), check))
}
const driveInfo = (d) => [label(d), d.id, safe(d.path)].join(' · ')
const modelInfo = (m) =>
  el(
    'div',
    '',
    el('div', 'thumb', cover(m), safe(m.name), ' · ', bytes(m.total_bytes)),
    fact(w.identity, m.id),
    fact(w.source, driveInfo(active) + ' / ' + safe(m.location)),
  )
function runtimeLinks(m) {
  return m.confirmed ? [
    button(w.runCheck, () => runCheckForm(m), 'link runCheck', 'arrow'),
    button(w.providerCheck, () => providerForm(m), 'link providerCheck', 'arrow'),
  ] : []
}
function details(m) {
  const check = primary(w.inspect, () => inspect(m))
  check.classList.add('inspectSaved')
  const alternatives = m.copies?.filter((c) => c.id !== m.id) ?? []
  sheet(
    safe(m.name),
    el('div', '', el('div', 'thumb', cover(m), label(active), ' · ', bytes(m.total_bytes))),
    fact(w.drive, label(active)),
    fact(w.status, w[m.status] || w.unknown),
    fact(w.checked, date(m.last_full)),
    fact(w.fileCount, collection.evidence?.[m.id]?.files ?? w.unknown),
    fact(w.purpose, collection.evidence?.[m.id]?.purpose ?? w.unknown),
    fact(w.runs, w.untested),
    ...runtimeLinks(m),
    button(w.memoryFit, () => memoryReview(m), 'link memoryFit', 'arrow'),
    m.confirmed ? button(w.shrinkCheck, () => memoryReview(m, true), 'link shrinkCheck', 'arrow') : null,
    m.confirmed ? button(w.modelSettings, () => modelSettings(m), 'link') : null,
    m.confirmed && collection.organizer
      ? button(w.rename, () => editLabel(m), 'link renameModel')
      : null,
    m.confirmed
      ? button(w.toTrash, () => managementReview('remove', active, m), 'link danger trashModel')
      : null,
    m.confirmed ? button(w.specs, () => specifications(m), 'link specs', 'arrow') : null,
    m.confirmed && collection.organizer
      ? button(w.addCollection, () => openCollections(m), 'link addCollection', 'layers')
      : null,
    el(
      'details',
      'identity',
      el('summary', '', w.identityDetails),
      fact(w.identity, m.id),
      fact(w.originalName, m.originalName ?? m.name),
      fact(w.content, m.content_id),
      fact(w.id, active.id),
      fact(w.location, safe(active.path) + ' / ' + safe(m.location)),
    ),
    alternatives.length
      ? el(
          'div',
          '',
          w.copies,
          ...alternatives.map((c) => {
            const switchCopy = button(safe(c.name) + ' · ' + c.id, () => {
              if (busy || reviewing || !dialog.open || !switchCopy.isConnected) return
              const copy = savedModel(rows, c.id)
              if (!copy || copy.content_id !== m.content_id) return problem('PLAN_CHANGED')
              details(copy)
            }, 'link switchCopy')
            return switchCopy
          }),
        )
      : null,
    m.remembered_vaults?.length
      ? fact(
          w.other,
          drives
            .filter((d) => m.remembered_vaults.includes(d.id))
            .map((d) => label(d) + ' · ' + date(d.seen))
            .join(', '),
        )
      : null,
    warning(format('consequence', { drive: label(active) })),
    button(w.backup, () => destinations(m), 'link'),
    button(w.checkBackups, () => destinations(m, 'verify'), 'link'),
    m.confirmed ? button(w.evidence, () => exportRecords(m), 'link exportRecords')
      : m.confirmed === false ? button(w.adoptRecords, () => adoptRecords(m), 'link adoptRecords', 'arrow') : null,
    el('p', 'muted', w.checkRead),
    actions(
      close(),
      check,
    ),
  )
}
async function inspect(m) {
  const drive = active
  const result = await request('inspect', { model: m.id }, w.ready)
  if (!result) return
  const { issue, scan } = result
  if (drive !== active || scan?.vault_id !== drive.id || scan.model?.id !== m.id ||
    (!issue && (issue !== null || scan.intact !== true || scan.integrity_matches !== true ||
      !scan.model.confirmed || scan.model.content_id !== m.content_id))) return problem('CHECK_INCOMPLETE')
  const extra = canReviewTails(scan, active.id, m)
  const files = scan.affected_files.map((file) => fact(w['file_' + file.reason], file.path))
  const more = files.slice(3)
  sheet(
    w.report,
    modelInfo(m),
    issue ? warning(w[issue] || w.damaged) : success(w.checkedHere),
    ...scan.seal_issues.map((file) => fact(w['seal_' + file.status], file.path)),
    scan.damaged_blocks == null ? el('p', '', w.unknownBlocks) : null,
    ...files.slice(0, 3),
    more.length
      ? el('details', '', el('summary', '', format('otherFiles', { count: more.length })), ...more)
      : null,
    scan.omitted_files ? el('p', '', format('omittedFiles', { count: scan.omitted_files })) : null,
    scan.unexpected_files ? warning(w.unexpectedFiles) : null,
    raw(w.technical, scan),
    ...(!issue ? runtimeLinks(m) : []),
    issue ? el('p', '', w.readOnlyCheck) : null,
    extra ? tailOptions(m) : issue ? el('p', '', scan.repair_candidate ? w.repairRisk : w.noRepair) : null,
    button(w.checkBackups, () => destinations(m, 'verify'), 'link'),
    m.confirmed ? button(w.evidence, () => exportRecords(m), 'link exportRecords') : null,
    issue ? button(w.restore, () => recoveryDonors(m), 'link recoverModel') : null,
    actions(
      close(),
      !extra && scan.repair_candidate
        ? primary(w.reviewRepair, () => plan('repair', { model: m.id }, m))
        : null,
    ),
  )
}
function backupSource(m) {
  return m ? modelInfo(m) : el('div', '', fact(w.source, driveInfo(active)), el('p', '', w.batchScope))
}
function destinations(m, kind = 'backup', donors) {
  const options = recoveryOptions(drives, active.id, [], donors)
  const multiple = kind === 'verify'
  const chosen = () => options.filter((_, i) => inputs[i].checked)
  const inputs = []
  const tally = el('p', 'muted', format('backupTally', { count: 0 }))
  tally.role = 'status'
  const selected = primary(
    multiple ? (m ? w.checkBackups : w.verifyAll) : donors ? w.reviewRecovery : w.reviewCopy,
    () => {
      const targets = chosen()
      if (multiple && targets.length && targets.length <= 8) verifyReview(m, targets)
      else if (!multiple && targets.length === 1) proceed(targets[0])
    },
  )
  if (donors) selected.classList.add('reviewRecovery')
  selected.disabled = true
  const group = el('div', '')
  group.role = multiple ? 'group' : 'radiogroup'
  group.setAttribute('aria-label', w.destination)
  for (const d of options) {
    const radio = el('input', '')
    inputs.push(radio)
    radio.type = multiple ? 'checkbox' : 'radio'
    radio.name = multiple ? 'target' : 'destination'
    radio.value = d.id
    if (donors) radio.classList.add('spareChoice')
    radio.onchange = () => {
      const count = chosen().length
      selected.disabled = !count || count > (multiple ? 8 : 1)
      if (multiple) {
        tally.textContent = format('backupTally', { count })
        for (const input of inputs) input.disabled = !input.checked && count >= 8
      }
    }
    group.append(
      el(
        'label',
        'option',
        radio,
        el(
          'div',
          '',
          el('strong', '', label(d) + ' · ' + format('free', { size: bytes(d.free) })),
          el('div', 'muted', safe(d.path) + ' · ' + d.id),
        ),
      ),
    )
  }
  const proceed = (d) => {
    if (!m) return plan('copyall', { target: d.id }, null, d)
    const fields = { model: m.id, target: d.id }
    if (donors) fields.donors = JSON.stringify(donors.map((item) => item.id))
    plan('copy', fields, m, d, donors)
  }
  sheet(
    multiple ? (m ? w.checkBackups : w.verifyAll) : m ? w[kind] : w.backupAll,
    backupSource(m),
    ...donorFacts(donors || []),
    options.length
      ? el('p', '', donors ? w.spareHelp : kind === 'backup' ? w.pickHint : w.pick)
      : el('div', 'empty', icon('drive'), el('h3', '', w.noChoice), el('p', 'muted', w.connect)),
    el('p', 'muted', w.reviewRead),
    group,
    multiple && options.length ? tally : null,
    actions(
      close(),
      donors ? button(w.editDonors, () => recoveryDonors(m, donors), 'editDonors') : null,
      options.length
        ? selected
        : button(
            w.drives,
            () => {
              dismiss()
              go('drives')
            },
            'link',
          ),
    ),
  )
}
function verifyReview(m, selection) {
  const destinations = Array.isArray(selection) ? selection : [selection]
  const title = !m ? w.verifyAll : destinations.length === 1 ? w.verify : w.checkBackups
  const drive = active.id
  const targets = destinations.map((d) => d.id)
  const models = new Map((m ? [m] : collection.models).map((item) => [item.id, item]))
  sheet(
    title,
    backupSource(m),
    ...destinations.map((d) => fact(w.destination, driveInfo(d))),
    el('p', '', m ? w.readBoth : w.batchRead),
    actions(
      close(),
      primary(title, async () => {
        const fields = { drive, targets: JSON.stringify(targets) }
        if (m) fields.model = m.id
        const r = await request('verifybackups', fields, w.backupWorking)
        if (!r) return
        const summary = backupSummary(r, targets, m?.id ?? null)
        if (!summary || r.source_vault !== drive || active?.id !== drive ||
            summary.peers[0].backup_checks.length !== models.size ||
            summary.counts.some((c) => c.model_ids.some((id) => models.get(id)?.content_id !== c.content_id)))
          return problem('CHECK_INCOMPLETE')
        const counts = summary.counts.map((c) => el(
          'section', 'copyCount',
          el('h3', '', c.model_ids.map((id) => safe(models.get(id).name)).join(' · ')),
          ...c.model_ids.map((id) => fact(w.identity, id)),
          fact(w.count, c.verified_vaults),
          fact(w.separate, c.independent_copies),
          c.copy_goal == null ? null : fact(w.goal, c.copy_goal),
          c.goal_shortfall == null ? null : fact(w.moreCopies, c.goal_shortfall),
          c.at_risk ? warning(w.driveRisk) : c.goal_shortfall ? warning(w.belowGoal) : null,
        ))
        const results = summary.peers.map((peer, i) => {
          const rows = peer.backup_checks
          const passed = rows.filter((c) => c.source === 'verified' && c.backup === 'verified').length
          const result = format('batchResult', { passed, total: rows.length })
          return el(
            'section', 'backupPeer',
            fact(w.destination, driveInfo(destinations[i])),
            passed === rows.length ? success(result) : warning(result),
            peer.same_volume || peer.shared_backing_detected
              ? warning(w.same)
              : peer.independence_confirmed ? el('p', '', w.independent) : warning(w.uncertain),
            ...rows.map((c) => el(
              'section', 'backupRow',
              el('h3', '', safe(models.get(c.model_id).name)),
              fact(w.identity, c.model_id),
              fact(w.source, w[c.source] || w.unknown),
              fact(w.target, w[c.backup] || w.unknown),
            )),
          )
        })
        sheet(w.report, m ? modelInfo(m) : fact(w.source, driveInfo(active)),
          el('p', 'muted', w.countScope), ...counts, ...results, raw(w.technical, r), actions(close()))
      }),
    ),
  )
}
function exportRecords(m) {
  sheet(
    w.evidence,
    modelInfo(m),
    el('p', '', w.recordScope),
    el('p', 'muted', w.recordFolder),
    actions(close(), primary(w.pickRecords, async () => {
      if (await request('choose', {}, null)) await plan('evidence', { model: m.id }, m)
    })),
  )
}

function adoptRecords(model, verified) {
  const drive = active, held = collection
  function current() {
    if (!drive || active !== drive || collection !== held || held.id !== drive.id) return false
    const copy = savedModel(rows, model.id)
    return copy?.confirmed === false && copy.content_id === model.content_id && copy.location === model.location
  }
  function begin(value = '') {
    if (!current()) return problem('PLAN_CHANGED')
    const reference = el('input', 'rename adoptReference')
    reference.autocomplete = 'off'
    reference.spellcheck = false
    reference.value = value
    reference.readOnly = Boolean(verified)
    const error = el('p', 'error adoptError')
    error.id = 'adoptError'
    error.role = 'alert'
    reference.setAttribute('aria-describedby', error.id)
    reference.oninput = () => {
      reference.removeAttribute('aria-invalid')
      error.textContent = ''
    }
    const choose = primary(w.chooseRecords, async () => {
      if (busy || !dialog.open || !choose.isConnected) return
      const expected = reference.value.trim().toLowerCase()
      if (!/^[a-f0-9]{64}$/.test(expected)) {
        reference.setAttribute('aria-invalid', 'true')
        error.textContent = w.digestRequired
        reference.focus()
        return
      }
      if (!current()) return problem('PLAN_CHANGED')
      const folder = await request('choose', {}, null)
      if (folder === undefined) return
      if (!folder) return begin(expected)
      if (!current() || !choose.isConnected || (verified &&
          (expected !== verified.expected || folder !== verified.path))) return problem('PLAN_CHANGED')
      const plan = await request('adopt', {drive:drive.id,model:model.id,expected}, w.adoptChecking)
      if (plan === undefined) return
      review(plan, folder, expected)
    })
    choose.classList.add('chooseAdopt')
    sheet(w.adoptRecords, modelInfo(model), el('p', '', verified ? w.adoptVerifiedHelp : w.adoptHelp),
      verified ? fact(w.evidenceFolder, verified.path) : null, warning(w.adoptIndependent),
      el('label', '', w.identityDigest, reference), error,
      actions(button(w.back, () => details(model)), choose))
    reference.focus()
  }
  async function reject() {
    reviewing = false
    await request('cancel', {}, null)
    problem('PLAN_CHANGED')
  }
  function review(plan, folder, expected) {
    const matches = () => current() && adoptionMatches(plan, drive, model, folder, expected) &&
      (!verified || (recordDrive(verified.report, expected, drives) === drive &&
        verified.report.pin.model === model.id && verified.report.pin.content === model.content_id &&
        verified.report.pin.record === plan.adoption.record &&
        verified.report.pin.fingerprint === plan.adoption.fingerprint))
    if (!matches()) return reject()
    reviewing = true
    const cancel = button(w.cancel, async () => {
      if (busy || !reviewing || !cancel.isConnected) return
      reviewing = false
      await request('cancel', {}, null)
      if (cancel.isConnected) begin(expected)
    }, 'cancelAdopt')
    const typed = el('input', 'rename confirmation adoptConfirmation')
    typed.autocomplete = 'off'
    typed.spellcheck = false
    const fresh = () => plan.created_at <= Date.now()/1000 && Date.now()/1000 < plan.expires_at
    const approve = primary(w.adoptApprove, async () => {
      if (busy || !reviewing || !approve.isConnected || approve.disabled || typed.value !== model.id) return
      if (!matches() || !fresh()) return reject()
      reviewing = false
      const out = await request('approve', {hash:plan.plan_hash, confirmation:typed.value}, w.adoptWorking)
      if (out === undefined) return
      if (!current() || !adoptionReceiptMatches(out, plan)) return problem('CHECK_INCOMPLETE')
      const receipt = success(w.adoptDone)
      receipt.classList.add('adopted')
      const finish = () => reload(drive.id, 'models')
      const ready = receiptNext(w.runCheck, 'adoptReadiness', finish, () =>
        reload(drive.id, 'models', model.id, model.content_id, copy =>
          copy.confirmed === true && copy.location === model.location
            ? runCheckForm(copy) : problem('PLAN_CHANGED')))
      sheet(w.adoptApprove, receipt, fact(w.identity, out.model_id), fact(w.id, out.vault_id),
        fact(w.content, model.content_id), fact(w.receipt, out.operation_id), actions(button(w.done, dismiss), ready))
      afterReceipt = finish
    })
    approve.classList.add('approveAdopt')
    approve.disabled = true
    typed.oninput = () => { approve.disabled = typed.value !== model.id || !fresh() }
    sheet(w.adoptReview, el('section', 'adoptReview',
      modelInfo(model), fact(w.content, model.content_id), fact(w.evidenceFolder, folder),
      fact(w.identityDigest, expected), fact(w.installSigner, plan.adoption.fingerprint),
      fact(w.adoptRecordHash, plan.adoption.record), fact(w.destination, w.adoptDestination),
      fact(w.peak, bytes(plan.peak_bytes)), fact(w.convertHash, plan.plan_hash),
      warning(w.adoptScope), el('label', '', w.adoptType, typed)),
      actions(cancel, approve))
    expireReview(approve, plan.expires_at)
    cancel.focus({preventScroll:true})
  }
  begin(verified?.expected ?? '')
}

function verifyRecords() {
  const reference = el('input', 'rename recordReference')
  reference.autocomplete = 'off'
  reference.spellcheck = false
  const error = el('div', 'error')
  error.role = 'alert'
  reference.oninput = () => {
    error.textContent = ''
    reference.removeAttribute('aria-invalid')
  }
  const check = primary(w.chooseRecords, async () => {
    if (busy || !dialog.open || !check.isConnected) return
    const expected = reference.value.trim().toLowerCase()
    if (expected && !/^[a-f0-9]{64}$/.test(expected)) {
      reference.setAttribute('aria-invalid', 'true')
      error.textContent = w.invalidReference
      reference.focus()
      return
    }
    const path = await request('choose', {}, null)
    if (!path) return
    const report = await request('verifyrecords', expected ? { expected } : {})
    if (!report) return
    if (!validRecordReport(report, expected)) return problem('CHECK_INCOMPLETE')
    const drive = recordDrive(report, expected, drives)
    const find = drive && primary(w.findRecordModel, () => {
      if (busy || !dialog.open || !find.isConnected) return
      if (recordDrive(report, expected, drives) !== drive) return problem('PLAN_CHANGED')
      query = ''
      filters = {}
      return reload(drive.id, 'models', report.pin.model, report.pin.content, copy => {
        if (recordDrive(report, expected, drives) !== active || active.path !== drive.path)
          return problem('PLAN_CHANGED')
        if (copy.confirmed === true) return details(copy)
        return adoptRecords(copy, {expected, path, report})
      })
    })
    if (find) find.classList.add('findRecordModel')
    sheet(
      w.verifyRecords,
      success(report.reference_matches ? w.recordMatch : w.recordSignature),
      fact(w.location, path),
      fact(w.identity, report.pin.model),
      fact(w.id, report.pin.vault),
      fact(w.identityDigest, report.identity_sha256),
      drive ? fact(w.drive, driveInfo(drive)) : null,
      el('p', 'muted', w.noTrust),
      raw(w.technical, report),
      actions(close(), find),
    )
  })
  sheet(
    w.verifyRecords,
    el('p', '', w.referenceHint),
    el('label', '', w.optionalHash, reference),
    error,
    el('p', 'muted', w.noTrust),
    actions(close(), check),
  )
}

async function choose(op, mode) {
  const path = await request('choose', {}, null)
  if (!path) return
  if (op === 'register') return plan(op, {})
  const options = mode === undefined ? {} : { mode }
  const field = el('input', 'rename')
  field.autocomplete = 'off'
  const show = () => {
    const nameError = el('div', 'error')
    nameError.role = 'alert'
    const review = primary(w.review, () => {
      if (!field.value.trim()) {
        field.focus()
        nameError.textContent = w.invalidName
        return
      }
      plan(op, { ...options, name: field.value }, null, null, null, show, path)
    })
    field.oninput = () => {
      nameError.textContent = ''
    }
    field.onkeydown = (e) => {
      if (e.key === 'Enter' && !e.isComposing) review.click()
    }
    sheet(
      mode === 'chat' ? w.addChatFolder : w[op],
      fact(w.source, path),
      el('label', '', op === 'save' ? w.name : w.newName, field),
      nameError,
      op === 'save' ? warning(w.personal) : el('p', '', w.folder),
      actions(close(), review),
    )
    field.focus()
    field.select()
  }
  if (op === 'save')
    return plan(op, options, null, null, null, (name) => {
      field.value = name
      show()
    }, path)
  show()
}
async function plan(op, fields, m, d, donors, edit, folder, helper, listedFiles) {
  const retry = donors ? (reply) => recoveryProblem(m, donors, reply) : edit ? () => edit(fields.name ?? '') : null
  const alternative = op === 'alternative'
  const web = alternative || op === 'direct'
  const drive = active
  const response = await request(op, fields, w.pending, retry)
  if (!response) return
  const p = web ? response.plan : response
  const validHub = () => !offline && active === drive && p?.created_at <= Date.now()/1000 &&
    Date.now()/1000 < p.expires_at && hubReviewSummary(p, fields, drive, listedFiles)
  const selection = op === 'hub' && validHub()
  const matchesWeb = () => webPlanMatches(p,op,fields,drive,response.sourceDigest)
  const validWeb = () => !offline && drive && active === drive && matchesWeb() &&
    p.created_at <= Date.now()/1000 && Date.now()/1000 < p.expires_at
  if ((web && !validWeb()) || (op === 'hub' && !selection) ||
      (op === 'save' && !folderSaveMatches(p, fields, folder, active?.id)) ||
      (op === 'helperdownload' && (offline || !drives.includes(d) || !helperDownloadMatches(p,fields,d,helper))) ||
      (donors && !rescueMatches(p, m, active, d, donors))) {
    await request('cancel', {}, null)
    return problem('PLAN_CHANGED')
  }
  reviewing = true
  const exporting = op === 'evidence'
  const chatFolder = op === 'save' && fields.mode === 'chat'
  const saving = web || ['save', 'hub', 'recommend', 'helperdownload', 'import'].includes(op)
  const saveDrive = op === 'recommend' || op === 'helperdownload' ? d : active
  if (saving) fields = {...fields, name:p.input.name}
  const remote = p.remote
  const plannedFiles = remote?.selected ?? p.files
  const pendingTemplate =
    remote?.missing.includes('template') &&
    plannedFiles.some((f) => f.path === 'tokenizer_config.json' && f.size <= 1048576)
  const missing = remote?.missing.filter((key) => key !== 'template' || !pendingTemplate)
  const b = p.backup
  const batch = p.batch
  const title = donors ? format('recoveryReview', { name: m.name, drive: label(d) }) : batch ? format('batchReview', { count: batch.length }) :
    b?.mode === 'create'
      ? format('whereCopy', { name: m.name, drive: label(d) })
      : b
        ? w['copy_' + b.mode]
        : chatFolder ? w.chatFolderTitle : w[op + 'Review'] || w[op]
  const caption = alternative ? w.saveAlternative : donors ? format('recoverOn', { drive: label(d) }) : batch ? w.batchApply : p.network
    ? format(remote?.reuse ? 'reuseOn' : 'downloadTo', { drive: label(saveDrive) })
    : saving
      ? format('start', { drive: label(active) })
      : b?.mode === 'create'
        ? format('to', { drive: label(d) })
        : b
          ? title
          : w[op]
  const approve = primary(caption, async () => {
    if (busy || !approve.isConnected || approve.disabled || !reviewing) return
    reviewing = false
    approve.disabled = true
    if ((web && !validWeb()) || (op === 'hub' && !validHub()) ||
        (op === 'helperdownload' && (offline || !drives.includes(d) || !helperDownloadMatches(p,fields,d,helper)))) {
      await request('cancel', {}, null)
      return problem('PLAN_CHANGED')
    }
    sequence = -1
    operation = {
      id: p.plan_id,
      online: p.network,
      // Keep only a route back to the local form. The old approval is spent.
      reopenDownload: web && edit ? error => {
        const valid = () => canReopenWeb(op, drive, active, offline, error, matchesWeb)
        if (!valid()) return false
        const reopen = primary(w.reviewInterruptedWeb, () => {
          if (busy || reviewing || !dialog.open || !reopen.isConnected || reopen.disabled) return
          reopen.disabled = true
          if (!valid()) return problem('PLAN_CHANGED')
          edit()
        })
        reopen.classList.add('reviewInterruptedWeb')
        sheet(w.interruptedWeb, el('p', '', w[error]), fact(w.destination, label(drive)),
          el('p', 'muted', w.interruptedWebHint), actions(close(), reopen))
        return true
      } : op === 'hub' && edit ? error => {
        const valid = () => canReopenHub(p, fields, drive, listedFiles, active, offline, error)
        if (!valid()) return false
        const reopen = primary(w.reviewInterruptedHub, () => {
          if (busy || reviewing || !dialog.open || !reopen.isConnected || reopen.disabled) return
          reopen.disabled = true
          if (!valid()) return problem('PLAN_CHANGED')
          edit()
        })
        reopen.classList.add('reviewInterruptedHub')
        const remember = button(w.rememberHub, async () => {
          if (busy || reviewing || !dialog.open || !remember.isConnected || remember.disabled) return
          remember.disabled = true
          if (!valid()) return problem('PLAN_CHANGED')
          const row = await request('rememberhub', {drive:drive.id, job:p.plan_id, hash:p.plan_hash})
          if (!valid()) return problem('PLAN_CHANGED')
          if (!savedHubMatches(row) || row.drive !== drive.id || row.job !== p.plan_id ||
              row.repo !== fields.repo || row.revision !== fields.revision) {
            // Saving consumes the shortcut offer even on failure. Only the
            // local picker can be reopened, never the spent download plan.
            const code = typeof row?.error === 'string' && /^[A-Z_]{1,64}$/.test(row.error)
              ? row.error : row ? 'PLAN_CHANGED' : 'CHECK_INCOMPLETE'
            const message = el('p', 'error rememberHubError', w.rememberHubFailed)
            message.role = 'alert'
            sheet(w.interruptedHub, message, el('p','muted',code),
              fact(w.repository, safe(fields.repo)), fact(w.revision, fields.revision),
              fact(w.destination, label(drive)), el('p','',w.rememberHubRecovery),
              el('p','muted',w.interruptedHubHint), actions(close(), reopen))
            return
          }
          showSavedHub(row)
        }, 'rememberHub')
        sheet(w.interruptedHub, el('p', '', w[error]),
          fact(w.repository, safe(fields.repo)), fact(w.revision, fields.revision),
          fact(w.destination, label(drive)), el('p', 'muted', w.interruptedHubHint),
          el('p','muted',w.rememberHubHint), actions(close(), remember, reopen))
        return true
      } : null,
      summary: el('div', '',
        el('p', '', title, ' · ', safe(fields.name || m?.name), ' · ', safe(p.destination)),
        p.input.limit ? fact(w.speedLimit, p.input.limit) : null,
        p.input.between ? fact(w.downloadHours, p.input.between) : null,
      ),
    }
    const out = await request(
      'approve',
      exporting ? { hash: p.plan_hash, confirmation: p.destination } : { hash: p.plan_hash },
      p.network
        ? w.downloading
        : saving
          ? w.saveWorking
          : batch || b?.mode === 'create'
            ? w.copyWorking
            : w.working,
    )
    const retained = operation.retained
    operation = null
    if (!out) return
    const target = ['create', 'register'].includes(op) ? out.vault_id : saveDrive.id
    const evidence = alternative ? {fields,drive,sourceDigest:response.sourceDigest} : null
    if (saving && !savedReceiptMatches(out, p, target, evidence)) return problem('CHECK_INCOMPLETE')
    const finish = async () => {
      const keep = (m || batch) && target === active?.id
      if (!keep) {
        query = ''
        filters = {}
      }
      await reload(target, keep ? page : 'models')
      if (keep && m)
        main.querySelectorAll('.tile').forEach((node) => {
          if (node.dataset.id === m.id) node.querySelector('.model')?.focus({ preventScroll: true })
        })
    }
    sheet(
      donors ? format('recoveredOn', { drive: label(d) }) : batch ? w.batchDone : saving
        ? format('savedOk', { drive: label(saveDrive) })
        : b?.mode === 'create'
          ? format('copiedOk', { drive: label(d) })
          : { create: w.createdOk, register: w.registeredOk, repair: w.repairOk, evidence: w.evidenceOk }[op] || w.passed,
      success(safe(fields.name || m?.name || title)),
      alternative ? alternativeEvidence(fields, p, true) : null,
      fact(w.destination, p.destination),
      fact(w.id, out.vault_id),
      out.model_id ? fact(w.identity, out.model_id) : null,
      fact(w.receipt, out.operation_id),
      exporting ? fact(w.identityDigest, out.identity_sha256) : null,
      exporting ? el('p', 'recordReminder', w.keepReference) : null,
      retained ? warning(retained) : null,
      donors ? rescueStats(out) : null,
      b || batch ? el('p', '', donors ? w.checkRecovered : w.copyDone) : null,
      raw(w.technical, out),
      op === 'register' ? el('p', 'muted', w.registerRecordsHint) : null,
      saving ? savedRuntimeOffer(saveDrive, p, out, finish) : null,
      actions(button(w.done, dismiss), saving ? openSavedButton(target, out.model_id, finish) : null,
        saving ? savedProviderButton(saveDrive, p, out, finish) : null,
        op === 'register' ? receiptNext(w.verifyRecords, 'registeredRecords', finish, () =>
          reload(target, 'models', undefined, undefined, verifyRecords)) : null,
        op === 'create' ? receiptKits(out.vault_id, p.destination)
          : b || batch ? receiptKits(d.id, d.path) : null,
        b || batch ? primary(batch ? w.verifyAll : w.verify, () => verifyReview(m, d)) : null),
    )
    afterReceipt = finish
  })
  if (alternative) approve.classList.add('approveAlternative')
  sheet(
    title,
    m || batch ? backupSource(m) : null,
    batch ? warning(batch.some(({ backup }) => backup.same_volume || backup.shared_backing_detected)
      ? w.same : w.uncertain) : null,
    batch?.some(({ backup }) => ['repair', 'reconcile'].includes(backup.mode))
      ? warning(w.repairRisk) : null,
    ...(batch || []).map(({ model, backup, copy_bytes }) => el(
      'section', 'backupRow',
      el('h3', '', safe(model.name)),
      fact(w.identity, model.id),
      fact(w['copy_' + backup.mode], bytes(copy_bytes)),
    )),
    fields.name ? fact(w.name, fields.name) : null,
    exporting ? el('p', '', w.recordScope) : null,
    exporting ? warning(p.evidence_storage === 'unconfirmed' ? w.uncertain : w.same) : null,
    saving && !p.network ? el('p', 'muted', w.saveInfo) : null,
    chatFolder ? el('p', 'chatFolderReview', w.chatFolderScope) : null,
    saving && !p.network ? fact(w.source, p.input.source) : null,
    op === 'import' && p.input.item ? fact(w.item, p.input.item) : null,
    alternative ? alternativeEvidence(fields, p, false) :
      p.network ? fact(w.source, remote?.source_url ?? fields.url) : null,
    remote?.creator ? fact(w.creator, remote.creator) : null,
    remote ? fact(w.uploader, remote.uploader) : null,
    remote
      ? fact(
          w.variant,
          fields.variant === 'original'
            ? w.originalFiles
            : fields.variant === 'archive'
              ? w.allFormats
              : p.input.variant ?? fields.variant,
        )
      : null,
    remote ? fact(w.revision, remote.revision) : null,
    selection ? hubSelection(p,selection) : null,
    helper ? el('section', 'workItem helperDownloadPlan', fact(w.digest,helper.sha256),
      fact(w.weightSize,bytes(helper.weight_bytes)), el('p', 'muted', w.helperDownloadScope)) : null,
    remote ? fact(w.license, remote.licence || w.unknown) : null,
    remote ? el('p', 'muted', safe(remote.licence_review.summary)) : null,
    pendingTemplate ? el('p', 'muted', w.pendingTemplate) : null,
    missing?.length ? warning(w.incompleteSource + ' ' + safe(missing.join(', '))) : null,
    remote
      ? fact(
          w.sourceChecks,
          format('checksByType', {
            sha: remote.selected.filter((f) => f.algorithm === 'sha256').length,
            git: remote.selected.filter((f) => f.algorithm.startsWith('git-')).length,
          }),
        )
      : null,
    remote?.reuse ? success(w.reusing) : null,
    op === 'direct' ? fact(w.checksum, fields.sha256 || w.noChecksum) : null,
    p.network ? fact(w.downloadSize, bytes(p.download_bytes)) : null,
    p.input.limit ? fact(w.speedLimit, p.input.limit) : null,
    p.input.between ? fact(w.downloadHours, p.input.between) : null,
    p.input.between ? el('p', 'muted', w.windowHint) : null,
    d ? fact(w.drive, label(d)) : saving ? fact(w.drive, label(active)) : null,
    ...donorFacts(donors || []),
    fact(w.destination, p.destination),
    p.vault_id ? fact(w.id, p.vault_id) : null,
    saving || exporting ? fact(w.fileCount, web ? 1 : plannedFiles.length) : null,
    fact(w.bytes, bytes(p.copy_bytes)),
    fact(w.peak, bytes(p.peak_bytes)),
    fact(w.available, bytes(p.free_bytes)),
    el('p', 'muted', w.reserve + ' ' + (p.network ? w.remoteReview : w.local)),
    donors ? el('p', '', w.recoveryScope) : null,
    b ? warning(b.same_volume || b.shared_backing_detected ? w.same : w.uncertain) : null,
    op === 'repair' || ['repair', 'reconcile'].includes(b?.mode) ? warning(w.repairRisk) : null,
    saving && !p.network ? warning(w.personal + ' ' + (chatFolder ? w.chatFolderTrust : w.archive)) : null,
    ['create', 'register'].includes(op) ? el('p', '', w[op + 'Info']) : null,
    fact(w.expiry, new Date(p.expires_at * 1000).toLocaleString('en-GB')),
    el(
      'details',
      '',
      el('summary', '', w.files),
      fact(w.bytes, p.copy_bytes),
      fact(w.peak, p.peak_bytes),
      fact(w.available, p.free_bytes),
      web ? fact(w.name, p.input.file) : null,
      remote ? fact(w.repairBytes, bytes(remote.recovery_bytes + remote.index_bytes)) : null,
      p.network
        ? fact(w.retryBytes, bytes(remote?.retry_allowance_bytes ?? p.web_retry_bytes))
        : null,
      ...plannedFiles.slice(0, 100).map((f) => fact(safe(f.path), bytes(f.size))),
      plannedFiles.length > 100 ? el('p', 'muted', w.allFiles) : null,
      raw(w.technical, p),
    ),
    actions(
      button(w.cancel, dismiss),
      edit ? button(p.network ? w.adjust : w.edit, async () => {
        if (web || op === 'hub') {
          if (busy || !reviewing || !approve.isConnected) return
          reviewing = false
          approve.disabled = true
          await request('cancel', {}, null)
          if (!approve.isConnected) return
        }
        edit(fields.name)
      }, op === 'hub' ? 'editHub' : '') : null,
      approve,
    ),
  )
  expireReview(approve, p.expires_at)
}
function expireReview(approve, expires) {
  const timer = setInterval(() => {
    if (!approve.isConnected) {
      clearInterval(timer)
      return
    }
    if (Date.now() >= expires * 1000) {
      clearInterval(timer)
      approve.disabled = true
      approve.before(warning(w.PLAN_EXPIRED))
    }
  }, 500)
}
let afterReceipt
dialog.addEventListener('close', () => {
  if (afterReceipt) {
    const refresh = afterReceipt
    afterReceipt = null
    refresh()
  }
})
theme()
await reload()
