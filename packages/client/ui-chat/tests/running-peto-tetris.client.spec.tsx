// @vitest-environment jsdom
/** Peto: the running Chat status shows Peto Web's Tetris board instead of DeepSeek's whale tail. */

import { cleanup, render } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { RunningPetoTetris } from '../src/client/chat/RunningPetoTetris.tsx'
import { mountPetoTetris, PetoTetrisAutoplay, petoTetrisFrame } from '../src/client/chat/peto-tetris.ts'

afterEach(() => {
  Reflect.deleteProperty(window, 'devicePixelRatio')
  cleanup()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

/** A 2D context that records the cells drawn, enough for the board's calls. */
function fakeContext() {
  const cells: Array<{ fill: string; alpha: number }> = []
  const context = {
    fillStyle: '', globalAlpha: 1,
    setTransform: vi.fn(), clearRect: vi.fn(), beginPath: vi.fn(), roundRect: vi.fn(),
    fill() { cells.push({ fill: this.fillStyle, alpha: this.globalAlpha }) },
  }
  return { context, cells }
}

function canvasWith(context: unknown): HTMLCanvasElement {
  const canvas = document.createElement('canvas')
  vi.spyOn(canvas, 'getContext').mockReturnValue(context as CanvasRenderingContext2D)
  vi.spyOn(canvas, 'getBoundingClientRect').mockReturnValue({ width: 14, height: 14 } as DOMRect)
  canvas.style.color = 'rgb(20, 40, 120)'
  document.body.append(canvas)
  return canvas
}

function stubMedia(matches: Record<string, boolean>) {
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: matches[query] ?? false, addEventListener: vi.fn(), removeEventListener: vi.fn(),
  }))
}

describe('RunningPetoTetris', () => {
  it('renders a decorative canvas in the running icon footprint without the whale', () => {
    stubMedia({})
    const view = render(<RunningPetoTetris />)
    const icon = view.container.firstElementChild!
    expect(icon.tagName).toBe('SPAN')
    expect(icon.getAttribute('aria-hidden')).toBe('true')
    expect(icon.getAttribute('data-peto-running-icon')).toBe('animate')
    expect(icon.children).toHaveLength(1)
    expect(icon.firstElementChild?.tagName).toBe('CANVAS')
    expect(view.container.querySelector('svg')).toBeNull()
  })

  it('holds a still board when the system asks for less motion or forced colors', () => {
    stubMedia({ '(prefers-reduced-motion: reduce)': true })
    expect(render(<RunningPetoTetris />).container.firstElementChild?.getAttribute('data-peto-running-icon')).toBe('still')
    cleanup()
    stubMedia({ '(forced-colors: active)': true, '(prefers-reduced-motion: reduce)': true })
    expect(render(<RunningPetoTetris />).container.firstElementChild?.getAttribute('data-peto-running-icon')).toBe('forced')
  })
})

describe('mountPetoTetris', () => {
  it('draws a still frame once in the light palette and starts no loop', () => {
    const frame = vi.fn()
    vi.stubGlobal('requestAnimationFrame', frame)
    const { context, cells } = fakeContext()
    const stop = mountPetoTetris(canvasWith(context), 'still')
    // One draw of 36 cells, plus a redraw when the size watch reports the first size.
    const draws = cells.length / 36
    expect(Number.isInteger(draws) && draws >= 1).toBe(true)
    // The T piece of the still frame and one brick below it, in the light palette's purple.
    expect(cells.filter(cell => cell.fill === 'rgb(135,55,205)')).toHaveLength(5 * draws)
    expect(frame).not.toHaveBeenCalled()
    stop()
  })

  it('draws forced colors in the text color only', () => {
    const { context, cells } = fakeContext()
    mountPetoTetris(canvasWith(context), 'forced')()
    expect(new Set(cells.map(cell => cell.fill))).toEqual(new Set(['rgb(20, 40, 120)']))
  })

  it('plays until stopped', () => {
    const callbacks: FrameRequestCallback[] = []
    vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => callbacks.push(callback))
    const cancel = vi.fn()
    vi.stubGlobal('cancelAnimationFrame', cancel)
    const { context, cells } = fakeContext()
    const stop = mountPetoTetris(canvasWith(context), 'animate')
    for (let ms = 0; ms < 3000; ms += 50) callbacks.at(-1)!(ms)
    expect(cells.length).toBeGreaterThanOrEqual(36 * 60)
    // Pieces land within three seconds, so some cells carry a piece color instead of the faint grid.
    expect(cells.some(cell => cell.fill.startsWith('rgb(') && !cell.fill.includes(' '))).toBe(true)
    stop()
    expect(cancel).toHaveBeenCalledOnce()
  })
})

/** A repeatable Math.random, so the bot plays the same game on every run. */
function seeded(seed: number): () => number {
  let state = seed
  return () => {
    state = (state * 1664525 + 1013904223) % 4294967296
    return state / 4294967296
  }
}

describe('PetoTetrisAutoplay', () => {
  it('flashes only full rows, and fades the pieces out on a lost game instead of flashing the board', () => {
    vi.spyOn(Math, 'random').mockImplementation(seeded(7))
    const engine = new PetoTetrisAutoplay()
    let cleared = 0
    let fading = 0
    for (let i = 0; i < 20000; i++) {
      engine.update(0.05)
      const frame = petoTetrisFrame()
      engine.render(frame)
      const rows = new Set<number>()
      frame.flash.forEach((value, k) => { if (value > 0) rows.add(Math.floor(k / 6)) })
      for (const y of rows) for (let x = 0; x < 6; x++) expect(frame.cells[y * 6 + x], `row ${String(y)} flashes before it is full`).toBeGreaterThan(0)
      if (rows.size > 0) cleared++
      if (frame.fade < 1) {
        fading++
        expect(rows.size).toBe(0)
        expect(frame.fade).toBeGreaterThanOrEqual(0)
      }
    }
    // A 6×6 game both clears rows and loses often, so both scenes appear.
    expect(cleared).toBeGreaterThan(0)
    expect(fading).toBeGreaterThan(0)
  })
})

describe('mountPetoTetris at a fractional scale', () => {
  it('keeps playing after the board was hidden', () => {
    const pending: FrameRequestCallback[] = []
    vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => pending.push(callback))
    vi.stubGlobal('cancelAnimationFrame', vi.fn())
    const sizeWatch: { changed?: () => void } = {}
    vi.stubGlobal('ResizeObserver', class {
      constructor(changed: () => void) { sizeWatch.changed = changed }
      observe(): void {}
      disconnect(): void {}
    })
    const { context, cells } = fakeContext()
    const canvas = canvasWith(context)
    const stop = mountPetoTetris(canvas, 'animate')
    const box = vi.spyOn(canvas, 'getBoundingClientRect')
    box.mockReturnValue({ width: 0, height: 0 } as DOMRect)
    sizeWatch.changed?.()
    pending.shift()?.(16)
    expect(cells).toEqual([])
    expect(pending).toHaveLength(1)
    box.mockReturnValue({ width: 20, height: 20 } as DOMRect)
    sizeWatch.changed?.()
    expect(cells).toHaveLength(36)
    pending.shift()?.(32)
    expect(cells).toHaveLength(72)
    stop()
  })

  it('clears the whole rounded canvas in device pixels before drawing at the rounded scale', () => {
    Object.defineProperty(window, 'devicePixelRatio', { configurable: true, value: 1.375 })
    const calls: string[] = []
    const { context } = fakeContext()
    context.setTransform = vi.fn((...args: number[]) => { calls.push(`setTransform ${args.join(',')}`) })
    context.clearRect = vi.fn((...args: number[]) => { calls.push(`clearRect ${args.join(',')}`) })
    const callbacks: FrameRequestCallback[] = []
    vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => callbacks.push(callback))
    vi.stubGlobal('cancelAnimationFrame', vi.fn())
    const canvas = canvasWith(context)
    vi.spyOn(canvas, 'getBoundingClientRect').mockReturnValue({ width: 20, height: 20 } as DOMRect)
    const stop = mountPetoTetris(canvas, 'animate')
    for (let ms = 0; ms < 100; ms += 16) callbacks.at(-1)!(ms)
    // 20 CSS px at 137.5% rounds to 28 device px, drawn at 28 / 20 = 1.4.
    expect(canvas.width).toBe(28)
    expect(canvas.height).toBe(28)
    const clears = calls.filter(call => call.startsWith('clearRect'))
    expect(clears.length).toBeGreaterThanOrEqual(3)
    expect(new Set(clears)).toEqual(new Set(['clearRect 0,0,28,28']))
    const first = calls.indexOf('clearRect 0,0,28,28')
    expect(calls[first - 1]).toBe('setTransform 1,0,0,1,0,0')
    expect(calls[first + 1]).toBe('setTransform 1.4,0,0,1.4,0,0')
    stop()
  })
})
