# Wrath Editor

A Unity-style scene editor for the [Wrath engine](https://github.com/maximnota/wrath-game-engine), drawn with the engine itself. You can make 3D and 2D games and write scripts in **Python**, **Luau** or **Rust**.

```bash
cargo run --release                       # the project screen: make a 2D or 3D project, or open one
cargo run --release -- path/to/project    # opens a project directly
cargo run --release -- --play path/to/project   # runs a game without the editor
```

## What's in it

- **Project screen:**
  - Make a new project from the 2D or 3D template, choosing its name and folder.
  - Open a recent project, or any project folder.
  - File → New / Open Project... comes back to this screen, and asks first if there are unsaved changes.
- **Settings** (toolbar button): project name, 2D or 3D for the whole project, the start scene, and the scene's background, lighting and rendering.
- **Hierarchy:** add, rename, duplicate and delete objects, and drag one row onto another to parent it. Right-click a row for more.
- **Viewport:**
  - An endless grid that fades into the distance.
  - Move, Rotate and Scale gizmos: keys 1–4 pick the tool; hold Cmd/Ctrl to snap.
  - Click to select. Clicking the same spot again cycles through what's under the mouse.
  - Click into the view, then WASD/arrows move the camera, Q/E go down/up and Shift goes faster.
  - Right-drag looks around; middle-drag pans; the wheel zooms. F frames the selection.
- **Inspector:** transform, mesh (primitives or .obj), colour, texture, shading, light, camera and script. With nothing selected, it shows the project and scene settings.
- **Project panel:** lists the files in the project. Double-click a scene or script to open it, or double-click a .png/.obj to give it to the selected object.
- **Console:** shows logs and script errors, with tracebacks.
- **Play / Pause / Step:** plays a copy of the scene, so nothing you do in play mode is kept.
- **Undo/redo** (Cmd/Ctrl+Z, Shift+Z), **save** (Cmd/Ctrl+S); scenes are JSON `.wscene` files.
- **File → Build Game:** writes a standalone app to `build/`; on macOS this is a `.app`.

## Scripts

Every script has `start` and `update` functions. Use **New .py / .luau / .rs** in the inspector to make one from a template.

| Language | How it runs |
| --- | --- |
| Luau | Built into the editor, so no setup is needed. |
| Python | Embedded through pyo3. Each object gets its own copy of the script's globals. A built game needs Python installed on the computer that runs it. |
| Rust | On Play, every `.rs` script is compiled with cargo into one small library (in `.wrath/rust_scripts`), which the editor then loads. A built game ships with the library already compiled. |

The API is the same in all three languages:
- Objects: position, rotation, scale, colour, active and name.
- Functions: `find`, `spawn`, `instantiate`, `destroy`, `overlaps`, `key_held`/`key_pressed`, the mouse functions, `time` and `log`.

## Developing

`.cargo/config.toml` patches the engine dependency to the local `../wrath-game-engine` checkout, because the editor needs engine features  that haven't been pushed yet. Delete that `[patch]` once they're on GitHub.

Engine features it needs: the UI overlay (`ui_*`), mouse/text input, `set_vsync`, and `Engine::grid`.

`WRATH_TEST=commands.txt` drives the editor from a script, which is handy for automated checks. See `test_step` in `src/main.rs` for the commands.
