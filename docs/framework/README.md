# Clashtui Architecture & Framework

[中文](README_ZH.md)

This directory documents Clashtui's internal architecture through **filetree module responsibilities** and **Excalidraw framework diagrams** (open `.excalidraw` files with the VS Code Excalidraw extension or [excalidraw.com](https://excalidraw.com)).

## Index

- **[filetree_en.md](filetree_en.md)** — Unidirectional module dependency rules, full `src/` file responsibilities, and repository directories

### Excalidraw Framework Diagrams

1. **[overview.excalidraw](overview.excalidraw)** — Global layering, startup mode dispatch, and TUI core skeleton
2. **[action.excalidraw](action.excalidraw)** — TUI key-priority routing, cross-thread `UiBus` callbacks, and event-driven on-demand redraws
3. **[event.excalidraw](event.excalidraw)** — TUI page lifecycle, fixed-delay `Tick`, and `UiBus` event loop
4. **[script.excalidraw](script.excalidraw)** — Three-tier command and external script execution (TUI / CLI / `scripts` / `command`)
5. **[terminal.excalidraw](terminal.excalidraw)** — Interactive terminal handover and TUI restoration sequence (including Enter-free return on `ExecMode::Auto` success)
