# asset-fetch

Search, preview and download free 3D models and textures for the art pipeline.

| Source | Kinds | Licence | Key |
|---|---|---|---|
| Sketchfab | models | per model (filter with `--license`) | `SKETCHFAB_TOKEN` in `.env` |
| Poly Haven | models, textures | CC0 | none |
| ambientCG | textures | CC0 | none |

RenderHub and other marketplaces are not supported: they have no public API, and
their licences vary by item.

## Setup

Put the Sketchfab token in the repo's `.env` (git-ignored):

```
SKETCHFAB_TOKEN=your-token-here
```

Standard library only. Pillow is optional and only needed for contact sheets.

## Search

```powershell
python tools/asset-fetch/fetch.py search "brick wall" --kind texture --sheet
python tools/asset-fetch/fetch.py search "spaceship" --kind model --source sketchfab --license cc0 by --sheet
```

`--sheet` writes `../ffers-art-source/previews/last-search.png`, a numbered grid of
thumbnails, so the list can be checked visually. `--json` prints the full results.

## Download

```powershell
python tools/asset-fetch/fetch.py download polyhaven red_brick --resolution 2k --format jpg
python tools/asset-fetch/fetch.py download ambientcg Bricks060 --resolution 2k --format jpg
python tools/asset-fetch/fetch.py download sketchfab <32-hex-uid>
```

Files go to `../ffers-art-source/<source>/<id>/`, outside the repository, as
CLAUDE.md requires. Each folder has a `meta.json` with the name, author, licence and
URL. Downloads that are not CC0 or CC BY are refused unless `--license` or `--force`
says otherwise, and nothing is left behind when a download is refused.

## Notes

- Sketchfab has no separate textures: a model's textures come with its download.
- Downloads are not converted. Turning a glTF into the game's `.x` format, or a
  texture into the `skins/` layout, is a separate step.
- Keys are read from `.env` or the environment, and are never printed.
- ambientCG is read through its v2 `full_json` endpoint
  (<https://docs.ambientcg.com/api/>), using `q`, `type`, `include` and `id`. The
  docs also describe a v3 `/api/v3/assets` endpoint, which is not used yet. They
  warn that the API is run by one person and may change without notice.
