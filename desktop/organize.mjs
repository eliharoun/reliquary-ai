// Local view state only. The worker owns memberships and returns the committed version.
let filters = {},
  redraw
const categories = ['backup', 'health', 'size']
function resetView() {
  filters = {}
  query = ''
  main.querySelector('input[type=search]').value = ''
  redraw()
}
function repaint(selector) {
  redraw()
  main.querySelector(selector)?.focus({ preventScroll: true })
}
function selectedButton(text, fn, cls, selected, glyph) {
  const item = button(text, fn, cls, glyph)
  item.setAttribute('aria-pressed', String(!!selected))
  return item
}
function favorite(m) {
  const marked = collection.organizer.favorites.includes(m.content_id)
  const title = (marked ? w.unstar : w.star) + ' · ' + modelLabel(m)
  const b = selectedButton(
    '',
    async () => {
      if (busy) return
      b.setAttribute('aria-busy', 'true')
      if (await changeLibrary({ change: 'favorite', content: m.content_id })) {
        const tile = Array.from(main.querySelectorAll('.tile')).find((tile) => tile.dataset.id === m.id)
        if (!dialog.open)
          (tile?.querySelector('.star') ?? main.querySelector('.favorites'))?.focus({
            preventScroll: true,
          })
        live.textContent = format(marked ? 'unstarred' : 'starred', { name: m.name })
      }
      b.removeAttribute('aria-busy')
    },
    'star',
    marked,
    'star',
  )
  b.title = title
  b.setAttribute('aria-label', title)
  return b
}
async function changeLibrary(change) {
  if (busy) return false
  const data = await request('organize', { ...change, revision: collection.organizer.revision }, null)
  if (!data) return false
  collection.organizer = data
  if (filters.collection && !Object.hasOwn(data.collections, filters.collection))
    delete filters.collection
  redraw(true)
  return true
}
function openCollections(model) {
  const list = collection.organizer.collections
  const entries = Object.entries(list)
  const content = model?.content_id
  const create = primary(w.newCollection, () => nameCollection(null, model), 'plus')
  const children = entries.map(([name, ids]) => {
    if (model) {
      const selected = ids.includes(content)
      const b = selectedButton(
        name,
        async () => {
          if (await changeLibrary({ change: 'membership', content, name })) {
            openCollections(model)
            Array.from(dialog.querySelectorAll('.membership'))
              .find((item) => item.textContent === name)
              ?.focus()
          }
        },
        'option membership',
        selected,
        selected ? 'check' : 'plus',
      )
      return b
    }
    const count = rows.filter((m) => ids.includes(m.content_id)).length
    const view = button(
      el('span', '', name, el('span', 'muted', ' · ' + count)),
      () => {
        filters.collection = name
        dismiss()
        repaint('.collections')
      },
      'option openCollection',
      filters.collection === name ? 'check' : 'layers',
    )
    const edit = button(w.rename, () => nameCollection(name), 'link renameCollection')
    const remove = button(w.remove, () =>
      sheet(
        w.removeCollection,
        el('strong', '', name),
        el('p', '', w.keepModels),
        actions(
          button(w.cancel, () => openCollections()),
          primary(w.remove, async () => {
            if (await changeLibrary({ change: 'delete', name })) openCollections()
          }),
        ),
      ),
    )
    return el('div', 'listRow', view, edit, remove)
  })
  sheet(
    model ? w.addCollection : w.collections,
    model ? el('strong', '', safe(model.name)) : null,
    el('p', 'muted', model ? w.membershipHint : w.collectionHint),
    !entries.length ? el('p', 'empty', w.noCollections) : null,
    ...children,
    actions(
      button(w.done, () => {
        dismiss()
        main.querySelector('.collections')?.focus({ preventScroll: true })
      }),
      create,
    ),
  )
}
function nameCollection(previous, model) {
  const input = el('input', 'rename')
  input.autocomplete = 'off'
  input.maxLength = 48
  input.value = previous || ''
  const error = el('div', 'error')
  error.role = 'alert'
  const save = primary(previous ? w.rename : w.createCollection, async () => {
    const name = input.value.trim()
    if (
      !name ||
      /[\u0000-\u001f\u007f-\u009f\u061c\u200e\u200f\u2028-\u202e\u2066-\u2069]/u.test(name)
    ) {
      error.textContent = w.invalidName
      input.focus()
      return
    }
    if (
      Object.keys(collection.organizer.collections).some(
        (item) => item !== previous && item.toLowerCase() === name.toLowerCase(),
      )
    ) {
      error.textContent = w.duplicateName
      input.select()
      return
    }
    const keep = previous && previous === filters.collection
    const changed = await changeLibrary(
      previous
        ? { change: 'rename', name: previous, new_name: name }
        : { change: 'create', name, ...(model ? { content: model.content_id } : {}) },
    )
    if (!changed) return
    if (keep) {
      filters.collection = name
      redraw()
    }
    openCollections(model)
  })
  input.onkeydown = (e) => {
    if (e.key === 'Enter' && !e.isComposing) save.click()
  }
  sheet(
    previous ? w.renameCollection : w.newCollection,
    el('label', '', w.collectionName, input),
    error,
    model ? el('p', 'muted', format('addFirst', { name: model.name })) : null,
    actions(
      button(w.cancel, () => openCollections(model)),
      save,
    ),
  )
  input.focus()
  input.select()
}
function filterDialog() {
  const draft = { ...filters }
  const select = (id, options) => {
    const control = el('select', '')
    for (const key of options)
      control.add(
        new Option(
          key === 'attention' ? w.issue : w[key] || w.any,
          key,
          key === draft[id],
          key === draft[id],
        ),
      )
    control.onchange = () => {
      draft[id] = control.value
      update()
    }
    return el('label', 'filterField', w[id === 'backup' ? 'backupStatus' : id], control)
  }
  const apply = primary(w.apply, () => {
    filters = draft
    dismiss()
    repaint('.filters')
  })
  const update = () => {
    const count = filterModels(search(rows, query, order), draft, collection.organizer).length
    apply.firstElementChild.textContent = format('showCount', { count })
  }
  update()
  sheet(
    w.filters,
    select('backup', ['', 'single', 'remembered']),
    select('health', ['', 'recent', 'overdue', 'attention']),
    select('size', ['', 'small', 'large']),
    el('p', 'muted', w.rememberedNote),
    actions(
      button(w.reset, () => {
        for (const id of categories) delete filters[id]
        dismiss()
        repaint('.filters')
      }),
      button(w.cancel, dismiss),
      apply,
    ),
  )
}
function toolbar(sort) {
  const bar = el('div', 'libraryTools')
  if (page === 'models' && rows.length >= 2)
    bar.append(button(w.compare, compareModels, 'compareModels'))
  if (collection.organizer) {
    bar.append(
      selectedButton(
        w.favorites,
        () => {
          filters.favorite = !filters.favorite
          repaint('.favorites')
        },
        'favorites',
        filters.favorite,
        'star',
      ),
      button(w.collections, () => openCollections(), 'collections', 'layers'),
    )
  }
  const count = categories.filter((key) => filters[key]).length
  bar.append(button(w.filters + (count ? ' · ' + count : ''), filterDialog, 'filters', 'filters'), sort)
  return bar
}
function activeFilters() {
  const bar = el('div', 'applied')
  for (const key of ['collection', ...categories]) {
    if (filters[key]) {
      const name =
        key === 'collection' ? filters[key] : filters[key] === 'attention' ? w.issue : w[filters[key]]
      const clear = button(
        name + ' ×',
        () => {
          delete filters[key]
          repaint('.filters')
        },
        'chip',
      )
      clear.setAttribute('aria-label', format('removeFilter', { name }))
      bar.append(clear)
    }
  }
  if (bar.childElementCount) bar.append(button(w.resetAll, resetView, 'link'))
  return bar
}
async function specifications(m) {
  const data = await request('specs', { model: m.id }, w.ready)
  if (!data) return
  const h = data.header
  const number = (n) => (Number.isSafeInteger(n) ? n.toLocaleString('en') : w.unknown)
  const value = (v) => (typeof v === 'string' && v !== 'unknown' ? v : w.unknown)
  const files = el(
    'details',
    '',
    el('summary', '', w.files + ' · ' + number(data.file_count)),
    ...data.files.map((f) =>
      el(
        'details',
        'file',
        el('summary', '', safe(f.path) + ' · ' + bytes(f.size)),
        fact(w.bytesExact, number(f.size)),
        fact(w.digest, f.sha256),
      ),
    ),
  )
  if (data.file_count > data.files.length) files.append(el('p', 'muted', w.fileLimit))
  sheet(
    w.specs,
    el('div', '', el('div', 'thumb', cover(m), safe(m.name), ' · ', bytes(m.total_bytes))),
    fact(w.fileFormat, h?.format || value(data.format)),
    fact(w.purpose, value(data.purpose)),
    fact(w.source, value(data.source)),
    fact(w.publisher, value(data.publisher)),
    fact(w.licence, value(data.licence)),
    fact(w.recoveryFormat, value(data.recovery)),
    fact(w.chatCapability, value(data.chat)),
    fact(w.visionCapability, value(data.vision)),
    h
      ? el(
          'section',
          'headerFacts',
          el('h3', '', w.weightHeader),
          fact(w.file, h.file),
          fact(w.tensors, number(h.tensors)),
          h.types ? fact(w.types, h.types.join(', ')) : null,
          h.elements != null ? fact(w.elements, number(h.elements)) : null,
          h.format === 'GGUF'
            ? el(
                'div',
                '',
                fact(w.architecture, value(h.architecture)),
                fact(w.layers, number(h.layers)),
                fact(w.context, number(h.context)),
                fact(w.quantization, number(h.quantization)),
              )
            : null,
        )
      : null,
    el('p', 'muted', h ? w.headerNote : w.noHeader),
    files,
    actions(
      button(w.back, () => details(m)),
      close(),
    ),
  )
}
