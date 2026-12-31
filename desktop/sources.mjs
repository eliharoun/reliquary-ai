// Bundled recommendations. Opening Browse never contacts the Hub.
const catalog = [
  [
    'Qwen 2.5 Instruct',
    '0.5B · Q4_K_M · GGUF',
    'Qwen/Qwen2.5-0.5B-Instruct-GGUF',
    '9217f5db79a29953eb74d5343926648285ec7e67',
    null,
    'chatUse',
    'qwen2.5-0.5b-instruct-q4_k_m.gguf',
  ],
  [
    'Qwen 2.5',
    '1.5B · Q4_K_M',
    'Qwen/Qwen2.5-1.5B-Instruct-GGUF',
    '91cad51170dc346986eccefdc2dd33a9da36ead9',
    'q4_k_m',
    'chatUse',
  ],
  [
    'DeepSeek R1 Distill',
    '1.5B · Q4_K_M',
    'unsloth/DeepSeek-R1-Distill-Qwen-1.5B-GGUF',
    '3cb4d15544a2a5e07439592b9a0965b6445fbd34',
    null,
    'reasonUse',
    'DeepSeek-R1-Distill-Qwen-1.5B-Q4_K_M.gguf',
  ],
  [
    'Qwen 3.5',
    '2B · Q4_K_M · GGUF',
    'unsloth/Qwen3.5-2B-GGUF',
    'f6d5376be1edb4d416d56da11e5397a961aca8ae',
    null,
    'chatUse',
    'Qwen3.5-2B-Q4_K_M.gguf',
  ],
  [
    'Qwen Coder',
    '1.5B · Q4_K_M',
    'Qwen/Qwen2.5-Coder-1.5B-Instruct-GGUF',
    'f86cb2c1fa58255f8052cc32aeede1b7482d4361',
    'q4_k_m',
    'codeUse',
  ],
  [
    'SmolLM2',
    '135M · Q8_0 · GGUF',
    'bartowski/SmolLM2-135M-Instruct-GGUF',
    '09816acd5d99df7be770d85ea30822623dab342c',
    null,
    'chatUse',
    'SmolLM2-135M-Instruct-Q8_0.gguf',
  ],
  [
    'SmolLM2',
    '135M · Safetensors',
    'HuggingFaceTB/SmolLM2-135M-Instruct',
    '12fd25f77366fa6b3b4b768ec3050bf629380bac',
    'original',
    'smallUse',
  ],
  [
    'SmolVLM',
    '500M · Q8_0 · GGUF',
    'ggml-org/SmolVLM-500M-Instruct-GGUF',
    '72e986006ef53e37cdd3f6d4241c90b0f01df376',
    null,
    'visionUse',
    'SmolVLM-500M-Instruct-Q8_0.gguf',
  ],
]

// These are the publisher counterparts to the specific bundled cards.
// A free-form search result cannot supply a family alias or a revision.
const editions = new Map([
  ['Qwen/Qwen2.5-1.5B-Instruct-GGUF', ['qwen','Qwen/Qwen2.5-1.5B-Instruct',
    '989aa7980e4cf806f80c7fef2b1adb7bc71aa306','qwen2.5-1.5b-instruct-q4_k_m.gguf']],
  ['Qwen/Qwen2.5-Coder-1.5B-Instruct-GGUF', ['qwen-coder','Qwen/Qwen2.5-Coder-1.5B-Instruct',
    '2e1fd397ee46e1388853d2af2c993145b0f1098a','qwen2.5-coder-1.5b-instruct-q4_k_m.gguf']],
  ['unsloth/Qwen3.5-2B-GGUF', ['qwen3.5','Qwen/Qwen3.5-2B','15852e8c16360a2fea060d615a32b45270f8a8fc']],
  ['ggml-org/SmolVLM-500M-Instruct-GGUF', ['smolvlm','HuggingFaceTB/SmolVLM-500M-Instruct',
    '753c1752602b5e739af7a7fa6947a635051897a3',null,'mmproj-SmolVLM-500M-Instruct-f16.gguf']],
])

export function editionPins(card) {
  const row = editions.get(card.repo)
  if (!row || !catalog.some(c => c[2] === card.repo && c[3] === card.revision && c[6] === card.file)) return null
  const [alias,original,revision,weight,projector] = row
  return {alias,original,revision,maker:original.split('/')[0],file:weight || card.file,projector}
}

export function editionChoices(card, info) {
  const pin = editionPins(card)
  if (!pin || info?.family?.alias !== pin.alias || !Array.isArray(info.choices) || info.choices.length !== 2) return null
  const {both_bytes:both,images_extra_bytes:extra} = info.family
  const [chat,original] = info.choices
  if (chat?.repo !== card.repo || chat.revision !== card.revision ||
      original?.repo !== pin.original || original.revision !== pin.revision ||
      !info.choices.every(m => m.creator === pin.maker && m.uploader === m.repo.split('/')[0] &&
        m.unofficial === (m.creator !== m.uploader) && m.restricted === false &&
        (m.licence === null || typeof m.licence === 'string') && typeof m.licence_review?.summary === 'string' &&
        Number.isSafeInteger(m.bytes) && m.bytes > 0) ||
      !Number.isSafeInteger(both) || both !== chat.bytes + original.bytes ||
      (pin.projector ? !Number.isSafeInteger(extra) || extra <= 0 || !Number.isSafeInteger(chat.bytes + extra)
        : extra !== null)) return null
  const compact = {...chat,variant:'gguf',file:pin.file}
  const full = {...original,variant:'original'}
  const choice = (variant,bytes,models) => ({alias:pin.alias,variant,bytes,models})
  return [
    choice('chat', chat.bytes, [compact]),
    ...(pin.projector ? [choice('images', chat.bytes + extra,
      [{...compact,bytes:chat.bytes+extra,projector:pin.projector,extra}])] : []),
    choice('original', original.bytes, [full]),
    choice('both', both, [compact,full]),
  ]
}

function compareEditions(card, pin) {
  const drive = active
  const current = () => drive === active && (!drive || drives.includes(drive)) && !offline
  const load = primary(w.loadEditions, async () => {
    if (!current() || busy || !load.isConnected) return
    const info = await request('familyinfo', {alias:pin.alias}, w.fetchFiles)
    if (!info) return
    const options = editionChoices(card,info)
    if (!current() || !options) return problem('PLAN_CHANGED')
    const buttons = options.map(option => {
      const pick = button(format('editionSize',{name:w['edition_' + option.variant],size:bytes(option.bytes)}),
        () => {
          if (drive && !busy && current() && pick.isConnected) return reviewFamily(drive,option)
        }, 'editionChoice', 'arrow')
      pick.disabled = !drive
      pick.dataset.variant = option.variant
      return pick
    })
    sheet(card.name, drive ? fact(w.drive,driveInfo(drive)) : warning(w.needVault),
      ...info.choices.map((m,i) => el('section','workItem',
        el('strong','',i ? w.edition_original : w.edition_chat),
        fact(w.repository,m.repo), fact(w.creator,m.creator), fact(w.uploader,m.uploader),
        m.unofficial ? warning(w.editionThirdParty) : null,
        fact(w.licence,m.licence || w.unknown), el('p','muted',safe(m.licence_review.summary)),
        fact(w.revision,m.revision))),
      pin.projector ? el('p','',format('editionProjector',{size:bytes(info.family.images_extra_bytes)})) : null,
      drive ? el('p','muted',w.editionReview) : null,el('div','driveChoices',...buttons),
      actions(close(),drive ? null : primary(w.drives,pickDestination)))
  })
  load.classList.add('loadEditions')
  load.disabled = !current()
  sheet(w.compareEditions, el('h3','',card.name), el('p','',w.editionHelp),
    fact(w.edition_chat,card.repo),fact(w.edition_original,pin.original),
    warning(offline ? w.offlineSources : w.editionContact),actions(close(),load))
}

export function starterModels(query = '', labels = {}) {
  // Match alternate spellings locally. Keep decimal points in versions and sizes,
  // and never change the repo, revision or filename passed to the picker.
  const compact = text => text.replace(/[\s_-]+/g, '')
  const terms = query.trim().toLowerCase().split(/\s+/).filter(Boolean)
    .map(term => compact(term === '.gguf' ? 'gguf' : term))
  return catalog.map(([name, variant, repo, revision, preferred, use, file]) =>
    ({name, variant, repo, revision, preferred, use, file}))
    .filter(({name, variant, repo, use, file}) => {
      const fields = [name, variant, repo, labels[use], file].filter(Boolean)
        .map(field => compact(field.toLowerCase()))
      return terms.every(term => term && fields.some(field => field.includes(term)))
    })
}

let offline = true,
  browseQuery = '',
  listing = null
const onlineOps = new Set(['familyinfo', 'reviewfamily', 'checkengines', 'fetchengine', 'hub', 'recommend', 'helperdownload', 'reviewpack', 'direct', 'alternative', 'search', 'repository', 'browse'])
function interruptButton(checking = false) {
  const stop = button(
    checking ? w.stopCheck : w.stopRequest,
    async () => {
      stop.disabled = true
      try {
        await window.webkit.messageHandlers.library.postMessage({ op: 'interrupt' })
        stop.textContent = w.stopping
      } catch {
        stop.disabled = false
      }
    },
    'link',
  )
  return stop
}
function pickDestination() {
  dismiss()
  go('drives')
}
function sourcePage(title) {
  const local = button(w.addFolder, () => choose('save'), 'link folderSource', 'plus')
  const chat = button(w.addChatFolder, () => choose('save', 'chat'), 'link chatFolderSource', 'plus')
  chat.title = w.chatFolderRequirement
  local.disabled = chat.disabled = !active
  title.append(
    el(
      'div',
      'tools',
      button(w.directLink, () => directForm(), 'link webSource'),
      button(w.savedHub, openSavedHub, 'link savedHub'),
      local,
      chat,
    ),
  )
  if (!active)
    main.append(
      el(
        'div',
        'notice',
        icon('drive'),
        el('strong', '', w.needVault),
        button(w.drives, pickDestination, 'link', 'arrow'),
      ),
    )
  const field = el('input', '')
  field.type = 'search'
  field.autocomplete = 'off'
  field.spellcheck = false
  field.placeholder = w.findOnline
  field.value = browseQuery
  field.maxLength = 4096
  field.setAttribute('aria-label', w.findOnline)
  const alert = el('p', 'error')
  alert.role = 'alert'
  const submitLabel = el('span', '')
  const submit = primary(
    submitLabel,
    () => {
      const intent = sourceIntent(field.value)
      if (!intent) {
        alert.textContent = w.badSearch
        field.focus()
      } else if (intent.url) {
        field.value = ''
        browseQuery = ''
        drawSources()
        directForm(intent.url)
      } else if (intent.repo) repository(intent)
      else loadListing({ term: intent.term })
    },
    'search',
  )
  const online = button(w.online, () => loadListing({ order: 'downloads' }), 'link online', 'arrow')
  submit.disabled = online.disabled = offline
  field.oninput = () => {
    alert.textContent = ''
    listing = null
    browseQuery = field.value
    drawSources()
  }
  field.onkeydown = (e) => {
    if (e.key === 'Enter' && !e.isComposing) submit.click()
  }
  const list = el('section', 'sourceList')
  main.append(
    el('div', 'sourceFind', el('label', 'search', icon('search'), field), submit, online),
    el('p', 'muted', offline ? w.offlineSources : w.hubPrivacy),
    active
      ? el('div', 'sourceTools',
          button(w.wishes + ' · ' + collection.wishes.length, wishes, 'link wishes'),
          button(w.planSpace, () => spacePlan(), 'link spacePlan'),
          button(w.sourceChanges, sourceChanges, 'link sourceChanges'),
          button(w.starterPacks, starterPacks, 'link starterPacks'),
        )
      : null,
    alert,
    list,
  )
  function drawSources() {
    const intent = sourceIntent(field.value)
    submitLabel.textContent = intent?.url ? w.openLink : intent?.repo ? w.openRepo : w.searchHub
    const heading = el('div', 'subhead')
    const content = el('div', '')
    list.replaceChildren(heading, content)
    if (listing) {
      const back = button(
        w.catalog,
        () => {
          listing = null
          browseQuery = field.value = ''
          drawSources()
          field.focus()
        },
        'link',
      )
      const sort = el('div', 'sourceTabs')
      if (!listing.term)
        for (const order of ['downloads', 'recent']) {
          const tab = button(
            w[order === 'recent' ? 'recentListings' : order],
            () => loadListing({ order }),
            'link',
          )
          tab.setAttribute('aria-pressed', String(listing.order === order))
          sort.append(tab)
        }
      heading.append(
        el('h2', '', listing.term ? format('foundOnHub', { term: listing.term }) : w.hubNow),
        sort,
        back,
      )
      const results = listing.rows
      if (!results.length) content.append(el('p', 'muted', w.noResults))
      for (const result of results) {
        const [owner, name] = result.repo.split('/')
        const view = button(
          result.restricted ? w.gated : w.viewFiles,
          () => repository({ repo: result.repo, revision: 'main' }),
          'link',
          'arrow',
        )
        view.disabled = result.restricted || offline
        view.setAttribute('aria-label', view.textContent + ' · ' + safe(result.repo))
        content.append(
          el(
            'article',
            'driveRow',
            el(
              'div',
              '',
              el('h3', '', safe(name)),
              el(
                'p',
                'muted',
                safe(owner),
                result.downloads == null
                  ? ''
                  : ' · ' + format('hubCount', { count: result.downloads.toLocaleString('en') }),
              ),
            ),
            view,
          ),
        )
      }
    } else {
      heading.append(el('h2', '', w.curated), el('span', 'muted', w.bundled))
      const grid = el('div', 'grid sourceGrid')
      content.append(grid)
      for (const card of starterModels(field.value, w)) {
        const {name, variant, repo, revision, preferred, use, file} = card
        const open = button(
          cover({ name, content_id: revision }),
          () => repository({ repo, revision, preferred, file }),
          'sourceCard',
        )
        open.append(
          el('span', 'sourceName', name, icon('arrow')),
          el('span', 'muted', w[use] + ' · ' + variant),
          el('span', 'muted', repo.split('/')[0]),
        )
        open.setAttribute('aria-label', name + ' · ' + variant + ' · ' + w.viewFiles)
        open.disabled = offline
        const pin = editionPins(card)
        const row = el('div','sourceEdition',open)
        if (pin) {
          const compare = button(w.compareEditions, () => compareEditions(card,pin), 'link compareEditions')
          compare.dataset.alias = pin.alias
          compare.setAttribute('aria-label',w.compareEditions+' · '+name+' · '+variant)
          row.append(compare)
        }
        grid.append(row)
      }
      if (!grid.childElementCount) grid.append(el('p', 'empty muted', w.noLocalMatch))
    }
  }
  drawSources()
  const tools = el('div', 'cacheTools')
  for (const kind of ['ollama', 'lmstudio', 'hf_cache']) {
    const tool = button(w[kind], () => librarySource(kind), 'link', 'layers')
    tool.disabled = !active
    tools.append(tool)
  }
  main.append(el('div', 'subhead', el('h2', '', w.localLibraries)), tools)
}
async function loadListing(fields) {
  const rows = await request(fields.term ? 'search' : 'browse', fields, w.searching)
  if (!rows) return
  browseQuery = fields.term ? browseQuery : ''
  listing = { ...fields, rows }
  dismiss()
  render()
  const heading = main.querySelector('.sourceList h2')
  heading.tabIndex = -1
  heading.focus()
  live.textContent = format('resultCount', { count: rows.length })
}
function transferSettings(direct = false, saved) {
  const rate = el('input', 'rename speedLimit')
  rate.type = 'number'
  rate.min = '1'
  rate.max = '10000'
  rate.step = '1'
  rate.placeholder = w.unlimited
  const start = el('input', 'rename windowStart')
  const end = el('input', 'rename windowEnd')
  start.type = end.type = 'time'
  if (saved?.limit) rate.value = saved.limit.slice(0,-4)
  if (saved?.between) [start.value,end.value] = saved.between.split('-')
  const error = el('p', 'error')
  error.role = 'alert'
  const details = el(
    'details', 'transferSettings',
    el('summary', '', w.downloadSettings),
    el('label', '', w.speedLimit, rate),
    el('div', 'hours',
      el('label', '', w.windowStart, start),
      el('label', '', w.windowEnd, end),
    ),
    el('p', 'muted', w.windowHint),
    direct ? el('p', 'muted', w.windowDirect) : null,
    error,
  )
  function read(sha) {
    const invalid = (input, message) => {
      details.open = true
      error.textContent = message
      input.focus()
    }
    error.textContent = ''
    const fields = {}
    if (!rate.validity.valid || (rate.value && !/^[0-9]+$/.test(rate.value)))
      return invalid(rate, w.badRate)
    if (rate.value) fields.limit = Number(rate.value) + 'MB/s'
    if (!start.validity.valid || !end.validity.valid)
      return invalid(start.validity.valid ? end : start, w.badWindow)
    if (start.value || end.value) {
      if (!start.value || !end.value || start.value === end.value)
        return invalid(start.value ? end : start, w.badWindow)
      if (direct && !sha) return invalid(start, w.windowDirect)
      fields.between = start.value + '-' + end.value
    }
    return fields
  }
  if (saved?.limit || saved?.between) details.open = true
  return { details, read }
}
export function hubPatterns(raw) {
  if (typeof raw !== 'string' || raw.length > 4096) return null
  const utf8 = new TextEncoder()
  const lines = raw.split('\n')
  if (raw.endsWith('\n')) lines.pop()
  if (lines.length > 32 || utf8.encode(raw).length > 4096) return null
  const patterns = lines.map(line => line.trim()).filter(Boolean)
  if (patterns.some(line => utf8.encode(line).length > 1024 ||
    /[\\\p{Cc}\p{Cs}\u061c\u200b-\u200f\u2028-\u202e\u2066-\u2069]/u.test(line) ||
    line.split('/').some(part => !part || part === '.' || part === '..'))) return null
  return patterns.join('\n')
}

function hubFilters(saved) {
  const include = el('textarea','rename hubInclude')
  const exclude = el('textarea','rename hubExclude')
  include.value = saved?.include || ''
  exclude.value = saved?.exclude || ''
  for (const input of [include,exclude]) {
    input.rows = 3
    input.spellcheck = false
    input.autocomplete = 'off'
    input.setAttribute('autocorrect','off')
    input.setAttribute('autocapitalize','none')
  }
  const error = el('p','error hubFilterError')
  error.role = 'alert'
  const details = el('details','hubFilters',el('summary','',w.hubFilters),
    el('p','',w.hubFilterScope), el('p','muted',w.hubFilterHint),
    el('label','',w.hubInclude,include),el('label','',w.hubExclude,exclude),error)
  function read() {
    const fields = {}
    error.textContent = ''
    for (const [name,input] of Object.entries({include,exclude})) {
      const value = hubPatterns(input.value)
      input.setAttribute('aria-invalid',String(value === null))
      if (value === null) {
        details.open = true
        error.textContent = w.hubFilterError
        input.focus()
        return null
      }
      if (value) fields[name] = value
    }
    return fields
  }
  if (include.value || exclude.value) details.open = true
  return {details,read}
}

// Account for every previously listed path exactly once, including zero-byte files.
export function hubReviewSummary(p,fields,drive,files) {
  const i = p?.input, r = p?.remote
  if (!alertUUID(drive?.id) || fields.drive !== drive.id || p?.vault_id !== drive.id ||
    p.destination !== drive.path || !alertUUID(p.plan_id) || typeof p.plan_hash !== 'string' ||
    !/^[a-f0-9]{64}$/.test(p.plan_hash) || p.version !== 1 || p.caller !== 'desktop' ||
    p.effect !== 'costly' || p.network !== true || p.offline !== false || p.execution !== false ||
    p.permanent !== false || p.disclosure !== false || p.trust_change !== false ||
    !Array.isArray(p.files) || p.files.length || i?.action !== 'hub' ||
    i.repo !== fields.repo || i.variant !== fields.variant || i.revision !== fields.revision ||
    !/^[a-f0-9]{40}$/.test(i.revision) || i.limit !== fields.limit || i.between !== fields.between ||
    Object.keys(i).some(k => !['action','name','repo','revision','variant','include','exclude','limit','between'].includes(k)) ||
    r?.revision !== i.revision || r.source_url !== 'https://huggingface.co/'+i.repo+'/tree/'+i.revision ||
    !Array.isArray(r.missing) || typeof r.licence_review?.summary !== 'string' ||
    !Array.isArray(r.selected) || !r.selected.length || !Array.isArray(r.excluded) ||
    !Array.isArray(files) || r.selected.length+r.excluded.length !== files.length) return null
  for (const key of ['include','exclude']) {
    if (fields[key] !== undefined && (!fields[key] || hubPatterns(fields[key]) !== fields[key])) return null
    const requested = fields[key] === undefined ? [] : fields[key].split('\n')
    if (!Array.isArray(i[key]) || i[key].length !== requested.length ||
      i[key].some((value,index) => value !== requested[index])) return null
  }
  const pending = new Map()
  for (const f of files) {
    if (typeof f?.path !== 'string' || !f.path || !Number.isSafeInteger(f.size) || f.size < 0 ||
      pending.has(f.path)) return null
    pending.set(f.path,f.size)
  }
  let total = 0
  for (const f of r.selected) {
    if (!f || pending.get(f.path) !== f.size || !pending.delete(f.path) ||
      !['sha256','git-blob-sha1','git-blob-sha256'].includes(f.algorithm) || typeof f.hash !== 'string' ||
      !(f.algorithm === 'git-blob-sha1' ? /^[a-f0-9]{40}$/ : /^[a-f0-9]{64}$/).test(f.hash)) return null
    total += f.size
  }
  if (!Number.isSafeInteger(total) || total !== r.bytes || p.copy_bytes !== p.download_bytes ||
    (r.reuse && !alertUUID(r.reuse.model_id)) || p.download_bytes !== (r.reuse ? 0 : total)) return null
  const groups = new Map()
  let omitted = 0
  for (const row of r.excluded) {
    if (!Array.isArray(row) || row.length !== 3) return null
    const [path,size,reason] = row
    if (!['excluded','unselected','other_variant_or_optional','redundant'].includes(reason) ||
      pending.get(path) !== size || !pending.delete(path)) return null
    const group = groups.get(reason) || {reason,count:0,bytes:0}
    group.count++
    group.bytes += size
    omitted += size
    groups.set(reason,group)
  }
  if (pending.size || !Number.isSafeInteger(omitted)) return null
  return {count:r.excluded.length,bytes:omitted,groups:[...groups.values()]}
}

// Only the local picker can be reused. A new lookup, plan and approval
// are required even when the interrupted plan has not yet expired.
export function canReopenHub(p, fields, drive, files, active, offline, error) {
  return (error === 'CANCELLED' || error === 'TRANSFER_PAUSED') && offline === false && active === drive &&
    typeof fields?.repo === 'string' && !!fields.repo &&
    typeof fields.variant === 'string' && !!fields.variant &&
    hubReviewSummary(p, fields, drive, files) !== null && !('reuse' in p.remote)
}

// A spent web plan can only lead back to the current in-memory editor.
// Recheck its binding even after expiry. Submitting the form creates a new plan.
export function canReopenWeb(op, drive, active, offline, error, matches) {
  return (op === 'direct' || op === 'alternative') && (error === 'CANCELLED' || error === 'TRANSFER_PAUSED') &&
    offline === false && !!drive && active === drive && matches() === true
}

export function savedHubMatches(row, summary) {
  if (!row || !alertUUID(row.drive) || !alertUUID(row.job) ||
      typeof row.digest !== 'string' || !/^[a-f0-9]{64}$/.test(row.digest) ||
      typeof row.revision !== 'string' || !/^[a-f0-9]{40}$/.test(row.revision) ||
      typeof row.repo !== 'string' || !/^[\w.-]+\/[\w.-]+$/.test(row.repo) ||
      row.repo.split('/').some(part => part === '.' || part === '..' || part.length > 128)) return false
  if (summary === undefined) return Object.keys(row).length === 5
  if (!savedHubMatches(summary) || Object.keys(summary).some(k => summary[k] !== row[k]) ||
      Object.keys(row).some(k => !(Object.hasOwn(summary,k) || ['variant','include','exclude','limit','between'].includes(k))) ||
      typeof row.variant !== 'string' || !row.variant || new TextEncoder().encode(row.variant).length > 4096 ||
      /[\p{Cc}\p{Cs}\u061c\u200b-\u200f\u2028-\u202e\u2066-\u2069]/u.test(row.variant)) return false
  for (const key of ['include','exclude'])
    if (key in row && (typeof row[key] !== 'string' || hubPatterns(row[key]) !== row[key])) return false
  if ('limit' in row && (typeof row.limit !== 'string' || !/^(?:[1-9][0-9]{0,3}|10000)MB\/s$/.test(row.limit))) return false
  if ('between' in row && (typeof row.between !== 'string' ||
      !/^(?:[01]\d|2[0-3]):[0-5]\d-(?:[01]\d|2[0-3]):[0-5]\d$/.test(row.between) ||
      row.between.slice(0,5) === row.between.slice(6))) return false
  return true
}

async function openSavedHub() {
  const row = await request('savedhub')
  if (row?.empty === true) return sheet(w.savedHub, el('p','',w.savedHubEmpty), actions(close()))
  if (row) showSavedHub(row)
}

function showSavedHub(row) {
  if (!savedHubMatches(row)) return problem('PLAN_CHANGED')
  const drive = active
  const selected = drive?.id === row.drive
  const current = node => !busy && !reviewing && dialog.open && node.isConnected && !node.disabled
  const review = primary(w.reviewInterruptedHub, async () => {
    if (!current(review) || !selected || drive !== active) return
    const saved = await request('restorehub', {drive:row.drive,digest:row.digest})
    if (!saved) return
    if (drive !== active || !savedHubMatches(saved,row)) return problem('PLAN_CHANGED')
    const fetch = primary(w.fetchSavedHub, () => {
      if (!current(fetch) || offline || drive !== active) return
      return repository({repo:row.repo, revision:row.revision}, saved)
    })
    fetch.classList.add('fetchSavedHub')
    fetch.disabled = offline
    sheet(w.savedHub, fact(w.repository,row.repo), fact(w.revision,row.revision),
      fact(w.destination,label(drive)), fact(w.variant,saved.variant),
      ...['include','exclude'].flatMap(key => saved[key] ? saved[key].split('\n').map(pattern =>
        fact(key === 'include' ? w.hubInclude : w.hubExclude,pattern)) : []),
      saved.limit ? fact(w.speedLimit,saved.limit) : null,
      saved.between ? fact(w.downloadHours,saved.between) : null,
      el('p','muted',offline ? w.savedHubOffline : w.fetchSavedHubHint), actions(close(),fetch))
  })
  review.classList.add('savedHubReview')
  const forget = button(w.forgetHub, () => {
    if (!current(forget)) return
    const input = el('input','rename forgetHubInput')
    input.autocomplete = 'off'
    input.spellcheck = false
    const remove = button(w.forgetHub, async () => {
      if (!current(remove) || input.value !== 'REMOVE') return
      remove.disabled = true
      const result = await request('forgethub',{digest:row.digest,confirmation:input.value})
      if (result?.removed === true) return dismiss()
      if (result) problem('PLAN_CHANGED')
    },'danger confirmForgetHub')
    remove.disabled = true
    input.oninput = () => { remove.disabled = input.value !== 'REMOVE' }
    sheet(w.forgetHub, fact(w.repository,row.repo),fact(w.revision,row.revision),
      el('p','',w.forgetHubHint),el('label','',w.forgetHubConfirm,input),actions(close(),remove))
  },'link forgetHub')
  sheet(w.savedHub, fact(w.repository,row.repo),fact(w.revision,row.revision),
    fact(w.destination,drives.find(d => d.id === row.drive)?.label || row.drive),
    el('p','muted',selected ? w.savedHubHint : w.savedHubSelect),
    actions(close(),forget,selected ? review : button(w.drives,pickDestination,'link')))
}

const hubPageSize = 16
export function hubOmissionPage(rows,index) {
  return rows.slice(index*hubPageSize,(index+1)*hubPageSize)
}

function hubSelection(p,summary) {
  const section = el('section','workItem hubSelection')
  for (const [label,list] of [[w.hubInclude,p.input.include],[w.hubExclude,p.input.exclude]])
    for (const pattern of list) section.append(fact(label,pattern))
  if (!summary.count) return section.childElementCount ? section : null
  const amount = row => format('hubOmittedAmount',{count:row.count,size:bytes(row.bytes),bytes:row.bytes})
  const rows = el('div','')
  const position = el('span','muted')
  position.role = 'status'
  let index = 0
  const pages = Math.ceil(summary.count/hubPageSize)
  const prev = button(w.savedPrevious,() => render(index-1),'hubOmissionPrevious')
  const next = button(w.savedNext,() => render(index+1),'hubOmissionNext')
  function render(current) {
    index = current
    position.textContent = format('hubOmissionPage',{page:index+1,pages})
    prev.disabled = index === 0
    next.disabled = index === pages-1
    rows.replaceChildren(...hubOmissionPage(p.remote.excluded,index).map(([path,size,reason]) =>
      el('div','hubOmissionRow',fact(w['hubReason_'+reason],path),el('div','muted',format('sizeBytes',{count:size})))))
  }
  render(0)
  section.append(el('div','hubOmissions',fact(w.hubOmitted,amount(summary)),
    ...summary.groups.map(group => fact(w['hubReason_'+group.reason],amount(group))),
    el('details','hubOmissionDetails',el('summary','',w.hubOmissionFiles),rows,
      pages > 1 ? el('div','hubOmissionNav',prev,position,next) : null)))
  return section
}

async function repository({ repo, revision, file, preferred }, saved) {
  const drive = active
  const current = () => active === drive && offline === false
  if (!current()) return problem('SOURCE_UNAVAILABLE')
  const info = await request('repository', { repo, revision }, w.fetchFiles)
  if (!info) return
  if (!current()) return problem('PLAN_CHANGED')
  const options = modelOptions(info.files)
  const picker = el('select', 'rename variant')
  const initial = saved ? options.find(o => o.value === saved.variant) : initialOption(options, file, preferred)
  if (saved && (!initial || saved.drive !== drive?.id || info.repo !== saved.repo ||
      info.revision !== saved.revision)) return problem('PLAN_CHANGED')
  if (!initial) {
    const placeholder = el('option', '', w.selectVariant)
    placeholder.value = ''
    placeholder.disabled = placeholder.selected = true
    picker.append(placeholder)
  }
  for (const option of options) {
    const name = option.name || w[option.value === 'original' ? 'originalFiles' : 'allFormats']
    const item = el('option', '', safe(name) + ' · ' + bytes(option.size))
    item.value = option.value
    item.selected = option === initial
    picker.append(item)
  }
  const note = el('p', 'muted')
  const settings = transferSettings(false, saved)
  const filters = hubFilters(saved)
  const review = primary(w.reviewDownload, () => {
    if (busy || reviewing || !dialog.open || !review.isConnected || review.disabled ||
        !picker.isConnected || !picker.value) return
    if (!drive || !current()) return problem('PLAN_CHANGED')
    const limits = settings.read()
    if (!limits) return
    const patterns = filters.read()
    if (!patterns) return
    return plan(
      'hub',
      { drive: drive.id, repo: info.repo, revision: info.revision, variant: picker.value, ...limits, ...patterns },
      null,
      null,
      null,
      show,
      null,
      null,
      info.files,
    )
  })
  picker.onchange = () => {
    review.disabled = !picker.value
    note.textContent = !picker.value
      ? w.missingVariant
      : picker.value === 'archive'
        ? w.wholeWarning
        : w.variantNote
  }
  picker.onchange()
  const show = () => {
    if (!current()) return problem('PLAN_CHANGED')
    sheet(
      w.selectFiles,
      fact(w.repository, info.repo),
      fact(w.revision, info.revision),
      fact(w.license, info.licence || w.unknown),
      !info.creator ? el('p', 'muted', w.creatorUnknown) : fact(w.creator, info.creator),
      el('label', '', w.variant, picker),
      note,
      filters.details,
      settings.details,
      el(
        'details',
        '',
        el('summary', '', format('inRepo', { count: info.files.length })),
        ...info.files.slice(0, 100).map((f) => fact(safe(f.path), bytes(f.size))),
        raw(w.technical, info.files),
      ),
      drive && !collection.wishes.includes(info.repo)
        ? button(
            w.addWish,
            () => managementReview('wish', drive, null, { repo: info.repo }),
            'link',
          )
        : null,
      actions(close(), drive ? review : primary(w.drives, pickDestination)),
    )
  }
  show()
}
function directForm(url = '') {
  const settings = transferSettings(true)
  const link = el('input', 'rename directURL')
  link.type = 'url'
  link.autocomplete = 'off'
  link.placeholder = 'https://…'
  link.value = url
  const digest = el('input', 'rename directSHA')
  digest.autocomplete = 'off'
  digest.spellcheck = link.spellcheck = false
  const alternative = el('input', 'useAlternative')
  alternative.type = 'checkbox'
  const field = (cls, placeholder) => {
    const input = el('input', 'rename ' + cls)
    input.placeholder = placeholder
    input.autocomplete = 'off'
    input.spellcheck = false
    return input
  }
  const repo = field('alternativeRepo', 'owner/model')
  const revision = field('alternativeRevision', w.alternativeCommit)
  const path = field('alternativePath', 'folder/model.gguf')
  const error = el('p', 'error alternativeError')
  error.role = 'alert'
  const submit = () => {
    const value = link.value.trim()
    const sha = digest.value.trim().toLowerCase()
    if (!sourceIntent(value)?.url || (sha && !/^[a-f0-9]{64}$/.test(sha))) {
      error.textContent = w.badLink
      return
    }
    const fields = {url:value, ...(sha ? {sha256:sha} : {})}
    if (alternative.checked) {
      Object.assign(fields, {repo:repo.value.trim(), revision:revision.value.trim().toLowerCase(), path:path.value.trim()})
      if (!validAlternative(fields)) {
        error.textContent = w.alternativeInvalid
        return
      }
    }
    error.textContent = ''
    const limits = settings.read(sha)
    if (!limits) return
    plan(alternative.checked ? 'alternative' : 'direct', {...fields,...limits}, null, null, null, show)
  }
  const show = () => {
    const use = alternative.checked
    const next = primary(use ? w.checkAlternative : w.reviewDownload, submit)
    if (use) next.classList.add('reviewAlternative')
    next.disabled = offline
    sheet(
      w.directLink,
      el('p', 'muted', use ? w.alternativeDisclosure : w.anonymous),
      el('label', '', w.fileUrl, link),
      el('label', '', use ? w.alternativeSHA : w.optionalHash, digest),
      el('label', 'check', alternative, w.useAlternative),
      use ? el('section', 'workItem',
        el('p', '', w.alternativeHelp),
        el('label', '', w.repository, repo),
        el('label', '', w.savedPin, revision),
        el('label', '', w.alternativeFile, path)) : null,
      error,
      settings.details,
      actions(close(), active ? next : primary(w.drives, pickDestination)),
    )
  }
  alternative.onchange = () => {
    error.textContent = ''
    show()
    if (alternative.checked) repo.focus()
    else alternative.focus()
  }
  show()
  link.focus()
}
function alternativeEvidence(fields, p, saved) {
  return el('section', 'workItem ' + (saved ? 'alternativeSaved' : 'alternativeReview'),
    el('h3', '', saved ? w.alternativeSaved : w.alternativeEvidence),
    fact(w.repository, fields.repo), fact(w.savedPin, fields.revision),
    fact(w.alternativeFile, fields.path), fact(w.alternativeSHA, fields.sha256),
    fact(w.bytes, p.download_bytes), fact(w.fileUrl, fields.url),
    el('p', 'muted', saved ? w.alternativeReceipt : w.alternativeScope))
}
function librarySource(kind) {
  async function scan(custom) {
    if (custom && !(await request('choose', {}, null))) return
    const data = await request(custom ? 'discoverfolder' : 'discover', { kind }, w.scanning)
    if (!data) return
    const hasModels = data.candidates.length > 0
    sheet(
      w[kind],
      hasModels ? el('p', 'muted', w.localReview) : el('p', '', w.noCandidates),
      hasModels ? localLibraryPicker(data.candidates, (_, index) => plan('import', {index})) : null,
      actions(
        close(),
        button(w.customRoot, () => scan(true), 'link'),
      ),
    )
  }
  sheet(
    w[kind],
    el('p', '', w.localRead),
    actions(
      close(),
      button(w.customRoot, () => scan(true), 'link'),
      primary(w.scanLocal, () => scan(false)),
    ),
  )
}

function spacePlan(previous = {}) {
  const drive = active
  const size = el('input', 'rename spaceSize')
  size.type = 'number'
  size.required = true
  size.min = '1'
  size.max = '4096'
  size.value = previous.size?.slice(0, -2) ?? '250'
  const options = drives.filter((d) => d !== active && d.free != null && !d.trashed)
  const target = el('select', 'spaceTarget', new Option(w.hypothetical, ''))
  for (const d of options)
    target.add(new Option(label(d) + ' · ' + format('free', { size: bytes(d.free) }), d.id))
  target.value = previous.target ?? ''
  const priority = el('select', 'spacePriority',
    new Option(w.backupsFirst, 'backups'), new Option(w.modelsFirst, 'models'))
  priority.value = previous.priority ?? 'backups'
  const uses = el('fieldset', 'spaceUses', el('legend', '', w.spaceUses))
  const choices = Object.entries(w.useNames).map(([id, title]) => {
    const input = el('input', '')
    input.type = 'checkbox'
    input.value = id
    input.checked = (previous.uses ?? 'coding,writing').split(',').includes(id)
    uses.append(el('label', 'option', input, title))
    return input
  })
  const mode = el('select', 'spaceRuntimeMode', new Option(w.spaceRuntimeNone, ''),
    new Option(w.spaceRuntimeInstalled, 'installed'), new Option(w.spaceRuntimeFolder, 'folder'))
  mode.value = previous.mode ?? ''
  const version = el('input', 'rename spaceRuntimeVersion')
  const key = el('input', 'rename spaceRuntimeKey')
  version.value = previous.version ?? ''
  version.placeholder = w.installExample
  key.value = previous.key ?? ''
  for (const field of [version,key]) {
    field.autocomplete = 'off'
    field.spellcheck = false
  }
  const selection = el('select', 'spaceRuntimeSelection')
  for (const id of ['standard','extended',...extendedTargets.filter(t => !t.endsWith('-cudart'))])
    selection.add(new Option(w.installTargets[id],id))
  selection.value = previous.selection ?? 'standard'
  const scope = el('p', 'muted')
  const platforms = el('p', 'muted')
  const runtime = el('div', '', scope, el('label', '', w.installRelease, version),
    el('label', 'filterField', w.spaceRuntimePlatforms, selection), platforms,
    el('label', '', w.runtimeKey, key), el('p', 'muted', w.spaceRuntimeKeyHint))
  const error = el('p', 'error spaceRuntimeError')
  error.role = 'alert'
  const update = () => {
    runtime.hidden = !mode.value
    scope.textContent = mode.value === 'folder' ? w.spaceRuntimeChoose :
      (target.value ? w.spaceRuntimeAtTarget : w.spaceRuntimeAtSource)
    platforms.textContent = installTargets(selection.value).join(' · ')
    error.textContent = ''
  }
  mode.onchange = target.onchange = selection.onchange = update
  update()
  for (const field of [version,key]) field.oninput = () => {
    field.removeAttribute('aria-invalid')
    error.textContent = ''
  }
  const invalid = (field,message) => {
    field.setAttribute('aria-invalid','true')
    error.textContent = message
    field.focus()
  }
  const calculate = primary(w.calculateSpace, async () => {
    if (busy || !calculate.isConnected || active !== drive) return
    if (!size.reportValidity()) return
    const goals = choices.filter((c) => c.checked).map((c) => c.value)
    if (!goals.length) {
      error.textContent = w.needUse
      choices[0].focus()
      return
    }
    const fields = {
      size: size.valueAsNumber + 'GB', uses: goals.join(','), priority: priority.value,
      ...(target.value ? { target: target.value } : {}),
    }
    const destination = options.find(d => d.id === fields.target)
    const edit = () => spacePlan(fields)
    if (mode.value) {
      const tag = version.value.trim(), publicKey = kitPublicKey(key.value)
      if (!stableRuntime(tag) || tag.slice(1).split('.').some(n => Number(n) > 4294967295))
        return invalid(version,w.installVersionInvalid)
      if (!publicKey) return invalid(key,w.kitKeyInvalid)
      Object.assign(fields, {drive:drive.id, mode:mode.value, version:tag, key:publicKey, selection:selection.value})
      const result = await request('runtimeplan', fields, w.spaceRuntimeChecking, edit)
      if (result === undefined) return
      if (result === false && fields.mode === 'folder') return edit()
      if (active !== drive || !runtimePlanMatches(result, fields))
        return problem('PLAN_CHANGED', edit, null, false, true)
      return spaceResult(result.plan, destination, edit, result)
    }
    const result = await request('spaceplan', fields, w.ready, edit)
    if (result) spaceResult(result, destination, edit)
  })
  sheet(w.planSpace,
    el('p', 'muted', format('plannerHint', { drive: label(active) })),
    el('label', 'filterField', w.spaceTarget, target),
    el('label', '', w.spaceLimit, size),
    el('label', 'filterField', w.spacePriority, priority),
    uses, el('label', 'filterField', w.spaceRuntime, mode), runtime, error, actions(close(), calculate),
  )
}

function spaceRuntimeResult({plan:p, signer}, destination, budget) {
  const r = p.engine
  const amount = n => format('spaceRuntimeBytes', { size:bytes(n), exact:n.toLocaleString() })
  return el('section', 'workItem spaceRuntimeResult',
    el('strong', '', w.spaceRuntime + ' · ' + r.version),
    fact(w.drive, label(destination ?? active)),
    r.installed ? el('p', '', destination ? w.spaceRuntimeAtTarget : w.spaceRuntimeAtSource) :
      fact(w.source, w.spaceRuntimeFolder),
    r.reuse_staged ? el('p', '', w.spaceRuntimeReuse) : null,
    fact(w.spaceRuntimeCost, amount(p.engine_bytes)),
    p.engine_shortfall_bytes ? el('div', 'spaceRuntimeShortfall',
      warning(format('spaceRuntimeShort', {size:amount(p.engine_shortfall_bytes)}))) : null,
    fact(w.spaceRuntimeLeft, bytes(Math.max(0,budget - p.engine_bytes))),
    fact(w.spaceRuntimePlatforms, r.targets.join(' · ')),
    fact(w.installSigner, signer), fact(w.runtimeCommit, r.commit),
    r.missing_digests.length ? warning(w.installDigestWarning) : null,
    ...r.missing_digests.map(name => fact(w.runtimeNoDigest, name)),
    el('p', 'muted', w.spaceRuntimeLimits))
}

function spaceResult(p, destination, edit, runtime = null) {
  const names = (ids) => ids.map((id) => w.useNames[id]).join(', ')
  const v = p.volume
  const budget = v?.budget_bytes ?? Math.max(0, p.capacity_bytes - p.reserve_bytes)
  const copies = p.copies.filter((c) => c.proposed)
  const copyCost = copies.reduce((sum, c) => sum + c.peak_bytes, 0)
  const choices = p.recommendations.filter((r) => r.covers.length || r.additional)
  const skipped = p.recommendations.filter((r) => !r.covers.length && !r.additional)
  const models = new Map(collection.models.map((m) => [m.content_id, m]))
  sheet(w.planSpace,
    el('div', 'spaceResult',
      fact(w.spaceTarget, destination ? label(destination) : w.hypothetical),
      fact(w.spaceLimitLabel, bytes(p.capacity_bytes)),
      v ? fact(w.available, bytes(v.available_bytes)) : null,
      fact(w.afterReserve, bytes(budget)),
      runtime ? spaceRuntimeResult(runtime, destination, budget) : null,
      fact(w.modelPeak, bytes(p.new_peak_bytes)),
      fact(w.copyPeak, bytes(copyCost)),
      el('p', 'muted', format(runtime ? 'spaceRuntimeDate' : 'catalogDate', { date: p.observed_utc })),
      v && (v.same_volume || v.shared_backing_detected || !v.independence_confirmed)
        ? warning(w.noIndependentSpace) : null,
      p.uncovered.length
        ? el('div', 'spaceGap', warning(format('spaceMissing', { uses: names(p.uncovered) }))) : null,
      ...choices.map((r) => el('section', 'workItem spaceChoice',
        el('strong', '', safe(r.repo)),
        el('p', '', r.additional ? w.extraChoice : names(r.covers)),
        r.present ? el('p', '', w.alreadyPresent) : fact(w.peak, bytes(r.peak_bytes)),
        fact(w.licence, r.licence),
        fact(w.memoryMin, bytes(r.memory_floor_bytes)),
        fact(w.modelFilesSize, bytes(r.data_bytes)),
        fact(w.repairBytes, bytes(r.repair_bytes)),
        raw(w.files, { revision: r.revision, files: r.files }),
        !r.present ? el('div', 'sourceTools',
          !collection.wishes.includes(r.repo)
            ? button(w.addWish, () => managementReview('wish', active, null, { repo: r.repo }), 'link')
            : null,
          offline ? null : button(
            w.preparePinned, () => pinnedDownload(r, destination ?? active), 'link pinnedReview', 'arrow',
          ),
        ) : null,
      )),
      skipped.length ? el('details', '', el('summary', '', w.otherChoices),
        el('p', 'muted', w.choiceRule),
        ...skipped.map((r) => fact(r.repo, r.present ? w.alreadyPresent : bytes(r.peak_bytes))),
      ) : null,
      p.extra_device_bytes ? fact(w.separateCost, bytes(p.extra_device_bytes)) : null,
      p.copies.length ? el('details', '', el('summary', '', w.currentProtection),
        ...p.copies.map((c) => fact(models.get(c.content_id)?.name ?? c.content_id,
          w.spaceLoss[c.volume_loss ?? 'hypothetical'])),
      ) : null,
      ...copies.map((c) => {
        const model = models.get(c.content_id)
        return el('section', 'workItem',
          el('strong', '', safe(model?.name ?? c.content_id)),
          fact(w.copyPeak, bytes(c.peak_bytes)),
          model && destination ? button(w.reviewCopySpace, () =>
            plan('copy', { model: model.id, target: destination.id }, model, destination), 'link') : null,
        )
      }),
      raw(w.technical, p),
    ),
    actions(close(), button(w.adjustPlan, edit, 'editSpace')),
  )
}

function pinnedDownload({ repo, revision, files }, destination) {
  const settings = transferSettings()
  const review = primary(w.reviewDownload, () => {
    const limits = settings.read()
    if (limits) plan(
      'recommend', { repo, revision, target: destination.id, ...limits },
      null, destination, null, show,
    )
  })
  function show() {
    sheet(w.preparePinned,
      fact(w.source, repo),
      fact(w.drive, driveInfo(destination)),
      fact(w.revision, revision),
      ...files.map((file) => fact(file.path, bytes(file.size))),
      el('p', 'muted', w.pinnedHint),
      settings.details,
      actions(button(w.cancel, dismiss), review),
    )
  }
  show()
}

function sourceTarget(t) {
  return el('div', 'sourceTarget',
    el('strong', '', safe(t.repo)),
    t.pin ? fact(w.savedPin, t.pin) : el('p', 'muted', w.wishes),
  )
}
function sourceObservation(row) {
  const state = row.uncertain ? w.sourceUncertain
    : row.restricted ? w.sourceRestricted
    : row.pin_available === false ? w.pinUnavailable : w.sourceAvailable
  return el('section', 'workItem sourceObservation',
    sourceTarget(row.target),
    row.changed ? el('p', 'muted', w.sourceChanged) : null,
    row.uncertain || row.restricted || row.pin_available === false
      ? warning(state) : el('p', '', state),
    row.revision ? fact(w.latestRevision, row.revision) : null,
    row.licence ? fact(w.licence, row.licence) : null,
  )
}
const alertUUID = value => typeof value === 'string' &&
  /^[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(value)

export function sourceAlertState(result, drive) {
  return alertUUID(drive) && result?.vault_id === drive && Object.keys(result).length === 2 &&
    ['on','off','changed'].includes(result.state) ? result.state : null
}

export function alertPlanMatches(p, drive, enable) {
  if (!alertUUID(drive) || p?.vault_id !== drive || !alertUUID(p.plan_id) || p.plan_id === drive ||
      p.version !== 1 || p.caller !== 'desktop' || p.destination !== 'RELIQUARY_HOME/drives.json' ||
      p.effect !== 'change' || p.offline !== true || p.network !== false || p.execution !== false ||
      p.permanent !== false || p.trust_change !== false || p.disclosure !== enable ||
      p.copy_bytes !== 0 || p.download_bytes !== 0 || p.peak_bytes !== 0 ||
      !Array.isArray(p.files) || p.files.length || Object.keys(p).length !== 25 ||
      !Number.isInteger(p.device) || p.device < 0 || p.device >= 2 ** 64 ||
      !Number.isInteger(p.directory) || p.directory <= 0 || p.directory >= 2 ** 64 ||
      !Number.isSafeInteger(p.free_bytes) || p.free_bytes < 0 ||
      ![p.plan_hash,p.private_context,p.baseline].every(s => typeof s === 'string' && /^[a-f0-9]{64}$/.test(s)) ||
      !Number.isSafeInteger(p.created_at) || p.created_at <= 0 || !Number.isSafeInteger(p.expires_at) ||
      p.expires_at - p.created_at !== 1800 || p.expires_at > 8640000000000 ||
      p.input?.action !== 'source_alerts' ||
      Object.keys(p.input).some(k => !['action','targets'].includes(k))) return false
  const targets = p.input.targets
  if (enable === false) return targets === null || !Object.hasOwn(p.input, 'targets')
  if (enable !== true || !Array.isArray(targets) || targets.length < 1 || targets.length > 128) return false
  const distinct = new Set()
  for (const t of targets) {
    if (typeof t?.repo !== 'string' || Object.keys(t).length !== 2 ||
        t.repo.split('/').length !== 2 || t.repo.split('/').some(part =>
          part === '.' || part === '..' || !/^[A-Za-z0-9_.-]{1,128}$/.test(part)) ||
        !(t.pin === null || (typeof t.pin === 'string' && /^[a-f0-9]{40}$/i.test(t.pin)))) return false
    distinct.add(t.repo + '/' + (t.pin ?? ''))
  }
  return distinct.size === targets.length
}

export function alertReceiptMatches(out, p) {
  return alertUUID(p?.plan_id) && out?.operation_id === p.plan_id && alertUUID(p.vault_id) &&
    out.vault_id === p.vault_id && out.model_id === null && Object.keys(out).length === 3
}

function dailyAlerts(drive, state) {
  const status = {off:w.alertsOff, on:w.alertsOn, changed:w.alertsChanged}
  return el('section', 'workItem',
    el('h3', '', w.dailyAlerts),
    el('strong', 'sourceAlertState', status[state] ?? w.alertsUnknown),
    state === 'changed' ? warning(w.alertsChangedHint) : null,
    el('p', 'muted', w.alertsScope),
    el('div', 'driveChoices',
      state && state !== 'on' ? button(state === 'changed' ? w.alertsRenew : w.alertsReview,
        () => reviewAlerts(drive, true), 'enableAlerts') : null,
      state && state !== 'off' ? button(w.alertsDisable, () => reviewAlerts(drive, false), 'disableAlerts') : null))
}

async function reviewAlerts(drive, enable) {
  if (busy || active?.id !== drive.id) return
  const p = await request('reviewalerts', {enabled:enable ? 'on' : 'off'}, w.pending)
  if (p === undefined) return
  const matches = () => active?.id === drive.id && alertPlanMatches(p, drive.id, enable) &&
    p.created_at <= Date.now()/1000 && Date.now()/1000 < p.expires_at
  async function reject() {
    reviewing = false
    await request('cancel', {}, null)
    problem('PLAN_CHANGED')
  }
  if (!matches()) return reject()
  reviewing = true
  const cancel = button(w.cancel, async () => {
    if (busy || !reviewing || !cancel.isConnected) return
    reviewing = false
    await request('cancel', {}, null)
    if (cancel.isConnected) await sourceChanges()
  }, 'cancelAlerts')
  const approve = primary(enable ? w.alertsEnable : w.alertsDisable, async () => {
    if (busy || !reviewing || !approve.isConnected || approve.disabled) return
    if (!matches()) return reject()
    reviewing = false
    approve.disabled = true
    const out = await request('approve', {hash:p.plan_hash})
    if (out === undefined) return
    if (active?.id !== drive.id || !alertReceiptMatches(out, p)) return problem('CHECK_INCOMPLETE')
    const saved = success(enable ? w.alertsEnabled : w.alertsDisabled)
    saved.classList.add('alertsSaved')
    sheet(w.dailyAlerts, saved, fact(w.drive, driveInfo(drive)), fact(w.receipt, out.operation_id),
      actions(close(), button(w.sourceChanges, sourceChanges, 'backToSources')))
  })
  approve.classList.add('approveAlerts')
  sheet(w.dailyAlerts, fact(w.drive, driveInfo(drive)),
    fact(w.destination, p.destination),
    enable ? warning(w.alertsDisclosure) : el('p', '', w.alertsRevoke),
    enable ? el('p', '', w.alertsScope) : null,
    ...(p.input.targets ?? []).map(t => el('section', 'workItem alertTarget', sourceTarget(t))),
    fact(w.expiry, new Date(p.expires_at * 1000).toLocaleString('en-GB')),
    actions(cancel, approve))
  expireReview(approve, p.expires_at)
  cancel.focus({preventScroll:true})
}

async function sourceChanges() {
  const drive = active
  const history = await request('sourcehistory')
  if (!history || !drive || drive.id !== active?.id) return
  const state = sourceAlertState(await request('sourcealerts', {}, null), drive.id)
  if (drive.id !== active?.id) return
  const review = primary(w.reviewSources, reviewSources)
  review.classList.add('checkSources')
  sheet(w.sourceChanges,
    el('p', '', format('sourceScope', { drive: label(active) })),
    offline ? el('p', 'muted', w.offlineSources) : null,
    actions(close(), offline ? null : review),
    dailyAlerts(drive, state),
    el('h3', '', w.changeHistory),
    el('p', 'muted', w.changeHistoryHint),
    history.length ? null : el('p', '', w.noChanges),
    ...history.reverse().map(sourceObservation),
  )
}
async function reviewSources() {
  const p = await request('checksources', {}, w.pending)
  if (!p) return
  reviewing = true
  const approve = primary(w.checkNow, async () => {
    if (busy || !approve.isConnected) return
    reviewing = false
    approve.disabled = true
    operation = { online: true, checking: true }
    const out = await request('approve', { hash: p.plan_hash }, w.checkingSources)
    operation = null
    if (!out) return
    sheet(w.sourceChecks,
      el('p', 'muted', w.publicMetadata),
      ...out.observations.map(sourceObservation),
      actions(close(), button(w.changeHistory, sourceChanges)),
    )
  })
  approve.classList.add('approveSources')
  sheet(w.reviewSources,
    fact(w.drive, driveInfo(active)),
    warning(w.sourceDisclosure),
    ...p.input.targets.map((t) => el('section', 'workItem', sourceTarget(t))),
    fact(w.expiry, new Date(p.expires_at * 1000).toLocaleString('en-GB')),
    actions(button(w.cancel, dismiss), approve),
  )
  expireReview(approve, p.expires_at)
}
