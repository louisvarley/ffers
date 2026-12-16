"""Export full-detail prop meshes with Blender's background Python.

blender --background --disable-autoexec --python tools/export-prop-meshes.py
"""

from fnmatch import fnmatchcase
from hashlib import sha256
from pathlib import Path
import tomllib

import bpy


def export(folder, source, selectors, output):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    if source.suffix == ".blend":
        bpy.ops.wm.open_mainfile(filepath=str(source), use_scripts=False)
    elif source.suffix == ".fbx":
        bpy.ops.import_scene.fbx(filepath=str(source))
    elif source.suffix == ".glb":
        bpy.ops.import_scene.gltf(filepath=str(source))
    else:
        raise ValueError(f"unsupported export source {source}")

    scene = bpy.context.view_layer
    def matches(obj, selector):
        return fnmatchcase(obj.name, selector) or fnmatchcase(obj.data.name, selector)

    meshes = []
    for obj in scene.objects:
        obj.select_set(False)
        if obj.type == "MESH" and (
            not selectors or any(matches(obj, selector) for selector in selectors)
        ):
            obj.hide_set(False)
            obj.hide_viewport = False
            obj.select_set(True)
            meshes.append(obj)
    if not meshes or any(
        not any(matches(obj, selector) for obj in meshes) for selector in selectors
    ):
        raise ValueError(f"{folder.name}: missing selected meshes {selectors}")
    bpy.ops.wm.obj_export(
        filepath=str(output),
        export_selected_objects=True,
        export_materials=True,
        apply_modifiers=False,
        export_triangulated_mesh=True,
        forward_axis="NEGATIVE_Z",
        up_axis="Y",
        path_mode="RELATIVE",
    )
    # Recover embedded images without resizing or re-encoding them. Shared
    # images from different FBX files are written once.
    packed_root = folder.parent / "_sources" / "packed"
    packed_root.mkdir(parents=True, exist_ok=True)
    paths = {}
    for image in bpy.data.images:
        if image.packed_file is None:
            continue
        name = Path(image.filepath.replace("\\", "/")).name
        if not name:
            continue
        data = image.packed_file.data
        if data.startswith(b"\x89PNG\r\n\x1a\n"):
            suffix = ".png"
        elif data.startswith(b"\xff\xd8\xff"):
            suffix = ".jpg"
        else:
            continue
        key = f"{sha256(data).hexdigest()}{suffix}"
        target = packed_root / key
        if not target.exists():
            target.write_bytes(data)
        paths[name] = f"../_sources/packed/{key}"
    materials = output.with_suffix(".mtl")
    if materials.exists():
        lines = materials.read_text(encoding="utf-8").splitlines()
        for index, line in enumerate(lines):
            if line.startswith(("map_", "bump ")):
                name = line.replace("\\", "/").rsplit("/", 1)[-1]
                if name in paths:
                    lines[index] = f"{line.split()[0]} {paths[name]}"
        materials.write_text("\n".join(lines) + "\n", encoding="utf-8")


def main():
    props = Path(__file__).resolve().parents[1] / "assets" / "Props"
    failures = []
    for manifest in sorted(props.glob("*/model.toml")):
        folder = manifest.parent
        model = tomllib.loads(manifest.read_text(encoding="utf-8"))
        if "runtime_mesh" not in model:
            continue
        root = props / "_sources" / model["library"] if "library" in model else folder
        selectors = model.get("objects", [])
        if "object" in model:
            selectors = [model["object"]]
        # A tank family lists alternate designs. Its first design supplies the
        # shared geometry at the placement used by the town renderer.
        if folder.name.startswith("tank-"):
            selectors = selectors[:1]
        try:
            export(folder, root / model["mesh"], selectors, folder / model["runtime_mesh"])
        except (ValueError, RuntimeError) as error:
            failures.append(str(error))
    if failures:
        raise RuntimeError("\n".join(failures))


if __name__ == "__main__":
    main()
