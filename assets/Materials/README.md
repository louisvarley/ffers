# Modern surface materials

These textures come from ambientCG under the
[CC0 1.0 public domain dedication](https://docs.ambientcg.com/license/).

| Game material | ambientCG source |
|---|---|
| Lift metal | [Metal032](https://ambientcg.com/a/Metal032) |
| Landing pad concrete | [Concrete034](https://ambientcg.com/a/Concrete034) |
| Forest floor | [Ground053](https://ambientcg.com/a/Ground053) |
| Beach sand | [Ground055L](https://ambientcg.com/a/Ground055L) |
| Snow | [Snow005](https://ambientcg.com/a/Snow005) |
| Rock | [Rock025](https://ambientcg.com/a/Rock025) |
| Spaceport lawns | [Grass004](https://ambientcg.com/view?id=Grass004) |
| Spaceport paths | [PavingStones036](https://ambientcg.com/view?id=PavingStones036) |

The bundled maps use the 1K PNG downloads resampled to the renderer's
512 × 512 texture layers. Each `-colour.png` contains the source colour map.
Each `-surface.png` packs the OpenGL normal map's X and Y into red and green
and perceptual roughness into blue. These three channels are read as linear
data. The shader reconstructs the normal when sampling the map.

`play.bat` and `launcher.bat` pack this directory into `assets.bin` with the
rest of the asset tree. Modern reads loose maps first, then the pack. If
either map of a pair is missing, the original procedural material is used.
