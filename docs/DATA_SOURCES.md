# Data sources

Real-world data that ships inside the game, and how it was made. Nothing here is
from the original game.

## Accurate Earth (`crates/ffe-core/assets/earth.bin`, 789 KB)

Packed by `tools/earth/pack_earth.py`; read by `ffe_core::earth`.

| Part | Source | Licence |
|---|---|---|
| Land and sea (a 4096 x 2048 mask) | [Natural Earth](https://www.naturalearthdata.com/) `ne_50m_land`, 1:50m physical vectors | Public domain |
| Thames centreline (Modern presentation) | [Natural Earth](https://www.naturalearthdata.com/downloads/10m-physical-vectors/10m-rivers-lake-centerlines/) `ne_10m_rivers_lake_centerlines`, 1:10m physical vectors | Public domain |
| Land heights (a 2048 x 1024 grid, square-root coded) | AWS Open Data "Terrain Tiles" (Mapzen), Terrarium encoding, zoom 4, [documented here](https://github.com/tilezen/joerd/blob/master/docs/data-sources.md) | Built from SRTM, GEBCO, ETOPO1 and other public sources; attribution as that page lists |

Only the packed grids are kept. The shapefile and the tiles were downloaded
once, unpacked in a scratch folder and are not in the repository. To rebuild,
fetch the same two inputs and run the command at the top of the tool.

The sea's depth is not surveyed: it is made from the distance to the coast
(`ffe_core::earth`), so the sea floor, continental shelves and trenches are not
the real ones. City positions in `ffe_core::earth::CITIES` are public
latitude and longitude values.
