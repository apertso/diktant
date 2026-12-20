const lines = document.querySelector('#lines')
const paths = Array.from({ length: 26 }, () => {
  const path = document.createElementNS(lines.namespaceURI, 'path')
  path.setAttribute('stroke-width', '1.2')
  path.setAttribute('stroke-opacity', '.66')
  return lines.appendChild(path)
})

function draw(phase) {
  paths.forEach((path, i) => {
    const t = i / (paths.length - 1)
    let d = ''
    for (let x = 0; x <= 600; x += 3) {
      const u = x / 600
      const envelope = Math.sin(Math.PI * u) ** 2
      const a = Math.sin(17 * u + 3.8 * t + phase)
      const b = Math.cos(28 * u - 3.2 * t - phase)
      const y = 85 + envelope * (46 * a + 28 * b) + 5 * Math.sin(12 * u - 5 * t)
      d += (x ? 'L' : 'M') + x + ' ' + y.toFixed(1)
    }
    path.setAttribute('d', d)
  })
}

const sample = document.querySelector('#sample')
const accent = sample.querySelector('span')
const duration = document.querySelector('.duration')
const buttons = document.querySelectorAll('.languages button')
const examples = {
  en: [sample.firstChild.data, accent.textContent, accent.lang],
  es: ['Nos vemos en la estación. ', 'See you there!', 'en'],
  ru: ['Встретимся на вокзале. ', 'See you there!', 'en']
}
let language = 'en'
let frame

function play() {
  cancelAnimationFrame(frame)
  const [first, second, other] = examples[language]
  sample.lang = language
  accent.lang = other
  const reduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches
  const start = performance.now()
  function update(now) {
    const progress = reduced ? 1 : Math.min(1, (now - start) / 4000)
    const count = Math.floor(progress * (first.length + second.length))
    sample.firstChild.data = first.slice(0, count)
    accent.textContent = second.slice(0, Math.max(0, count - first.length))
    duration.textContent = '00:0' + Math.floor(4 * progress)
    draw(progress * Math.PI * 4)
    if (progress < 1) frame = requestAnimationFrame(update)
  }
  update(start)
}

draw(0)
buttons.forEach(button => button.addEventListener('click', () => {
  language = button.dataset.lang
  buttons.forEach(b => b.setAttribute('aria-pressed', String(b === button)))
  play()
}))
document.querySelector('.replay').addEventListener('click', play)
document.querySelector('.controls').hidden = false

const dialog = document.querySelector('dialog')
const demo = dialog.querySelector('img')
document.querySelector('#watch').addEventListener('click', event => {
  if (!dialog.showModal || event.ctrlKey || event.metaKey || event.shiftKey) return
  event.preventDefault()
  demo.src = event.currentTarget.href
  dialog.showModal()
})
dialog.addEventListener('close', () => demo.removeAttribute('src'))
