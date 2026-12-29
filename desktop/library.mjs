export function safe(value) {
  return String(value ?? '').replace(
    /[\u0000-\u001f\u007f-\u009f\u061c\u200b-\u200f\u2028-\u202e\u2066-\u2069]/gu,
    (c) => '⟨U+' + c.codePointAt(0).toString(16).padStart(4, '0') + '⟩',
  )
}

export function modelLabel(m) {
  return m.duplicate ? safe(m.name) + ' · ' + safe(m.id) : safe(m.name)
}

export function folderSaveMatches(plan, fields, folder, drive) {
  const input = plan?.input
  const chat = fields.mode === 'chat'
  return (chat || !Object.hasOwn(fields, 'mode')) && input?.action === 'add' &&
    input.kind === (chat ? 'folder-chat' : 'folder') && input.item === null && input.source === folder &&
    typeof input.name === 'string' && !!input.name && (fields.name === undefined || fields.name === input.name) &&
    plan.caller === 'desktop' && plan.offline === true && plan.permanent === false && !('deletions' in plan) &&
    !!drive && plan.vault_id === drive && plan.network === false && plan.execution === false &&
    plan.disclosure === false && plan.trust_change === false && !plan.remote && Array.isArray(plan.files) &&
    plan.files.length > 0
}

export function inventory({ models, groups }) {
  const names = new Map()
  const suffixes = new Set()
  const collisions = new Set()
  for (const m of models) {
    const name = safe(m.name).toLowerCase()
    names.set(name, (names.get(name) ?? 0) + 1)
    // Time-ordered UUIDs created together often share a prefix.
    const suffix = m.id.slice(-8)
    if (suffixes.has(suffix)) collisions.add(suffix)
    suffixes.add(suffix)
  }
  const byContent = new Map(groups.map((g) => [g.content_id, { ...g, copies: [] }]))
  for (const m of models) {
    if (!byContent.has(m.content_id)) byContent.set(m.content_id, { copies: [], at_risk: true })
    const group = byContent.get(m.content_id)
    group.copies.push({
      ...m,
      duplicate: names.get(safe(m.name).toLowerCase()) > 1,
      shortId: collisions.has(m.id.slice(-8)) ? m.id : m.id.slice(-8),
      ...group.current_models?.find((c) => c.model_id === m.id),
    })
  }
  return Array.from(byContent.values())
    .filter((g) => g.copies.length)
    .map((g) => {
      const primary = g.copies.find((m) => m.id === g.current_models?.[0]?.model_id) ?? g.copies[0]
      return { ...g, ...primary }
    })
}

export function notice(rows) {
  const issue = rows.find(
    (m) => ['unresolved_fault', 'changed', 'unconfirmed'].includes(m.status) || m.incomplete_scan,
  )
  if (issue) return { model: issue, action: 'inspect' }
  const model = rows.find((m) => m.at_risk)
  if (model) return { model, action: 'backup' }
}

export function search(rows, query, order) {
  const q = query.trim().toLowerCase()
  // A pasted identifier must never resolve by name, even after removal.
  if (/^[a-f0-9]{64}$/.test(q)) return rows.filter((group) => group.content_id === q)
  if (/^[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}$/.test(q)) {
    for (const group of rows) {
      const copy = group.copies.find((m) => m.id === q)
      if (copy) return [{ ...group, ...copy }]
    }
    return []
  }
  const terms = q.split(/\s+/u)
  const matches = []
  for (const group of rows) {
    if (!q || group.content_id === q) {
      matches.push(group)
      continue
    }
    const exact = group.copies.find((m) => m.id === q)
    const found =
      exact ??
      group.copies.find((m) => {
        const name = safe(m.name).toLowerCase()
        return terms.every((term) => name.includes(term))
      })
    if (found) matches.push({ ...group, ...found })
  }
  const sort = {
    name: (a, b) => a.name.localeCompare(b.name),
    size: (a, b) => (b.total_bytes ?? -1) - (a.total_bytes ?? -1),
    checked: (a, b) => (b.last_full ?? -1) - (a.last_full ?? -1),
  }[order]
  return sort ? matches.sort((a, b) => sort(a, b) || a.id.localeCompare(b.id)) : matches
}

export function filterModels(models, filters, organizer) {
  const favorites = new Set(organizer?.favorites)
  const members = new Set(organizer?.collections?.[filters.collection])
  return models.filter((m) => {
    if (filters.favorite && !favorites.has(m.content_id)) return false
    if (filters.collection && !members.has(m.content_id)) return false
    const remembered = Boolean(m.remembered_vaults?.length)
    if (filters.backup && (filters.backup === 'remembered') !== remembered) return false
    if (filters.health === 'attention' && notice([m])?.action !== 'inspect') return false
    if (filters.health === 'recent' && m.status !== 'recent') return false
    if (filters.health === 'overdue' && !['stale', 'never_checked'].includes(m.status)) return false
    if (filters.size && (filters.size === 'large') !== m.total_bytes >= 1e9) return false
    return true
  })
}

// Classify input locally. The worker revalidates every repository, revision and URL.
export function sourceIntent(raw) {
  const text = raw.trim()
  // A pasted access token must never become a search term.
  if (/\bhf_[a-z0-9]{20,}/i.test(text)) return null
  const link = text.match(
    /^(?:https:\/\/(?:huggingface\.co|hf\.co)\/)?([\w.-]+\/[\w.-]+)(?:\/(?:tree|resolve|blob)\/([\w.-]+)(?:\/([\w./-]+))?)?\/?(?:\?download=true)?$/,
  )
  if (link) {
    const [, repo, revision = 'main', file] = link
    if (
      [...repo.split('/'), revision, ...(file ? file.split('/') : [])].some(
        (s) => !s || s === '.' || s === '..',
      )
    )
      return null
    return { repo, revision, ...(file ? { file } : {}) }
  }
  if (/^https:\/\/[a-z0-9.-]+\/[^@%?#\\\s]+$/.test(text)) {
    if (/^https:\/\/(?:huggingface\.co|hf\.co)\//.test(text)) return null
    return { url: text }
  }
  const term = text.replace(/ +/g, '-')
  return /^[\w.-]{1,128}$/.test(term) && term !== '.' && term !== '..' ? { term } : null
}

// Weights are estimates. The reviewed selection includes required companions.
export function modelOptions(files) {
  const groups = new Map()
  let original = 0,
    total = 0
  const originals = []
  for (const file of files) {
    total += file.size
    if (file.role !== 'weights') continue
    if (file.path.endsWith('.safetensors')) {
      original += file.size
      originals.push(file.path)
    }
    if (!/\.gguf$/i.test(file.path)) continue
    const name = file.path.replace(/-\d{5}-of-(\d{5})\.gguf$/i, ' · $1 GGUF')
    if (!groups.has(name)) groups.set(name, { name, value: file.path, size: 0, paths: [] })
    const option = groups.get(name)
    option.size += file.size
    option.paths.push(file.path)
  }
  const list = [...groups.values()].sort((a, b) => a.size - b.size)
  if (original) list.push({ value: 'original', size: original, paths: originals })
  list.push({ value: 'archive', size: total })
  return list
}

// Never substitute a different model or the whole repository for a missing file.
export function initialOption(options, file, preferred) {
  if (file) return options.find((o) => o.paths?.includes(file))
  const match = options.find((o) => o.value.toLowerCase().includes(preferred || 'q4_k_m'))
  return match || (preferred ? undefined : options[0])
}
