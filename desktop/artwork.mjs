// Paper landscapes. Only numbers from the content seed enter the SVG geometry.
// The drawing is decorative and independent of a model's condition or capabilities.
const palettes = [
  '84ced3 fff2ca ffd574 a0c7b0 69a39a 327870 174941 10362e',
  'f4a473 ffeaba fff1bd f4ba78 e68b56 bc5736 903a2d 542436',
  '242350 9988c4 fff0c2 8273ab 584f95 34336c 212452 111631',
  '77add1 ffe0be fff4cc 95b4c6 5b8ca9 376480 204458 0d2d41',
  'ca7e92 ffdfba ffe2a7 eeb29b c77a80 904c6a 5c3a59 362a4e',
  '165675 7ac1ba fff0c9 5e9caa 327388 205470 173753 0c2339',
  'd6c091 fff1cd fff6dd c7b383 9c975e 5b7049 3b513c 263637',
  '7b96ce f4d7cb fff6ef b0a6cd 8188c1 59629b 3e4975 283350',
  'ba6460 ffe297 fff0c2 edaa61 c87639 954535 632e38 382030',
]
export function landscape(id) {
  let seed = 1729
  for (const char of id) seed = Math.imul(seed ^ char.charCodeAt(0), 16777619) >>> 0
  const random = () => {
    seed = (Math.imul(1664525, seed) + 1013904223) >>> 0
    return seed / 4294967296
  }
  const n = (lo, hi) => Math.floor(lo + random() * (hi - lo))
  const index = n(0, palettes.length)
  const [sky, air, sun, ...ridge] = palettes[index].split(' ').map((c) => '#' + c)
  const night = index === 2 || index === 5
  const terrain = n(0, 4)
  const water = terrain === 1 || terrain === 3
  const mirror = random() < 0.5
  const x = n(145, 501),
    y = n(61, 141),
    r = n(28, 58)
  let svg = `<svg xmlns="http://www.w3.org/2000/svg" width="720" height="480" viewBox="0 0 600 400">
  <defs>
  <linearGradient id="sky" x2="0" y2="1"><stop stop-color="${sky}"/><stop offset=".7" stop-color="${air}"/></linearGradient>
  <linearGradient id="sea" x2="0" y2="1"><stop stop-color="${air}"/><stop offset=".9" stop-color="${ridge[1]}"/></linearGradient>
  <linearGradient id="shade" x2=".23" y2="1"><stop stop-color="#fff" stop-opacity=".14"/><stop offset="1" stop-opacity=".2"/></linearGradient>
  </defs><rect width="600" height="400" fill="url(#sky)"/><g transform="${mirror ? 'translate(600 0) scale(-1 1)' : ''}">`
  const path = (d, color, alpha = 1) => {
    svg += `<path d="${d}" fill="${color}" opacity="${alpha}"/>`
  }
  const layer = (d, color) => {
    svg += `<path d="${d}" transform="translate(0 -3)" fill="#171531" opacity=".09"/>`
    path(d, color)
    path(d, 'url(#shade)')
  }
  if (night) {
    for (let k = 0; k < 46; k++) {
      const a = n(0, 600),
        b = n(0, 184),
        s = n(1, 5)
      path(
        `M${a} ${b - s}q0 ${s} ${s} ${s}q-${s} 0 -${s} ${s}q0 -${s} -${s} -${s}q${s} 0 ${s} -${s}`,
        sun,
        0.85,
      )
    }
  }
  svg += `<circle cx="${x}" cy="${y + 4}" r="${r + 1}" fill="#463035" opacity=".13"/><circle cx="${x}" cy="${y}" r="${r}" fill="${sun}"/>`
  if (!night) {
    for (let i = 0; i < 3; i++) {
      const a = n(-80, 540),
        b = n(58, 149)
      if (Math.abs(a + 60 - x) > 110)
        path(`M${a} ${b}q6 -13 27 -10q23 -36 47 -7q21 -12 30 9q20 -4 29 8Z`, '#fff5db', 0.76)
    }
    for (let i = 0; i < 3; i++)
      path(
        `M${(x > 300 ? 107 : 395) + i * 27} ${n(85, 130)}q10 0 14 5q6 -8 17 -9q-12 5 -16 14q-6 -8 -15 -10`,
        ridge[3],
        0.7,
      )
  }
  const pine = (a, b, h, c) => {
    svg += `<g transform="translate(${a} ${b}) scale(${h / 100})"><path fill="${c}" d="M-3 0v-14l-27 3 16-24-9 3 15-26-8 4L0-100l16 46-8-4 15 26-9-3 16 24-27-3V0Z"/><path fill="#fff" opacity=".08" d="M0-100V-12l-30 1 16-24-9 3 15-26-8 4Z"/></g>`
  }
  for (let i = 0; i < (water ? 3 : 5); i++) {
    const base = (water ? 202 : 198) + i * (water ? 27 : 43)
    const high = n(30, 95)
    let d = `M-50 ${base}`
    if ((terrain === 0 || terrain === 3) && i < 2) {
      for (let a = 0; a <= 750; a += 135) {
        const b = base - n(26, high + 30)
        d += `L${a - 35} ${b + 23}L${a - 20} ${b + 20}L${a} ${b}L${a + 46} ${b + 41}L${a + 59} ${b + 40}L${a + 92} ${base - 12}`
      }
    } else {
      const mid = n(168, 400)
      d += `C80 ${base - high * 2} ${mid - 72} ${base + 25} ${mid} ${base - 26}S530 ${base - high} 660 ${base - 35}`
    }
    layer(d + 'V430H-50Z', ridge[i])
  }
  if (water) {
    path('M0 251H600V400H0Z', 'url(#sea)')
    for (let i = 0; i < 54; i++) {
      const a = n(0, 600),
        b = n(255, 398)
      path(`M${a} ${b}h${n(8, 85)}l-18 1.5Z`, '#fff5dd', 0.52)
    }
    for (let i = 0; i < 19; i++)
      path(`M${x - n(4, 33)} ${255 + i * 5}h${n(18, 57)}l-5 2h-19Z`, sun, 0.65)
    const a = n(298, 454),
      b = n(294, 347)
    path(`M${a} ${b}v-42l-21 42Z m3 -33v33h13Z`, '#fff4d8')
    path(`M${a - 25} ${b + 3}h47l-7 5h-32Z`, ridge[3])
    layer('M0 229Q140 254 205 301L0 307Z', ridge[3])
    for (let k = 0; k < 45; k++) {
      const a = n(0, 190)
      pine(a, 253 + a * 0.25, n(18, 58) * (1 - a / 220), ridge[3])
    }
  }
  if (terrain !== 2) {
    layer('M-5 310Q91 352 252 406H-5Z', ridge[4])
    for (let k = 0; k < 15; k++) {
      const a = n(0, 212)
      pine(a, 332 + a * 0.37, n(60, 222) * (1 - a / 260), ridge[4])
    }
  }
  return svg + '</g></svg>'
}
