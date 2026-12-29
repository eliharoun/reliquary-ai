export function safe(value) {
  return String(value ?? '').replace(
    /[\u0000-\u001f\u007f-\u009f\u061c\u200b-\u200f\u2028-\u202e\u2066-\u2069]/gu,
    (c) => '⟨U+' + c.codePointAt(0).toString(16).padStart(4, '0') + '⟩',
  )
}

export function inventory({ models, groups }) {
  const names = new Map()
  for (const m of models) names.set(m.name, (names.get(m.name) ?? 0) + 1)
  const byContent = new Map(groups.map((g) => [g.content_id, { ...g, copies: [] }]))
  for (const m of models) {
    if (!byContent.has(m.content_id)) byContent.set(m.content_id, { copies: [], at_risk: true })
    const group = byContent.get(m.content_id)
    group.copies.push({
      ...m,
      duplicate: names.get(m.name) > 1,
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
