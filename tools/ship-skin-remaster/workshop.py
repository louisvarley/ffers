from __future__ import annotations

import hashlib
import json
import os
import queue
import shutil
import tempfile
import threading
import tkinter as tk
import webbrowser
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path
from tkinter import filedialog, messagebox, simpledialog, ttk

from PIL import Image, ImageTk

import pipeline as art

# Git-ignored (the whole .cache folder is). Stored in plain text, so keep the folder private.
KEY_PATH = art.WORKSHOP / "openai-api-key.txt"


class Workshop(tk.Tk):
    def __init__(self):
        super().__init__()
        self.title("FFERS Ship Skin Workshop")
        self.geometry("1220x840")
        self.minsize(940, 700)
        self.root_path = art.DEFAULT_ASSETS
        self.ship = None
        self.busy = False
        self.events = queue.Queue()
        self.api_key = self.load_api_key()
        self.path_label = tk.StringVar()
        self.status = tk.StringVar()
        self.slot = tk.StringVar()
        self.name = tk.StringVar()
        self.count = tk.StringVar()
        self.flags = {role: tk.BooleanVar() for role in art.ROLES}
        self.gpu_enabled = tk.BooleanVar()
        self.comfy = tk.StringVar(value="http://localhost:7821")
        self.weight = tk.StringVar(value="RealESRGAN_x4plus.pth")
        self.parallel = tk.StringVar(value="3")

        header = ttk.Frame(self, padding=12)
        header.pack(fill="x")
        ttk.Button(header, text="Choose FFED3D folder", command=self.choose).pack(side="left")
        ttk.Label(header, textvariable=self.path_label, padding=(12, 0)).pack(side="left")
        ttk.Button(header, text="Rescan", command=self.refresh).pack(side="right")

        table = ttk.Frame(self, padding=(12, 0))
        table.pack(fill="both", expand=True)
        columns = ("id", "name", "source", "skins", "count", *art.ROLES, "generated", "ready")
        self.rows = ttk.Treeview(table, columns=columns, show="headings", height=11)
        scroll = ttk.Scrollbar(table, command=self.rows.yview)
        self.rows.configure(yscrollcommand=scroll.set)
        self.rows.pack(side="left", fill="both", expand=True)
        scroll.pack(side="right", fill="y")
        labels = ("ID", "Ship", "Source size", "Root skins", "Civilian", "Police", "Imperial",
                  "Federal", "Pirate", "Generated", "Approved")
        for key, label in zip(columns, labels):
            self.rows.heading(key, text=label)
            self.rows.column(key, width=78 if key != "name" else 170, anchor="center",
                             stretch=key in ("name", "source"))
        self.rows.bind("<<TreeviewSelect>>", self.select)
        self.rows.bind("<Double-1>", self.toggle_cell)

        editor = ttk.Frame(self, padding=12)
        editor.pack(fill="x")
        ttk.Label(editor, text="Ship name").pack(side="left")
        name = ttk.Entry(editor, textvariable=self.name, width=24)
        name.pack(side="left", padx=5)
        name.bind("<Return>", lambda event: self.save_plan())
        ttk.Label(editor, text="Civilian skins").pack(side="left")
        count = ttk.Spinbox(editor, from_=1, to=252, textvariable=self.count, width=5,
                            command=self.save_plan)
        count.pack(side="left", padx=5)
        count.bind("<Return>", lambda event: self.save_plan())
        for role, variable in self.flags.items():
            ttk.Checkbutton(editor, text=role.title(), variable=variable,
                            command=self.save_plan).pack(side="left", padx=4)
        ttk.Button(editor, text="Save row", command=self.save_plan).pack(side="left", padx=6)

        work = ttk.LabelFrame(self, text="OpenAI generation and atlas review", padding=10)
        work.pack(fill="x", padx=12)
        actions = ttk.Frame(work)
        actions.pack(fill="x")
        self.variants = ttk.Combobox(actions, textvariable=self.slot, state="readonly", width=16)
        self.variants.pack(side="left", padx=(0, 8))
        self.variants.bind("<<ComboboxSelected>>", lambda event: self.preview())
        for title, action in (
            ("Generate selected livery", self.generate_selected),
            ("Set API key", self.set_api_key),
        ):
            ttk.Button(actions, text=title, command=action).pack(side="left", padx=3)
        manual = ttk.Frame(work)
        manual.pack(fill="x", pady=(5, 0))
        for title, action in (
            ("Prepare prompt + atlas", self.prepare), ("Open ChatGPT", self.open_chatgpt),
            ("Import image", self.import_image), ("Approve atlas", self.approve),
            ("View full-size files", self.show_files),
        ):
            ttk.Button(manual, text=title, command=action).pack(side="left", padx=3)
        previews = ttk.Frame(work)
        previews.pack(fill="x", pady=(8, 0))
        self.source_preview = ttk.Label(previews, text="Original", compound="top", anchor="center")
        self.result_preview = ttk.Label(previews, text="Imported atlas", compound="top", anchor="center")
        self.source_preview.pack(side="left", fill="x", expand=True)
        self.result_preview.pack(side="left", fill="x", expand=True)

        export = ttk.Frame(self, padding=12)
        export.pack(fill="x")
        ttk.Checkbutton(export, text="Use local GPU for 4K", variable=self.gpu_enabled).pack(side="left")
        ttk.Entry(export, textvariable=self.comfy, width=23).pack(side="left", padx=5)
        ttk.Entry(export, textvariable=self.weight, width=25).pack(side="left", padx=5)
        ttk.Label(export, text="Parallel jobs").pack(side="left", padx=(12, 0))
        ttk.Spinbox(export, from_=1, to=6, textvariable=self.parallel, width=4).pack(side="left", padx=5)
        self.apply_button = ttk.Button(export, text="Approve and install", command=self.approve_install)
        self.apply_button.pack(side="right")
        self.run_button = ttk.Button(export, text="Run selected ships", command=self.run_missing)
        self.run_button.pack(side="right", padx=5)
        ttk.Label(self, textvariable=self.status, padding=(12, 0, 12, 10), wraplength=1100).pack(fill="x")
        self.protocol("WM_DELETE_WINDOW", self.close)
        self.load()
        self.after(100, self.receive)

    def load(self):
        self.work = art.WORKSHOP / art.folder_key(self.root_path)
        self.state_path = self.work / "workshop.json"
        self.state = json.loads(self.state_path.read_text(encoding="utf-8")) if self.state_path.exists() else {}
        self.plans = self.state.setdefault("ships", {})
        self.approved = self.state.setdefault("approved", {})
        self.regen = self.state.setdefault("regen", {})
        settings = self.state.get("gpu", {})
        self.gpu_enabled.set(settings.get("enabled", False))
        self.comfy.set(settings.get("url", "http://localhost:7821"))
        self.weight.set(settings.get("weight", "RealESRGAN_x4plus.pth"))
        self.path_label.set(str(self.root_path))
        self.ship = None
        self.refresh()

    def choose(self):
        if self.busy:
            return
        path = filedialog.askdirectory(initialdir=self.root_path)
        if path:
            self.root_path = Path(path)
            self.load()

    def plan(self, ship):
        return self.plans.setdefault(str(ship), art.defaults(ship))

    def imported(self, ship, slot):
        return self.work / "imports" / str(ship) / f"{slot}.png"

    def approval_key(self, ship, slot):
        return f"{ship}/{slot}"

    def is_approved(self, ship, slot):
        return self.approval_key(ship, slot) in self.approved and self.imported(ship, slot).is_file()

    def refresh(self):
        selected = self.rows.selection()
        position = self.rows.yview()[0]
        self.rows.delete(*self.rows.get_children())
        textured = 0
        for ship in art.IDS:
            folder = self.root_path / str(ship)
            plan = self.plan(ship)
            variants = art.slots(plan)
            size = "Missing"
            on_disk = 0
            if folder.is_dir():
                on_disk = sum(p.parent == folder and p.suffix.lower() == ".png"
                              for p in art.legacy_paths(folder))
                try:
                    original = art.original_for(self.root_path, ship)
                    if original:
                        with Image.open(original) as image:
                            size = f"{image.width} × {image.height}"
                        textured += 1
                except (OSError, ValueError):
                    size = "Unreadable"
            approved = sum(self.is_approved(ship, slot) for slot in variants)
            generated = sum(self.imported(ship, slot).is_file() for slot in variants)
            tick = "\u2713" if generated == len(variants) else f"{generated}/{len(variants)}"
            values = (ship, plan["name"], size, on_disk, plan["count"],
                      *("Yes" if plan[role] else "" for role in art.ROLES),
                      tick, f"{approved}/{len(variants)}")
            self.rows.insert("", "end", iid=str(ship), values=values)
        if selected and all(self.rows.exists(iid) for iid in selected):
            self.rows.selection_set(selected)
        self.rows.yview_moveto(position)
        self.status.set(f"{textured} of {len(art.IDS)} requested ships have a readable source atlas. "
                        "Select multiple ships with Ctrl or Shift to apply them together.")

    def select(self, _event=None):
        selected = self.rows.selection()
        if not selected:
            self.ship = None
            return
        focus = self.rows.focus()
        self.ship = int(focus if focus in selected else selected[0])
        plan = self.plan(self.ship)
        self.name.set(plan["name"])
        self.count.set(plan["count"])
        for role, variable in self.flags.items():
            variable.set(plan[role])
        variants = art.slots(plan)
        self.variants.configure(values=variants)
        if self.slot.get() not in variants:
            self.slot.set(variants[0])
        self.preview()

    def persist(self):
        self.state["gpu"] = {
            "enabled": self.gpu_enabled.get(), "url": self.comfy.get(), "weight": self.weight.get(),
        }
        art.save_json(self.state_path, self.state)

    def save_plan(self):
        if self.ship is None or self.busy:
            return
        try:
            count = int(self.count.get())
            if not 1 <= count <= 252:
                raise ValueError
        except ValueError:
            messagebox.showerror("Civilian skins", "Enter a number from 1 to 252.")
            return
        self.plan(self.ship).update(
            name=self.name.get().strip() or str(self.ship), count=count,
            **{role: variable.get() for role, variable in self.flags.items()},
        )
        self.persist()
        self.refresh()
        self.select()

    def toggle_cell(self, event):
        role_columns = dict(zip(("#6", "#7", "#8", "#9"), art.ROLES))
        role = role_columns.get(self.rows.identify_column(event.x))
        row = self.rows.identify_row(event.y)
        if role and row and not self.busy:
            self.rows.selection_set(row)
            self.rows.focus(row)
            self.select()
            self.flags[role].set(not self.flags[role].get())
            self.save_plan()

    def current(self):
        if self.ship is None or self.busy:
            raise ValueError("Select a ship when the workshop is idle.")
        original = art.original_for(self.root_path, self.ship)
        if not original:
            raise ValueError("This ship has no base texture.")
        return self.ship, self.slot.get(), original

    def prepare(self):
        try:
            ship, slot, original = self.current()
            folder = self.work / "handoff" / str(ship) / slot
            folder.mkdir(parents=True, exist_ok=True)
            atlas = folder / "original.png"
            shutil.copyfile(original, atlas)
            prompt = art.prompt_for(ship, self.plan(ship)["name"], slot)
            (folder / "prompt.txt").write_text(prompt, encoding="utf-8")
            self.clipboard_clear()
            self.clipboard_append(prompt)
            self.status.set(f"Prompt copied. Upload this atlas to ChatGPT and paste the prompt. {atlas}")
            self.reveal(folder)
        except (OSError, ValueError) as error:
            messagebox.showerror("Prepare handoff", str(error))

    def generate_missing(self):
        self.start_generation(missing_only=True)

    def generate_selected(self):
        self.start_generation(missing_only=False)

    def set_api_key(self):
        if self.busy:
            return
        value = simpledialog.askstring(
            "OpenAI API key", "Enter an OpenAI API key with image access. "
            "It is saved in a git-ignored file under .cache so you don't need to re-enter it. "
            "Clear the box and press OK to forget it.", show="*", parent=self,
        )
        if value is not None:
            self.api_key = value.strip()
            self.save_api_key()

    def save_api_key(self):
        try:
            if self.api_key:
                KEY_PATH.parent.mkdir(parents=True, exist_ok=True)
                KEY_PATH.write_text(self.api_key + "\n", encoding="utf-8")
            elif KEY_PATH.exists():
                KEY_PATH.unlink()
        except OSError as error:
            messagebox.showerror("OpenAI API key", f"The key could not be saved: {error}")

    @staticmethod
    def load_api_key():
        if os.environ.get("OPENAI_API_KEY", "").strip():
            return os.environ["OPENAI_API_KEY"].strip()
        try:
            return KEY_PATH.read_text(encoding="utf-8").strip()
        except OSError:
            return ""

    def parallel_jobs(self):
        try:
            return max(1, min(6, int(self.parallel.get())))
        except ValueError:
            return 1

    def start_generation(self, *, missing_only):
        if self.busy:
            return
        try:
            selected = [int(row) for row in self.rows.selection()]
            if not selected or (not missing_only and len(selected) != 1):
                raise ValueError("Select one ship for Generate selected livery, or one or more "
                                 "ships for Generate missing liveries.")
            tasks = []
            for ship in selected:
                original = art.original_for(self.root_path, ship)
                if not original:
                    raise ValueError(f"Ship {ship} has no base texture.")
                plan = self.plan(ship)
                if missing_only:
                    slots = [name for name in art.slots(plan) if not self.imported(ship, name).exists()]
                    attempts = {slot: 0 for slot in slots}
                else:
                    slots = [self.slot.get()]
                    attempts = {slot: self.next_attempt(ship, slot) for slot in slots}
                tasks.extend((ship, plan["name"], original, slot, attempts[slot]) for slot in slots)
            if not tasks:
                self.status.set("All planned liveries have images. Review and approve them, "
                                "or use Generate selected livery to replace one.")
                return
            if not self.api_key:
                self.set_api_key()
            if not self.api_key:
                return
            replace = not missing_only and self.imported(selected[0], self.slot.get()).exists()
            message = (f"Send {len(tasks)} image edit request(s) for {len(set(t[0] for t in tasks))} "
                       f"ship(s) to OpenAI, {self.parallel_jobs()} at a time? "
                       "API usage is billed separately from ChatGPT.")
            if replace:
                message += "\n\nA successful result replaces the selected livery and clears its approval."
            if not messagebox.askyesno("Generate with OpenAI", message, parent=self):
                return
        except (OSError, ValueError) as error:
            messagebox.showerror("Generate with OpenAI", str(error))
            return
        self.set_busy(True)
        self.status.set(f"Sending {len(tasks)} OpenAI request(s).")
        threading.Thread(target=self.generate_batch,
                         args=(tasks, self.api_key, self.parallel_jobs()),
                         daemon=True).start()

    def generate_batch(self, tasks, api_key, workers):
        failures = []
        with ThreadPoolExecutor(max_workers=workers) as pool:
            futures = [pool.submit(self.generate_one, *task, api_key) for task in tasks]
            for future in as_completed(futures):
                failure = future.result()
                if failure:
                    failures.append(failure)
        succeeded = len(tasks) - len(failures)
        if failures:
            self.events.put(("generation_error", f"{succeeded} of {len(tasks)} generated. "
                             "Failed:\n" + "\n".join(failures)))
        else:
            self.events.put(("done", f"{len(tasks)} generated liveries ready for review. "
                                     "Approve each atlas, then run or review the ships."))

    def next_attempt(self, ship, slot):
        # Counts regenerations per skin, so each one asks for a different paint arrangement.
        key = self.approval_key(ship, slot)
        self.regen[key] = self.regen.get(key, 0) + 1
        self.persist()
        return self.regen[key]

    def generate_one(self, ship, name, original, slot, attempt, api_key):
        self.events.put(("progress", f"Ship {ship} · generating {slot} with OpenAI"))
        try:
            prompt = art.prompt_for(ship, name, slot, attempt)
            image = art.generate_livery(original, prompt, api_key)
            destination = self.imported(ship, slot)
            destination.parent.mkdir(parents=True, exist_ok=True)
            temporary = destination.with_suffix(".tmp")
            image.save(temporary, format="PNG")
            temporary.replace(destination)
        except Exception as error:
            return f"Ship {ship}, {slot}: {error}"
        self.events.put(("generated", (ship, slot)))
        return None

    @staticmethod
    def open_chatgpt():
        webbrowser.open("https://chatgpt.com/")

    @staticmethod
    def reveal(path):
        import os
        import sys

        if sys.platform == "win32":
            os.startfile(path)
        else:
            webbrowser.open(path.resolve().as_uri())

    def import_image(self):
        try:
            ship, slot, original = self.current()
            path = filedialog.askopenfilename(filetypes=[("Images", "*.png *.jpg *.jpeg *.webp")])
            if not path:
                return
            image = art.open_image(path)
            art.check_aspect(art.open_image(original), image)
            destination = self.imported(ship, slot)
            destination.parent.mkdir(parents=True, exist_ok=True)
            image.save(destination)
            self.approved.pop(self.approval_key(ship, slot), None)
            self.persist()
            self.refresh()
            self.preview()
            self.status.set("Compare the original and imported atlases before approving. "
                            "Open the full-size files to check lettering and small UV features.")
        except (OSError, ValueError) as error:
            messagebox.showerror("Import atlas", str(error))

    def preview(self):
        if self.ship is None:
            return
        try:
            original = art.original_for(self.root_path, self.ship)
            imported = self.imported(self.ship, self.slot.get())
            self.set_preview(self.source_preview, original, "Original")
            label = "Approved atlas" if self.is_approved(self.ship, self.slot.get()) else "Imported atlas"
            self.set_preview(self.result_preview, imported, label)
        except (OSError, ValueError) as error:
            self.status.set(str(error))

    @staticmethod
    def set_preview(widget, path, title):
        photo = None
        if path and path.is_file():
            image = art.open_image(path)
            image.thumbnail((420, 240))
            photo = ImageTk.PhotoImage(image)
        widget.photo = photo
        widget.configure(image=photo or "", text=f"{title} · {path.name}" if photo else title)

    def show_files(self):
        try:
            ship, slot, original = self.current()
            self.reveal(original)
            imported = self.imported(ship, slot)
            if imported.is_file():
                self.reveal(imported)
        except (OSError, ValueError) as error:
            messagebox.showerror("Open atlas", str(error))

    def approve(self):
        try:
            ship, slot, _ = self.current()
            path = self.imported(ship, slot)
            if not path.is_file():
                raise ValueError("Import an atlas first.")
            exceptions = []
            if ship == 14:
                exceptions.append("SOS on the escape pod")
            if slot == "skinpolice":
                exceptions.append("Police on the hull")
            lettering = "The only visible lettering is " + " and ".join(exceptions) + "." if exceptions else (
                "The atlas is free of lettering, numerals, and invented glyphs."
            )
            if not messagebox.askyesno("Approve atlas", "Confirm the UV islands and existing features "
                                       "line up with the original and the paint scheme is distinct "
                                       "from other variants.\n\n" + lettering):
                return
            self.approved[self.approval_key(ship, slot)] = hashlib.sha256(path.read_bytes()).hexdigest()
            self.persist()
            self.refresh()
            self.preview()
        except (OSError, ValueError) as error:
            messagebox.showerror("Approve atlas", str(error))

    def approved_imports(self, ship):
        imports = {}
        fingerprints = set()
        pending = []
        for slot in art.slots(self.plan(ship)):
            path = self.imported(ship, slot)
            fingerprint = self.approved.get(self.approval_key(ship, slot))
            if not fingerprint or not path.is_file() or hashlib.sha256(path.read_bytes()).hexdigest() != fingerprint:
                pending.append(f"{ship}: {slot}")
            elif fingerprint in fingerprints:
                pending.append(f"{ship}: {slot} duplicates another approved atlas")
            else:
                fingerprints.add(fingerprint)
                imports[slot] = path
        return imports, pending

    def set_busy(self, busy):
        self.busy = busy
        state = ["disabled"] if busy else ["!disabled"]
        self.apply_button.state(state)
        self.run_button.state(state)

    def run_missing(self):
        self.start_generation(missing_only=True)

    def approve_install(self):
        if self.busy:
            return
        before = dict(self.approved)
        try:
            selected = [int(row) for row in self.rows.selection()]
            if not selected:
                raise ValueError("Select one or more ships in the table.")
            missing = []
            for ship in selected:
                if not art.original_for(self.root_path, ship):
                    raise ValueError(f"Ship {ship} has no source atlas.")
                for slot in art.slots(self.plan(ship)):
                    if not self.imported(ship, slot).is_file():
                        missing.append(f"{ship}: {slot}")
            if missing:
                raise ValueError("Generate or import these liveries first:\n" + "\n".join(missing[:20]))
            for ship in selected:
                for slot in art.slots(self.plan(ship)):
                    digest = hashlib.sha256(self.imported(ship, slot).read_bytes()).hexdigest()
                    self.approved[self.approval_key(ship, slot)] = digest
            jobs = {}
            pending = []
            for ship in selected:
                imports, blocked = self.approved_imports(ship)
                jobs[ship] = imports
                pending.extend(blocked)
            if pending:
                raise ValueError("Resolve these before installing:\n" + "\n".join(pending[:20]))
            count = sum(len(imports) for imports in jobs.values())
            names = ", ".join(str(ship) for ship in selected)
            if not messagebox.askyesno(
                "Approve and install",
                f"Approve {count} liveries for ships {names} and install them into\n{self.root_path}?\n"
                "Existing files are backed up first.",
            ):
                self.approved.clear()
                self.approved.update(before)
                return
            self.persist()
            self.refresh()
        except (OSError, ValueError) as error:
            self.approved.clear()
            self.approved.update(before)
            messagebox.showerror("Approve and install", str(error))
            return
        self.set_busy(True)
        self.status.set(f"Installing ships {names}.")
        args = (self.root_path, jobs, self.comfy.get() if self.gpu_enabled.get() else "",
                self.weight.get(), self.parallel_jobs())
        threading.Thread(target=self.run_jobs, args=args, daemon=True).start()

    def export_one(self, root, ship, imports, gpu, weight):
        try:
            backup = art.apply_ship(root, ship, imports, gpu, weight,
                                    lambda text: self.events.put(("progress", text)))
        except Exception as error:
            return ship, None, f"Ship {ship}: {error}"
        return ship, backup, None

    def run_jobs(self, root, jobs, gpu, weight, workers):
        finished = []
        backups = []
        failures = []
        # Each ship has its own folder, stage and backup, so ships can run side by side.
        with ThreadPoolExecutor(max_workers=workers) as pool:
            futures = [pool.submit(self.export_one, root, ship, imports, gpu, weight)
                       for ship, imports in jobs.items()]
            for future in as_completed(futures):
                ship, backup, failure = future.result()
                if failure:
                    failures.append(failure)
                else:
                    finished.append(ship)
                    backups.append(backup)
        finished.sort()
        if failures:
            self.events.put(("error", f"{len(failures)} of {len(jobs)} ship(s) failed:\n"
                             + "\n".join(failures)
                             + f"\nApplied ships: {', '.join(map(str, finished)) or 'none'}"))
            return
        location = backups[0].parent.parent if backups else root
        self.events.put(("done", f"Applied ships {', '.join(map(str, finished))}. "
                                  f"Backups are under {location}"))

    def receive(self):
        while not self.events.empty():
            kind, text = self.events.get_nowait()
            if kind == "generated":
                ship, slot = text
                self.approved.pop(self.approval_key(ship, slot), None)
                self.persist()
                if self.ship == ship:
                    self.slot.set(slot)
                    self.preview()
                continue
            if kind != "progress":
                self.set_busy(False)
                self.refresh()
                if kind in ("error", "generation_error"):
                    title = "Generation problems" if kind == "generation_error" else "Export stopped"
                    messagebox.showerror(title, text)
            self.status.set(text)
        self.after(100, self.receive)

    def close(self):
        if self.busy:
            messagebox.showinfo("Export running", "Wait for the current export to finish before closing.")
            return
        self.persist()
        self.destroy()


if __name__ == "__main__":
    Workshop().mainloop()
