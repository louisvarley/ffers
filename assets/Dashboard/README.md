# Dashboard art

Modern graphics only. Edit a PNG, then restart the game.

## `glass` - used when the "Glass dashboard" enhancement is on

| File | What it is |
|---|---|
| `console-flight.png` (2560 x 468) | The console without anything that moves or lights |
| `console-sides.png` | Extended casing reference; the renderer registers its outer metal beneath the original console, preserving the centre and control positions |
| `console-pages.png` | Optional: a different one for menu pages |
| `key-*.png` (96 x 96) | The key symbols |

- The keys, radar, gauges, lever, scan screen and text are drawn on top at fixed
  places, so keep the console's layout. Transparent areas show the view.
- The shipped console is in `assets/Dashboard/glass`; copy it here to
  change it. The pictures used before 2026-12-09 are in `../glass-before-2026-12-09`.
- Only the transparency of a key symbol counts; the game colours it itself.
- Delete a file to get the game's own back.

## `console` - FFED3D's dashboard, used when the glass dashboard is off

`panel.png` is the console, `icons0.png` to `icons3.png` are the button rows,
`voidbutton.png` is an unavailable button, and `navigatepanel.png` and
`battlepanel.png` are the two screens. These are copies of the files the game was
already using. They now take priority over `assets/Textures/panelicons`. Keep the
proportions and layout of each picture; a larger size is fine.

The glass dashboard's radar and other moving parts are made in code and have no
files here.
