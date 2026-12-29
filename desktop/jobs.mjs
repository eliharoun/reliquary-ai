// Only signed job summaries reach this list. Read detailed status on demand.
async function agentJobs(offset = 0) {
  reviewing = false
  const page = await request('jobs', { offset: String(offset) })
  if (!page) return
  sheet(w.agentJobs,
    el('p', 'muted', w.jobsScope),
    button(w.pendingApprovals, () => pendingApprovals(offset), 'link pendingApprovals', 'arrow'),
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
    deadlines.set(instruction, until)
    list.append(el('section', 'workItem approvalItem',
      el('strong', '', w.jobActions[item.action]),
      item.effect === 'permanent' ? warning(w.approvalEffects.permanent) :
        el('p', '', w.approvalEffects[item.effect]),
      item.network ? warning(w.approvalOnline) : el('p', 'muted', w.approvalOffline),
      fact(w.expiry, new Date(until).toLocaleString('en-GB')),
      instruction))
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
