# Modern surface materials

These textures come from ambientCG under the
[CC0 1.0 public domain dedication](https://docs.ambientcg.com/license/).

| Game material | ambientCG source |
|---|---|
| Lift metal, 2K | [Metal032](https://ambientcg.com/a/Metal032) |
| Landing pad concrete, 2K | [Concrete032](https://ambientcg.com/a/Concrete032) |
| Forest floor | [Ground053](https://ambientcg.com/a/Ground053) |
| Beach sand | [Ground055L](https://ambientcg.com/a/Ground055L) |
| Snow | [Snow005](https://ambientcg.com/a/Snow005) |
| Rock, regolith and cliffs, 2K | [Rock025](https://ambientcg.com/a/Rock025) |
| Meadow terrain, 2K | [Grass004](https://ambientcg.com/view?id=Grass004) |
| Spaceport lawns | [Grass004](https://ambientcg.com/view?id=Grass004) |
| Spaceport paths | [PavingStones036](https://ambientcg.com/view?id=PavingStones036) |

The four 2K pairs use ambientCG's 2K JPG downloads. Non-square maps are
resampled to square layers. The other pairs use 1K PNG downloads resampled to
512 × 512. Each `colour.png` contains the source colour map.
Each `surface.png` packs the OpenGL normal map's X and Y into red and green
and perceptual roughness into blue. The concrete pair from
`Concrete032_2K-JPG.zip` also packs ambient occlusion into colour alpha and
displacement height into surface alpha. The renderer filters these channels
independently and uses the height for shallow, view-dependent relief. The
shader reconstructs the normal when sampling the map. The renderer
uses mipmaps and a bounded 2K cache for nearby surfaces, with 512 px layers
for distant surfaces, on the Low graphics preset, or when the 2K cache is full.

They ship in `asset.bin` with the rest of `assets`. If either map of a pair is missing, the
original procedural material is used.
