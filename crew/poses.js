// Where everybody stands. World units: one figure is about 0.9 tall. y = height of the plinth underfoot.
// Order of names matches CREW. `frame` is the box the camera fits into the scene's empty HTML slot.
const N = ['Forge', 'Scout', 'Quill', 'Ledger', 'Pixel', 'Atlas', 'Nova'];
const at = o => N.map(n => { const [x, z, y = 0, yaw = 0, w = 1.14, d = 1.0] = o[n]; return { x, z, y, yaw, w, d }; });

export const WIDE = {
  hero: {
    frame: { c: [0, .8, 0], w: 6.75, h: 2.25, pitch: .15 },
    figs: at({ Scout: [-2.72, .05, 0, .28], Quill: [-1.72, -.95, .5, .08], Forge: [-.92, .62, 0, .1], Pixel: [.16, -.85, .72, 0, 1.3], Atlas: [1.02, .6, 0, -.1], Nova: [1.92, -.95, .38, -.16], Ledger: [2.78, .05, 0, -.26] }),
  },
  team: {
    frame: { c: [0, .5, 0], w: 7.7, h: 1.3, pitch: .13 },
    figs: at({ Ledger: [-3.12, 0, 0, .1], Scout: [-2.08, 0, 0, .06], Forge: [-1.04, 0, 0, .03], Pixel: [0, 0], Atlas: [1.04, 0, 0, -.03], Quill: [2.08, 0, 0, -.06], Nova: [3.12, 0, 0, -.1] }),
  },
  hand: {
    frame: { c: [0, .72, 0], w: 7.0, h: 1.75, pitch: .15 },
    figs: at({ Scout: [-2.7, .35, 0, .16], Forge: [-.9, .35, 0, .08], Atlas: [.9, .35, 0, -.08], Quill: [2.7, .35, 0, -.16], Ledger: [-1.8, -1.5, .42, .1], Pixel: [0, -1.5, .42, 0, 1.24], Nova: [1.8, -1.5, .42, -.1] }),
  },
  ask: {
    frame: { c: [0, .8, .4], w: 4.1, h: 2.2, pitch: .2 },
    figs: at({ Forge: [0, 1.35, .13], Scout: [-1.42, .1, 0, .5], Atlas: [1.42, .1, 0, -.5], Quill: [-.82, -1.15, .34, .28], Nova: [.78, -1.15, .34, -.28], Pixel: [-1.82, -1.3, 0, .4], Ledger: [1.84, -1.3, 0, -.4] }),
  },
  app: {
    frame: { c: [0, .72, 0], w: 7.0, h: .95, pitch: .05 },
    figs: at({ Scout: [-2.85, 0, 0, .1], Forge: [-1.9, 0, -.04, .06], Quill: [-.95, 0, -.02], Pixel: [0, 0, .12], Atlas: [.95, 0, 0], Ledger: [1.9, 0, .02, -.06], Nova: [2.85, 0, -.06, -.1] }),
  },
  dl: {
    frame: { c: [0, 1.86, 0], w: 4.3, h: 4.1, pitch: .1 },
    figs: at({ Forge: [-1.62, .95, 0, .3], Scout: [1.62, .95, 0, -.3], Quill: [-.58, 1.05, 0, .12], Atlas: [.58, 1.05, 0, -.12], Nova: [-1.05, 2.1], Pixel: [0, 2.2], Ledger: [1.05, 2.1] }),
  },
};
export const NARROW = {
  hero: {
    frame: { c: [0, .98, 0], w: 3.2, h: 3.15, pitch: .17 },
    figs: at({ Quill: [-.98, -1.3, 1.02, .1, .98], Pixel: [.04, -1.35, 1.32, 0, .98], Nova: [1.02, -1.3, .92, -.1, .98], Scout: [-1.02, .1, 0, .16], Atlas: [1.02, .1, 0, -.16], Forge: [-.42, .98, 0, .05], Ledger: [.5, 1.0, 0, -.05] }),
  },
  team: {
    frame: { c: [0, 1.08, 0], w: 3.95, h: 2.85, pitch: .13 },
    figs: at({ Ledger: [-1.47, -1.1, 1.42, .05, .96], Scout: [-.49, -1.1, 1.42, .02, .96], Forge: [.49, -1.1, 1.42, -.02, .96], Pixel: [1.47, -1.1, 1.42, -.05, .96], Atlas: [-1.12, .6], Quill: [0, .6], Nova: [1.12, .6] }),
  },
  hand: {
    frame: { c: [0, 1.0, 0], w: 3.4, h: 3.1, pitch: .15 },
    figs: at({ Scout: [-.78, -1.1, 1.42, .12, 1.5, 1.6], Forge: [.78, -1.1, 1.42, -.12, 1.5, 1.6], Atlas: [.78, .7, 0, -.1], Quill: [-.78, .7, 0, .1], Ledger: [-3.8, -1.2], Pixel: [3.8, -1.2], Nova: [4.8, -1.2] }),
  },
  ask: {
    frame: { c: [0, .8, .4], w: 3.7, h: 2.25, pitch: .2 },
    figs: at({ Forge: [0, 1.35, .13], Scout: [-1.15, .1, 0, .5], Atlas: [1.15, .1, 0, -.5], Quill: [-.62, -1.15, .34, .28], Nova: [.6, -1.15, .34, -.28], Pixel: [-1.75, -1.35, 0, .5], Ledger: [1.7, -1.35, 0, -.5] }),
  },
  app: {
    frame: { c: [0, .72, 0], w: 3.95, h: .95, pitch: .05 },
    figs: at({ Scout: [-1.45, 0, 0, .08], Forge: [-.48, 0, -.04], Quill: [.48, 0, -.02], Pixel: [1.45, 0, .12, -.08], Atlas: [-.9, -.8, -1.6], Ledger: [0, -.8, -1.6], Nova: [.9, -.8, -1.6] }),
  },
  dl: WIDE.dl,
};
export const KEYS = ['hero', 'team', 'hand', 'hand', 'ask', 'app', 'dl'];
export const RELAY = ['Scout', 'Forge', 'Atlas', 'Quill'];
