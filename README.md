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
- **Layout:** like Unity: Hierarchy on the left, Scene/Game view in the middle, Inspector down the right, and Project/Console along the bottom. Drag the gaps between panels to resize them (remembered in `~/.wrath/layout.json`).
- **Hierarchy:** the scene's name sits at the top. You can add, rename, duplicate and delete objects, drag one row onto another to parent it, and click the arrows to fold children away. Right-click a row for more.
- **Viewport:**
  - An endless grid that fades into the distance.
  - Move, Rotate and Scale gizmos: keys 1–4 pick the tool; hold Cmd/Ctrl to snap.
  - Click to select. Clicking the same spot again cycles through what's under the mouse.
  - Click into the view, then WASD/arrows move the camera, Q/E go down/up and Shift goes faster.
  - Right-drag looks around; middle-drag pans; the wheel zooms. F frames the selection.
- **Inspector:** transform, mesh (primitives or .obj), colour, texture, shading, light, camera and script.
- **Colours** are 0–255 (R, G, B, A) everywhere. Click the swatch for a picker with a hex box.
- **Project panel:**
  - A folder tree, breadcrumbs, search and thumbnails.
  - Double-click to open a file. Scripts open in VS Code.
  - Right-click for New Folder, Scene or Script, Rename (or F2), Duplicate, Move to Trash and Show in Finder.
  - Drag files into folders to move them. Renaming fixes up references in scenes.
  - Drag a script, .png or .obj onto an object in the hierarchy or the view to give it to that object.
- **Console:** shows logs and script errors, with tracebacks.
- **Play / Pause / Step:** plays a copy of the scene in the Game tab, so nothing you do in play mode is kept. Click the game to give it the keyboard.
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
- Colours are 0–255, or a hex code: `obj.color = "#ff8000"`, `wrath.rgb(255, 128, 0)` / `wrath.hex("#ff8000")`; in Rust, `Color::rgb(255, 128, 0)` / `Color::hex("#ff8000")`. In Luau, read a colour back as `c.r`, `c.g`, `c.b` and `c.a`.
- Functions: `find`, `spawn`, `instantiate`, `destroy`, `overlaps`, `key_held`/`key_pressed`, the mouse functions, `time` and `log`.

## Developing

`.cargo/config.toml` patches the engine dependency to the local `../wrath-game-engine` checkout, because the editor needs engine features  that haven't been pushed yet. Delete that `[patch]` once they're on GitHub.

Engine features it needs: the UI overlay (`ui_*`, including rounded and gradient rects), mouse/text input, `set_vsync`, `set_view_rect`, `Engine::grid` and the `color` module.

`WRATH_TEST=commands.txt` drives the editor from a script, which is handy for automated checks. See `test_step` in `src/main.rs` for the commands.
