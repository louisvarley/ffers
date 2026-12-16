# FFERS Ship Skin Workshop

From the repository root on Windows, install the dependencies and launch the app.

```powershell
python -m pip install -r tools/ship-skin-remaster/requirements.txt
python tools/ship-skin-remaster/workshop.py
```

You can also double-click [Launch.bat](Launch.bat) after installing the dependencies.

## Workflow

1. Choose the FFED3D folder and check the table. Select a ship to edit its name, civilian count and livery roles. Double-click a role cell to toggle it, then **Save row**.
2. Select one or more ships with Ctrl or Shift. Click **Run selected ships**. The workshop generates every missing livery for those ships through OpenAI, with up to **Parallel jobs** requests at once (default 3, maximum 6). Failures are listed at the end, and successful liveries are kept.
3. The **Generated** column shows a tick when every planned livery for a ship has an image. Otherwise it shows a count such as `2/4`.
4. Review the generated atlases. Use **View full-size files** to check UV islands, seams, windows and vents against the original. Reject stray lettering, tribal markings and new artwork.
5. Select the ships you're happy with and click **Approve and install**. The workshop approves all of their liveries, backs up any existing files, and writes the new skins, 4K exports and manifests into the FFED3D folder you chose. It asks first and lists the ships and the number of liveries.

Install is all-or-nothing per ship: it stops before touching any file if a planned livery is missing or two liveries are identical.

**Regenerate a single skin:** select one ship, pick the livery in the drop-down next to **Generate selected livery**, and click it. This replaces that livery and clears its approval, so approve it again before installing.

Advanced: **Approve atlas** approves a single livery without installing, and **Import image** brings in an atlas from ChatGPT or another source. Use **Prepare prompt + atlas** to copy the atlas and prompt for manual handling.

Livery prompts forbid tribal markings and new artwork (faces, mouths, animals, emblems or nose art). Original artwork is kept as it is.

## Export and backups

Enable **Use local GPU for 4K** when your ComfyUI instance is running. The defaults are `http://localhost:7821` and `RealESRGAN_x4plus.pth`, matching the existing local workshop. GPU errors stop the ship export before its source files are moved. With GPU disabled, Pillow resizes the approved image to 4K. Low and medium tiers are generated locally.

Albedo exports preserve the original texture's opacity. For opaque originals, the workshop fills transparent areas in the edited atlas with pixels from the original texture, including after the 4K GPU pass.

The app writes named 2K PNGs into each ship directory. Three civilian skins and police produce `skin.png`, `skin1.png`, `skin2.png`, and `skinpolice.png`. Each livery also gets a map set at **512, 1024, 2048, and 4096** under `skins/<slot>/<tier>/`. The longest edge determines the tier. Material maps reuse aligned authored companions where available and otherwise use shallow source-derived height and normals, conservative roughness and metallic values, white AO and black emissive defaults.

Each ship receives `model.toml` with `mesh = "model.x"` and relative map paths. The tool writes `skinimperial` and `skinfederal` manifests for the planned game support. The current game's strict parser does not yet recognize those two names.

The app retains the first original atlas for repeat runs. It backs up recognized old root liveries and legacy variants in `skinpack` before replacing exports. It leaves legacy INI files, mesh references, UV guides, and authored companion maps available. Legacy INIs may still refer to variants listed for cleanup. Workshop data and dated backup folders live under `.cache/ship-skin-remaster/`, outside the assets. To restore a ship manually, move the generated outputs listed in its manifest out of the asset directory, then copy the contents of that ship's dated backup back into its asset directory.
