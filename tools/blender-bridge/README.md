# tools/blender-bridge (GPL-3.0-or-later)

Blender job scripts for `agf blender` (docs/12 §9, ADR-032). Everything in this directory is
licensed GPL-3.0-or-later (`LICENSE`), because the scripts import `bpy`. The engine crates never
import or link these files: `agf blender` copies a job script next to its inputs and starts
Blender as a separate process (`blender -b --factory-startup --python job.py -- --spec in/job.json --out out/`).

- `jobs/<job>.py`: one script per job type. Today: `reference-render`.
- `specs/`: job specs (`agf-blender-job/0.1`).
- `hosts/`: host files for `agf blender --host` (local Blender, or Blender on another machine over ssh).
