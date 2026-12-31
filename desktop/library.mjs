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

function savedID(value) {
  return typeof value === 'string' && /^[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(value)
}

export function validAlternative(fields) {
  const {url, sha256, repo, revision, path} = fields ?? {}
  if (![url,sha256,repo,revision,path].every(s => typeof s === 'string' && s.trim() === s && !!s) ||
      sourceIntent(url)?.url !== url || url.length > 4096 || !/^[a-f0-9]{64}$/.test(sha256) ||
      sourceIntent(repo)?.repo !== repo || repo.split('/').some(part => part.length > 128) ||
      !/^[a-f0-9]{40}$/.test(revision) || safe(path) !== path || /[\\:<>"|?*\ufeff]/.test(path) ||
      /\bhf_[a-z0-9]{20,}/i.test(path)) return false
  const bytes = new TextEncoder()
  return bytes.encode(path).length <= 4096 && path.split('/').every(part =>
    !!part && !/[ .]$/.test(part) && bytes.encode(part).length <= 255) &&
    path.split('/').at(-1) === url.split('/').at(-1)
}

export function webPlanMatches(p, op, fields, drive, sourceDigest) {
  const i = p?.input
  const alternative = op === 'alternative'
  if ((!alternative && op !== 'direct') || !savedID(drive?.id) || p?.vault_id !== drive.id ||
      typeof drive.path !== 'string' || !drive.path.startsWith('/') || p.destination !== drive.path ||
      !savedID(p.plan_id) || p.plan_id === drive.id || p.version !== 1 || p.caller !== 'desktop' ||
      p.effect !== 'costly' || p.offline !== false || p.network !== true || p.execution !== false ||
      p.disclosure !== false || p.trust_change !== false || p.permanent !== false ||
      !Array.isArray(p.files) || p.files.length || Object.keys(p).length !== 26 ||
      !Number.isInteger(p.device) || p.device < 0 || p.device >= 2 ** 64 ||
      !Number.isInteger(p.directory) || p.directory <= 0 || p.directory >= 2 ** 64 ||
      ![p.private_context,p.baseline,p.plan_hash,sourceDigest].every(s => typeof s === 'string' && /^[a-f0-9]{64}$/.test(s)) ||
      !Number.isSafeInteger(p.created_at) || p.created_at <= 0 || !Number.isSafeInteger(p.expires_at) ||
      p.expires_at - p.created_at !== 1800 || p.expires_at > 8640000000000 ||
      !Number.isSafeInteger(p.download_bytes) || p.download_bytes < 1 ||
      p.download_bytes !== p.copy_bytes || p.web_retry_bytes !== p.download_bytes ||
      !Number.isSafeInteger(p.peak_bytes) || p.peak_bytes !== p.download_bytes * 4 + 2 ** 26 ||
      !Number.isSafeInteger(p.free_bytes) || p.free_bytes < p.peak_bytes + 2 ** 31 ||
      i?.action !== 'web' || i.source_digest !== sourceDigest ||
      typeof fields?.url !== 'string' || sourceIntent(fields.url)?.url !== fields.url ||
      i.file !== fields.url.split('/').at(-1) || !i.file || typeof i.name !== 'string' ||
      !/^[a-z0-9._-]{1,64}$/.test(i.name) || i.sha256 !== (fields.sha256 ?? null) ||
      (i.sha256 !== null && (typeof i.sha256 !== 'string' || !/^[a-f0-9]{64}$/.test(i.sha256))) ||
      i.limit !== fields.limit || i.between !== fields.between ||
      Object.keys(i).some(k => !['action','name','file','source_digest','sha256','limit','between','alternative'].includes(k)))
    return false
  if (!alternative) return !('alternative' in i) && !['repo','revision','path'].some(k => k in fields)
  return validAlternative(fields) && i.alternative?.repo === fields.repo &&
    i.alternative.revision === fields.revision && i.alternative.path === fields.path &&
    Object.keys(i.alternative).length === 3
}

export function savedReceiptMatches(out, plan, driveID, alternativeReview) {
  if (!savedID(driveID) || !savedID(plan?.plan_id) || !savedID(out?.model_id) ||
      out.operation_id !== plan.plan_id || plan.vault_id !== driveID || out.vault_id !== driveID ||
      plan.version !== 1 || plan.caller !== 'desktop' || plan.effect !== 'costly' ||
      typeof plan.plan_hash !== 'string' || !/^[a-f0-9]{64}$/.test(plan.plan_hash) ||
      plan.disclosure !== false || plan.execution !== false || plan.trust_change !== false ||
      plan.permanent !== false || ['deletions','pack_items','batch','kit','inverse','backup','removal',
        'engine_damage','adoption','vault_contents','removal_history','evidence_storage']
        .some(key => Object.hasOwn(plan, key)) ||
      Object.keys(out).some(key => !['operation_id','vault_id','model_id','reused_bytes'].includes(key))) return false
  const input = plan.input
  if (alternativeReview) {
    const {fields,drive,sourceDigest} = alternativeReview
    if (!webPlanMatches(plan, 'alternative', fields, drive, sourceDigest)) return false
  }
  if (input?.action === 'add') {
    return plan.network === false && plan.offline === true && !('remote' in plan) &&
      !('web_retry_bytes' in plan) && !('reused_bytes' in out) &&
      (['folder','folder-chat','lmstudio'].includes(input.kind) && input.item === null ||
       ['hf_cache','ollama'].includes(input.kind) && typeof input.item === 'string' && !!input.item)
  }
  if (plan.network !== true || plan.offline !== false || ('reused_bytes' in out &&
      (!Number.isSafeInteger(out.reused_bytes) || out.reused_bytes < 0))) return false
  if (input?.action === 'web') return !!alternativeReview === ('alternative' in input) && !('remote' in plan) &&
    Number.isSafeInteger(plan.web_retry_bytes) && plan.web_retry_bytes >= 0 &&
    (!('reused_bytes' in out) || out.reused_bytes <= plan.web_retry_bytes)
  // A resume can finish an older seal. Only explicit seal reuse pins the model ID in advance.
  const remote = plan.remote
  return input?.action === 'hub' && !('use_hf_token' in input) && !('cached_token' in input) &&
    !('web_retry_bytes' in plan) && Number.isSafeInteger(remote?.bytes) && out.reused_bytes <= remote.bytes &&
    (!('reuse' in remote) || remote.reuse?.model_id === out.model_id && out.reused_bytes === remote.bytes)
}

// Use the reviewed destination, which can differ from the open library.
export function savedRuntimeDrive(d, drives, plan, out) {
  return savedID(d?.id) && drives.includes(d) && drives.filter(row => row.id === d.id).length === 1 &&
    d.trashed === false && d.purging === false && Number.isSafeInteger(d.free) && d.free >= 0 &&
    typeof d.path === 'string' && d.path.startsWith('/') && plan?.destination === d.path &&
    plan.vault_id === d.id && out?.vault_id === d.id && savedID(plan.plan_id) &&
    out.operation_id === plan.plan_id
}

// The plan can identify a single weight, but embedded chat metadata becomes
// known only after sealing. Never treat missing sidecars as a chat verdict.
export function savedProviderEligible(d, drives, plan, out) {
  if (!savedRuntimeDrive(d,drives,plan,out) || plan.input?.action !== 'hub' ||
      !savedReceiptMatches(out,plan,d.id) || out.model_id === d.id) return false
  const {input,remote} = plan
  return typeof input.name === 'string' && !!input.name && savedProviderWeight(input,remote) &&
    plan.copy_bytes === plan.download_bytes && plan.download_bytes === (remote.reuse ? 0 : remote.bytes)
}

export function savedProviderWeight(input, remote) {
  if (!input || !remote) return false
  if (![input.variant,remote.variant].every(v => typeof v === 'string' && v && !['archive','original'].includes(v)) ||
      typeof input.revision !== 'string' ||
      !/^[a-f0-9]{40}$/.test(input.revision) || remote.revision !== input.revision ||
      remote.source_url !== 'https://huggingface.co/'+input.repo+'/tree/'+input.revision ||
      !Array.isArray(remote.selected)) return false
  let total = 0, weights = 0
  const paths = new Set()
  for (const file of remote.selected) {
    if (typeof file?.path !== 'string' || !file.path || paths.has(file.path) ||
        typeof file.role !== 'string' || !Number.isSafeInteger(file.size) || file.size < 0) return false
    paths.add(file.path)
    total += file.size
    // Match provider_weight's single-file restriction. A projector, adapter
    // or other model component would require a different provider workflow.
    if (file.role === 'weights') {
      if (!file.size || !/\.gguf$/i.test(file.path)) return false
      weights++
    } else if (!['tokenizer','config','template','licence','card','index','optional'].includes(file.role)) return false
  }
  return weights === 1 && Number.isSafeInteger(total) && total === remote.bytes
}

// reload() resolves the exact receipt ID through savedModel, including a
// non-primary duplicate. Check only this copy's evidence, never its siblings'.
export function savedProviderState(d, drives, plan, out, library, copy) {
  if (!savedProviderEligible(d,drives,plan,out) || (copy?.originalName ?? copy?.name) !== plan.input.name)
    return null
  return savedCopyState(d, out.model_id, plan.remote, library, copy)
}

function savedCopyState(d, id, remote, library, copy) {
  if (library?.id !== d.id || copy?.id !== id || copy.model_id !== copy.id || copy.current_vault !== d.id ||
      copy.confirmed !== true ||
      typeof copy.content_id !== 'string' || !/^[0-9a-f]{64}$/.test(copy.content_id) ||
      copy.total_bytes !== remote.bytes || typeof copy.location !== 'string' || !copy.location ||
      !Array.isArray(library.models) || library.models.filter(m => m?.location === copy.location).length !== 1)
    return null
  const facts = library.evidence?.[copy.id]
  if (facts?.files !== remote.selected.length || facts.matched !== facts.files ||
      !['ready','archive','original'].includes(facts.purpose) || typeof facts.incomplete_chat !== 'boolean') return null
  return facts.purpose === 'ready' && !facts.incomplete_chat && !copy.incomplete_scan &&
    ['never_checked','recent','stale'].includes(copy.status) ? 'check' : 'inspect'
}

export function packReviewMatches(p,d,models) {
  const single = models?.length === 1
  const input = p?.input
  if (!Array.isArray(models) || !models.length || models.length > 128 || !savedID(d?.id) ||
    p?.vault_id !== d.id || p.destination !== d.path || p.version !== 1 || !savedID(p.plan_id) ||
    typeof p.plan_hash !== 'string' || !/^[a-f0-9]{64}$/.test(p.plan_hash) ||
    p.caller !== 'desktop' || p.effect !== 'costly' || p.network !== true || p.offline !== false ||
    p.execution !== false || p.permanent !== false || p.disclosure !== false || p.trust_change !== false ||
    ['deletions','batch','kit','inverse','backup','removal','engine_damage','adoption','web_retry_bytes']
      .some(key => key in p) || input?.action !== (single ? 'hub' : 'pack_save') ||
    (single ? ('pack_items' in p || 'use_hf_token' in input || 'cached_token' in input)
      : ('remote' in p || !Array.isArray(input.pack?.models) || input.pack.models.length !== models.length)))
    return false
  const entries = single ? [p.remote] : p.pack_items
  if (!Array.isArray(entries) || entries.length !== models.length) return false
  let download = 0
  for (const [index,m] of models.entries()) {
    const r = entries[index], source = single ? input : input.pack.models[index]
    const expected = single ? input.expected : source?.files
    if (m?.source !== 'huggingface' || source?.repo !== m.repo || source.revision !== m.revision ||
      source.variant !== m.variant || r?.variant !== m.variant || r.revision !== m.revision ||
      r.source_url !== 'https://huggingface.co/'+m.repo+'/tree/'+m.revision ||
      !Array.isArray(r.missing) || typeof r.licence_review?.summary !== 'string' ||
      !Array.isArray(m.files) || !m.files.length || !Array.isArray(expected) ||
      expected.length !== m.files.length || !Array.isArray(r.selected) || r.selected.length !== m.files.length ||
      ('reuse' in r && !savedID(r.reuse?.model_id))) return false
    let total = 0
    const selected = new Map(r.selected.map(file => [file?.path,file]))
    for (const [n,file] of m.files.entries()) {
      const item = selected.get(file?.path), pinned = expected[n]
      if (!item || !pinned || !selected.delete(file.path) || pinned.path !== file.path ||
        !Number.isSafeInteger(file.size) || file.size < 0 || file.size !== item.size ||
        pinned.size !== file.size || pinned.sha256 !== file.sha256 ||
        !['sha256','git-blob-sha1','git-blob-sha256'].includes(item.algorithm) ||
        (item.algorithm === 'sha256' && item.hash !== file.sha256)) return false
      total += file.size
    }
    if (!Number.isSafeInteger(total) || total !== r.bytes) return false
    if (!r.reuse) download += total
  }
  return Number.isSafeInteger(download) && download === p.copy_bytes && download === p.download_bytes
}

export function familyReviewMatches(p,d,family) {
  const input = p?.input
  if (!family || !Array.isArray(family.models) || !family.models.length || family.models.length > 2 ||
    !savedID(d?.id) || p?.vault_id !== d.id || p.destination !== d.path || p.version !== 1 ||
    !savedID(p.plan_id) || p.plan_id === d.id || typeof p.plan_hash !== 'string' ||
    !/^[a-f0-9]{64}$/.test(p.plan_hash) ||
    ![p.peak_bytes,p.free_bytes].every(n => Number.isSafeInteger(n) && n >= 0) ||
    p.caller !== 'desktop' || p.effect !== 'costly' || p.network !== true || p.offline !== false ||
    p.execution !== false || p.permanent !== false || p.disclosure !== false || p.trust_change !== false ||
    ['remote','deletions','batch','kit','inverse','backup','removal','engine_damage','adoption','web_retry_bytes']
      .some(key => key in p) || input?.action !== 'family' || input.alias !== family.alias ||
    input.variant !== family.variant || Object.keys(input).length !== 3 ||
    !Array.isArray(p.pack_items) || p.pack_items.length !== family.models.length) return false
  let download = 0, total = 0
  for (const [index,m] of family.models.entries()) {
    const r = p.pack_items[index]
    if (!r || r.source_url !== 'https://huggingface.co/'+m.repo+'/tree/'+m.revision ||
      r.revision !== m.revision || r.variant !== m.variant || r.uploader !== m.uploader ||
      r.creator !== m.creator || (r.licence ?? null) !== m.licence ||
      r.licence_review?.summary !== m.licence_review.summary || !Array.isArray(r.missing) ||
      !Array.isArray(r.selected) || r.bytes !== m.bytes ||
      ('reuse' in r && (!savedID(r.reuse?.model_id) || r.reuse.model_id === d.id))) return false
    let size = 0, weights = 0, projectors = 0
    const paths = new Set()
    for (const f of r.selected) {
      if (!f || typeof f.path !== 'string' || !f.path || paths.has(f.path) ||
        !Number.isSafeInteger(f.size) || f.size < 0 || typeof f.hash !== 'string' ||
        !['sha256','git-blob-sha1','git-blob-sha256'].includes(f.algorithm) ||
        !(f.algorithm === 'git-blob-sha1' ? /^[a-f0-9]{40}$/ : /^[a-f0-9]{64}$/).test(f.hash)) return false
      paths.add(f.path)
      size += f.size
      if (f.role === 'weights') {
        if (!f.size || (m.file ? f.path !== m.file : !f.path.endsWith('.safetensors'))) return false
        weights++
      }
      if (f.role === 'projector') {
        if (f.path !== m.projector || f.size !== m.extra) return false
        projectors++
      }
    }
    if (size !== r.bytes || !weights || (m.file && weights !== 1) || projectors !== Number(!!m.projector)) return false
    total += size
    if (!r.reuse) download += size
  }
  return Number.isSafeInteger(total) && total === family.bytes && download === p.copy_bytes && download === p.download_bytes
}

export function packReceiptMatches(out,p,d,models,family) {
  if (family ? family.models !== models || !familyReviewMatches(p,d,family) : !packReviewMatches(p,d,models)) return false
  if (!family && models.length === 1) return savedReceiptMatches(out,p,d.id)
  if (out?.operation_id !== p.plan_id || out.vault_id !== d.id || out.model_id !== null ||
    !Array.isArray(out.model_ids) || out.model_ids.length !== models.length ||
    !out.model_ids.every(savedID) || out.model_ids.includes(d.id) || new Set(out.model_ids).size !== models.length ||
    Object.keys(out).length !== 5 || !Number.isSafeInteger(out.reused_bytes)) return false
  let reused = 0
  for (const [index,item] of p.pack_items.entries()) {
    if (!item.reuse) continue
    if (item.reuse.model_id !== out.model_ids[index]) return false
    reused += item.bytes
  }
  return out.reused_bytes >= reused && out.reused_bytes <= reused + p.download_bytes
}

// Check the ASCII repository name assigned by PackEntry::into_hub. This is
// only for comparing metadata. Actions always use the exact receipt UUID.
function packModelName(repo) {
  if (typeof repo !== 'string' || !/^[\w.-]{1,128}\/[\w.-]{1,128}$/.test(repo)) return null
  const name = repo.split('/')[1].toLowerCase().replace(/-gguf$/,'').slice(0,64).replace(/\.+$/,'')
  if (!name || /^(?:con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)/.test(name))
    return 'model-' + name.slice(0,58).replace(/\.+$/,'')
  return name
}

// The worker appends a model ID per entry in review order, including reused
// copies. Never infer a row from the group name, content or download order.
export function savedPackState(d, drives, p, out, models, index, library, copy, family) {
  if (!savedRuntimeDrive(d,drives,p,out) || !packReceiptMatches(out,p,d,models,family) ||
      (!family && models.length < 2) || !Number.isInteger(index) || index < 0 || index >= models.length) return null
  const remote = p.pack_items[index]
  const state = savedCopyState(d,out.model_ids[index],remote,library,copy)
  if (!state) return null
  const name = copy.originalName ?? copy.name
  if (typeof name !== 'string' || name !== packModelName(models[index].repo) || typeof remote.revision !== 'string' ||
      !/^[a-f0-9]{40}$/.test(remote.revision)) return null
  const base = name + '/' + remote.revision.slice(0,12) + '-' + remote.variant
  if (copy.location !== base) {
    const suffix = copy.location.slice(base.length + 1)
    if (!copy.location.startsWith(base + '-') || suffix.length < 12 || suffix.length % 4 ||
        !copy.content_id.startsWith(suffix)) return null
  }
  return savedProviderWeight(models[index],remote) ? state : 'inspect'
}

function projectCopy(row, copy) {
  const primary = row.copies.find(m => m?.id === row.id)
  if (!primary) return null
  // Optional evidence such as incomplete_scan belongs only to its own copy.
  const group = { ...row }
  for (const key of Object.keys(primary)) delete group[key]
  return { ...group, ...copy }
}

export function savedModel(rows, modelID) {
  if (!savedID(modelID) || !Array.isArray(rows)) return null
  let selected = null
  for (const row of rows) {
    if (!Array.isArray(row?.copies)) return null
    for (const copy of row.copies) {
      if (copy?.id !== modelID) continue
      if (selected || copy.content_id !== row.content_id ||
          ('model_id' in copy && copy.model_id !== modelID) ||
          ('current_models' in row && (!Array.isArray(row.current_models) ||
            row.current_models.filter(m => m?.model_id === modelID).length !== 1))) return null
      selected = projectCopy(row, copy)
      if (!selected) return null
    }
  }
  return selected
}

// An export can identify a candidate, but only a separately supplied
// reference can carry a user from record verification to the trust review.
export function validRecordReport(report, expected) {
  const digest = value => typeof value === 'string' && /^[a-f0-9]{64}$/.test(value)
  const pin = report?.pin
  return savedID(pin?.vault) && savedID(pin.model) && pin.vault !== pin.model &&
    Object.keys(pin).length === 5 && [pin.content, pin.fingerprint, pin.record, report.identity_sha256].every(digest) &&
    report.signature_valid === true && report.identity_confirmed === false &&
    (expected === '' ? !Object.hasOwn(report, 'reference_matches') && Object.keys(report).length === 4 :
      digest(expected) && report.identity_sha256 === expected && report.reference_matches === true &&
      Object.keys(report).length === 5)
}

export function recordDrive(report, expected, drives) {
  if (!expected || !validRecordReport(report, expected) || !Array.isArray(drives)) return null
  const matches = drives.filter(d => d?.id === report.pin.vault)
  const drive = matches[0]
  return matches.length === 1 && drive.trashed === false && drive.purging === false &&
    Number.isSafeInteger(drive.free) && drive.free >= 0 && typeof drive.path === 'string' &&
    drive.path.startsWith('/') && drive.path.length > 1 && !drive.path.includes('\0') &&
    !drive.path.split('/').some(part => part === '.' || part === '..') ? drive : null
}

// Only a registered vault and an existing profile can confirm a single
// missing local pin. The chosen export is a source, never a destination.
export function adoptionMatches(plan, drive, model, folder, expected) {
  const digest = s => typeof s === 'string' && /^[0-9a-f]{64}$/.test(s)
  const path = s => typeof s === 'string' && s.startsWith('/') && s.length > 1 &&
    !s.includes('\0') && !s.split('/').some(part => part === '.' || part === '..')
  const input = plan?.input, proof = plan?.adoption
  return savedID(drive?.id) && savedID(model?.id) && drive.id !== model.id && model.confirmed === false &&
    path(drive.path) && path(folder) && drive.path !== folder &&
    !folder.startsWith(drive.path + '/') && !drive.path.startsWith(folder + '/') &&
    digest(expected) && digest(model.content_id) && input?.action === 'adopt' &&
    Object.keys(input).length === 5 && input.model === model.id && input.initialize === false &&
    input.evidence === folder && input.identity_sha256 === expected &&
    proof?.source_vault === drive.path && Object.keys(proof).length === 4 &&
    proof.content_id === model.content_id && digest(proof.record) && digest(proof.fingerprint) &&
    plan.vault_id === drive.id && plan.destination === 'RELIQUARY_HOME' && plan.caller === 'desktop' &&
    plan.version === 1 && plan.effect === 'change' && plan.offline === true && plan.trust_change === true &&
    plan.network === false && plan.execution === false && plan.permanent === false && plan.disclosure === false &&
    plan.copy_bytes === 0 && plan.download_bytes === 0 && plan.peak_bytes === 65536 &&
    Number.isSafeInteger(plan.free_bytes) && plan.free_bytes >= plan.peak_bytes + 2 ** 31 &&
    Array.isArray(plan.files) && !plan.files.length && Number.isInteger(plan.device) && plan.device >= 0 &&
    Number.isInteger(plan.directory) && plan.directory > 0 && plan.device < 2 ** 64 && plan.directory < 2 ** 64 &&
    savedID(plan.plan_id) && ![model.id,drive.id].includes(plan.plan_id) &&
    Number.isSafeInteger(plan.created_at) && plan.created_at > 0 && Number.isSafeInteger(plan.expires_at) &&
    plan.expires_at - plan.created_at === 1800 && digest(plan.plan_hash) && digest(plan.baseline) &&
    digest(plan.private_context) && Object.keys(plan).length === 26
}

export function adoptionReceiptMatches(out, plan) {
  return savedID(out?.operation_id) && out.operation_id === plan?.plan_id &&
    savedID(out.vault_id) && out.vault_id === plan.vault_id &&
    savedID(out.model_id) && out.model_id === plan.input?.model && Object.keys(out).length === 3
}

// Review every physical copy, including copies hidden by filters or a shared content ID.
export function inspectAllScope(driveID, models) {
  if (!savedID(driveID) || !Array.isArray(models) || !models.length) return null
  const copies = new Map()
  let total = 0
  for (const model of models) {
    if (!savedID(model?.id) || copies.has(model.id) || typeof model.content_id !== 'string' ||
        !/^[a-f0-9]{64}$/.test(model.content_id) || typeof model.confirmed !== 'boolean' ||
        !Number.isSafeInteger(model.total_bytes) || model.total_bytes < 0) return null
    total += model.total_bytes
    if (!Number.isSafeInteger(total)) return null
    copies.set(model.id, { ...model })
  }
  return { driveID, copies, total }
}

export function inspectAllResults(scope, reply) {
  if (!scope || reply?.vault_id !== scope.driveID || !Array.isArray(reply.checks) ||
      reply.checks.length !== scope.copies.size || Object.keys(reply).length !== 2) return null
  const groups = { altered: [], damaged: [], unconfirmed: [], verified: [] }
  const remaining = new Map(scope.copies)
  for (const check of reply.checks) {
    const model = remaining.get(check?.model_id)
    if (!model || model.content_id !== check.content_id || Object.keys(check).length !== 3 ||
        typeof check.status !== 'string' || !Object.hasOwn(groups, check.status) ||
        (check.status === 'verified' && !model.confirmed) ||
        (check.status === 'unconfirmed' && model.confirmed)) return null
    remaining.delete(model.id)
    groups[check.status].push({ id: model.id, name: model.name, content_id: model.content_id, status: check.status })
  }
  const counts = Object.fromEntries(Object.entries(groups).map(([key, group]) => [key, group.length]))
  return { counts, entries: Object.values(groups).flat() }
}

export function inspectAllCurrent(scope, held) {
  if (!scope || held?.id !== scope.driveID || !Array.isArray(held.models) ||
      held.models.length !== scope.copies.size) return false
  const remaining = new Map(scope.copies)
  return held.models.every(model => {
    const copy = remaining.get(model?.id)
    return copy && remaining.delete(model.id) && copy.content_id === model.content_id &&
      copy.confirmed === model.confirmed && copy.location === model.location &&
      copy.name === model.name && copy.total_bytes === model.total_bytes
  }) && !remaining.size
}

// The first backup is flattened into the report. All peers must describe
// the same source snapshot in the exact order requested by the owner.
export function backupSummary(report, targets, modelId) {
  if (!savedID(report?.source_vault) || !Array.isArray(targets) ||
      targets.length < 1 || targets.length > 8 || !Array.from(targets).every(savedID) ||
      new Set([report.source_vault, ...targets]).size !== targets.length + 1 ||
      (modelId !== null && !savedID(modelId)) || !Array.isArray(report.copy_counts) ||
      !report.copy_counts.length) return null
  const { source_vault, additional_backups, copy_counts: counts, ...first } = report
  if (targets.length === 1 ? Object.hasOwn(report, 'additional_backups') :
      !Array.isArray(additional_backups) || additional_backups.length !== targets.length - 1) return null
  const peers = [first, ...(additional_backups || [])]
  const states = new Set(['verified', 'missing', 'damaged', 'unconfirmed', 'unavailable'])
  const positions = new Map()
  for (const [i, peer] of peers.entries()) {
    if (peer?.backup_vault !== targets[i] || Object.keys(peer).length !== 5 ||
        !Array.isArray(peer.backup_checks) || !peer.backup_checks.length ||
        (i > 0 && peer.backup_checks.length !== positions.size)) return null
    const { same_volume: same, shared_backing_detected: shared, independence_confirmed: separate } = peer
    if (![same,shared,separate].every(value => typeof value === 'boolean') ||
        (same && !shared) || (shared && separate)) return null
    const offline = peer.backup_checks[0]?.backup === 'offline'
    if (offline && (same || shared || separate)) return null
    for (const [j, row] of peer.backup_checks.entries()) {
      if (!savedID(row?.model_id) || Object.keys(row).length !== 3 ||
          !states.has(row.source) || (offline ? row.backup !== 'offline' : !states.has(row.backup)) ||
          (modelId !== null && row.model_id !== modelId)) return null
      if (i === 0) {
        if (positions.has(row.model_id)) return null
        positions.set(row.model_id, j)
      } else if (positions.get(row.model_id) !== j || first.backup_checks[j].source !== row.source) return null
    }
  }

  // Count vaults, not model IDs. Two copies with identical contents on
  // one vault contribute at most once, even if only one copy is intact.
  let previous = ''
  const independentBySet = new Map()
  for (const count of counts) {
    if (typeof count?.content_id !== 'string' || !/^[a-f0-9]{64}$/.test(count.content_id) ||
        count.content_id <= previous || Object.keys(count).length !== 7 ||
        !Array.isArray(count.model_ids) || !count.model_ids.length) return null
    previous = count.content_id
    let last = -1
    let verified = 0
    for (const id of count.model_ids) {
      const index = positions.get(id)
      if (index === undefined || index <= last) return null
      positions.delete(id)
      last = index
      if (first.backup_checks[index].source === 'verified') verified |= 1
      for (const [i, peer] of peers.entries())
        if (peer.backup_checks[index].backup === 'verified') verified |= 2 << i
    }
    // The report gives edges from the source only. Two peers confirmed
    // separate from it may still share a disk with each other.
    const source = (verified & 1) !== 0
    const copies = peers.filter((_, i) => verified & (2 << i))
    const same = copies.filter(peer => peer.same_volume).length
    const separate = copies.filter(peer => peer.independence_confirmed).length
    const total = Number(source) + copies.length
    const minimum = source && separate ? 2 : Number(total > 0)
    const maximum = Math.max(copies.length - Math.max(0, same - 1), source ? 1 + separate : 0)
    const { independent_copies: n, copy_goal: goal, goal_shortfall: shortfall } = count
    if (count.verified_vaults !== total || !Number.isInteger(n) || n < minimum || n > maximum ||
        count.at_risk !== (n <= 1) || (independentBySet.has(verified) && independentBySet.get(verified) !== n) ||
        (goal === null ? shortfall !== null : !Number.isInteger(goal) || goal < 1 ||
         goal > 0xffffffff || shortfall !== Math.max(0, goal - n))) return null
    independentBySet.set(verified, n)
  }
  return positions.size ? null : { peers, counts }
}

function inspectAllReview() {
  const drive = active
  const held = collection
  const scope = inspectAllScope(drive?.id, held?.models)
  if (!scope || scope.driveID !== held.id) return problem('PLAN_CHANGED')
  const current = () => active === drive && collection === held && drive.id === scope.driveID &&
    inspectAllCurrent(scope, held)
  const cancel = button(w.cancel, dismiss, 'cancelInspectAll')
  const start = primary(w.startInspectAll, async () => {
    if (busy || !dialog.open || !start.isConnected) return
    if (!current()) return problem('PLAN_CHANGED')
    const reply = await request('inspectall', { drive: drive.id }, w.ready)
    if (reply === undefined) return
    const report = inspectAllResults(scope, reply)
    if (!report || !current()) return problem('PLAN_CHANGED')
    show(report, 0)
  }, 'check')
  start.classList.add('startInspectAll')

  function outcome(entry) {
    const open = button(w.openChecked, () => {
      if (!open.isConnected || busy || !dialog.open) return
      const copy = current() && savedModel(rows, entry.id)
      if (!copy || copy.content_id !== entry.content_id) return problem('PLAN_CHANGED')
      details(copy)
    }, 'link openChecked', 'arrow')
    open.setAttribute('aria-label', [w.openChecked, safe(entry.name), entry.id].join(' · '))
    return el('section', 'workItem inspectAllRow ' + entry.status,
      el('strong', '', el('bdi', '', safe(entry.name))),
      fact(w.inspectAllOutcome, w.inspectAllStatuses[entry.status]),
      fact(w.savedModelID, entry.id), open)
  }

  function show(report, offset) {
    if (!current()) return problem('PLAN_CHANGED')
    const { counts, entries } = report
    const end = Math.min(offset + 16, entries.length)
    sheet(w.report,
      el('div', 'inspectAllReport',
        fact(w.drive, driveInfo(drive)),
        ...Object.entries(counts).map(([key, count]) => fact(w.inspectAllStatuses[key], count)),
        el('p', 'muted', w.inspectAllHistory),
        el('p', '', format('savedRange', { start: offset + 1, end, total: entries.length })),
        ...entries.slice(offset, end).map(outcome)),
      actions(close(),
        offset ? button(w.savedPrevious, () => show(report, offset - 16), 'inspectAllPrevious') : null,
        end < entries.length ? button(w.savedNext, () => show(report, end), 'inspectAllNext') : null))
  }

  sheet(w.inspectAll,
    el('div', 'inspectAllReview',
      fact(w.drive, driveInfo(drive)),
      fact(w.inspectAllCount, scope.copies.size),
      fact(w.modelFilesSize, bytes(scope.total)),
      el('p', '', w.inspectAllScope),
      warning(w.inspectAllOverhead)),
    actions(cancel, start))
  cancel.focus({ preventScroll: true })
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

export function search(rows, query, order, filters = {}, organizer) {
  const q = query.trim().toLowerCase()
  const accept = modelFilter(filters, organizer)
  // A pasted identifier must never resolve by name, even after removal.
  if (/^[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}$/.test(q)) {
    const copy = savedModel(rows,q)
    return copy && accept(copy) ? [copy] : []
  }
  const content = /^[a-f0-9]{64}$/.test(q)
  const terms = q.split(/\s+/u)
  const matches = []
  for (const group of rows) {
    if (content && group.content_id !== q) continue
    // Keep the default representative when possible. A group-wide query
    // may select another copy, but a name must match the filtered copy.
    const wholeGroup = !q || group.content_id === q
    if (wholeGroup && accept(group)) {
      matches.push(group)
      continue
    }
    const exact = !wholeGroup && group.copies.find((m) => m.id === q)
    const found = group.copies.find((m) => {
      if (!accept(m, group)) return false
      if (exact) return m === exact
      if (wholeGroup) return true
      const name = safe(m.name).toLowerCase()
      return terms.every((term) => name.includes(term))
    })
    const match = found && projectCopy(group, found)
    if (match) matches.push(match)
  }
  const sort = {
    name: (a, b) => a.name.localeCompare(b.name),
    size: (a, b) => (b.total_bytes ?? -1) - (a.total_bytes ?? -1),
    checked: (a, b) => (b.last_full ?? -1) - (a.last_full ?? -1),
  }[order]
  return sort ? matches.sort((a, b) => sort(a, b) || a.id.localeCompare(b.id)) : matches
}

function modelFilter(filters, organizer) {
  const favorites = new Set(organizer?.favorites)
  const members = new Set(organizer?.collections?.[filters.collection])
  return (m, group = m) => {
    if (filters.favorite && !favorites.has(m.content_id)) return false
    if (filters.collection && !members.has(m.content_id)) return false
    const remembered = Boolean(group.remembered_vaults?.length)
    if (filters.backup && (filters.backup === 'remembered') !== remembered) return false
    if (filters.health === 'attention' && notice([m])?.action !== 'inspect') return false
    if (filters.health === 'recent' && m.status !== 'recent') return false
    if (filters.health === 'overdue' && !['stale', 'never_checked'].includes(m.status)) return false
    if (filters.size && (filters.size === 'large') !== m.total_bytes >= 1e9) return false
    return true
  }
}

export function filterModels(models, filters, organizer) {
  const accept = modelFilter(filters, organizer)
  return models.filter(m => accept(m))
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

// Discovery names are unverified. Only the worker may compare the selected
// file, using its original index in the current discovery response.
const libraryPageSize = 32
const receiptName = /^reliquary\/[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/
function receiptTag(candidate) {
  if (candidate.source !== 'ollama' || typeof candidate.item !== 'string') return null
  const prefix = 'manifests/registry.ollama.ai/'
  const name = candidate.item.slice(prefix.length, -'/latest'.length)
  return receiptName.test(name) && candidate.item === prefix + name + '/latest' ? name + ':latest' : null
}

export function providerHintOrder(reply, fields, candidates) {
  if (!reply || Object.keys(reply).length !== 5 || reply.drive !== fields.drive ||
      reply.model !== fields.model || reply.count !== candidates.length ||
      typeof reply.partial !== 'boolean' || !Array.isArray(reply.indices) ||
      reply.indices.length > 256) return null
  const suggested = new Set()
  let previous = -1
  for (const index of reply.indices) {
    if (!Number.isSafeInteger(index) || index <= previous || index >= candidates.length ||
        candidates[index]?.verified !== false || !receiptTag(candidates[index])) return null
    suggested.add(index)
    previous = index
  }
  return [...suggested, ...Array.from(candidates.keys()).filter(i => !suggested.has(i))]
}

// The index is only a request for a full local comparison. A receipt never
// establishes that the provider still has the same bytes.
export function providerHintSelection(reply, fields, {candidates, unavailable}) {
  if (fields.engine !== 'ollama' || fields.mode !== 'copy' || fields.index !== undefined ||
      !Array.isArray(unavailable) || unavailable.length || !Array.isArray(candidates) ||
      !candidates[0]?.folder || !candidates.every(row => row?.source === 'ollama' &&
        row.verified === false && row.folder === candidates[0].folder) ||
      !providerHintOrder(reply, fields, candidates) || reply.partial || reply.indices.length !== 1)
    return null
  return String(reply.indices[0])
}

export function localLibraryPage(candidates, query, page = 0, order = null) {
  const term = query.trim().normalize('NFC').toLowerCase()
  const name = term.replace(/:latest$/, '')
  const exact = receiptName.test(name) ? name + ':latest' : null
  const start = page * libraryPageSize
  const items = []
  let total = 0
  for (const index of order || candidates.keys()) {
    const candidate = candidates[index]
    const tag = receiptTag(candidate)
    if (exact && candidate.source === 'ollama') {
      if (exact !== tag) continue
    } else if (term && ![tag, candidate.item, candidate.folder].some(value =>
          value && safe(value).normalize('NFC').toLowerCase().includes(term))) continue
    if (total >= start && items.length < libraryPageSize) items.push({index, tag})
    total++
  }
  return {items, total}
}

function localLibraryPicker(candidates, select, cls = '', hints = null) {
  const kind = candidates[0]?.source
  const input = el('input', 'rename providerSearch')
  input.type = 'search'
  input.autocomplete = 'off'
  input.autocapitalize = 'off'
  input.setAttribute('autocorrect', 'off')
  input.spellcheck = false
  const label = kind === 'ollama' ? w.providerFindTag : w.providerFindFolder
  input.placeholder = label
  input.setAttribute('aria-label', label)
  const status = el('p', 'muted providerCount')
  status.role = 'status'
  const rows = el('div', 'providerChoices')
  let page = 0
  const reset = button(w.clear, () => {
    input.value = ''
    render(0)
    input.focus()
  }, 'providerReset link')
  const prev = button(w.savedPrevious, () => render(page - 1), 'link')
  const next = button(w.savedNext, () => render(page + 1), 'link')
  const pages = el('div', 'libraryPages', prev, next)
  const picker = el('section', 'libraryPicker',
    el('div', 'libraryFilter', input, reset), status, pages, rows)
  function render(current) {
    page = current
    const {items,total} = localLibraryPage(candidates,input.value,page,hints?.order)
    reset.disabled = !input.value
    prev.disabled = page === 0
    next.disabled = (page + 1) * libraryPageSize >= total
    pages.hidden = total <= libraryPageSize
    status.textContent = total ? format('providerShowing', {
      first:page * libraryPageSize + 1, last:page * libraryPageSize + items.length, total,
    }) : w.providerNoMatch
    rows.replaceChildren(...items.map(({index,tag}) => {
      const c = candidates[index]
      const title = tag || c.item || c.folder.split('/').pop()
      const choice = button(el('span', '',
        hints?.indices.has(index) ? el('strong', 'providerHint', w.providerHint) : null,
        el('bdi', '', safe(title)),
        tag ? el('bdi', 'muted', safe(c.item)) : null, el('bdi', 'muted', safe(c.folder))), () => {
        if (busy || !choice.isConnected || !dialog.open || !rows.contains(choice)) return
        select(c, String(index))
      }, 'candidate ' + cls)
      return choice
    }))
  }
  input.oninput = () => render(0)
  render(0)
  return picker
}
