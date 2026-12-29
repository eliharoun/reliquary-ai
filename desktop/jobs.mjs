// Only signed job summaries reach this list. Read detailed status on demand.
async function agentJobs(offset = 0) {
  reviewing = false
  const page = await request('jobs', { offset: String(offset) })
  if (!page) return
  sheet(w.agentJobs,
    el('p', 'muted', w.jobsScope),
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
