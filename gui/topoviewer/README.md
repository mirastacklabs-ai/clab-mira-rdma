# TopoViewer node templates

`mira-node-templates.json` holds node templates for the Containerlab TopoViewer (the editor in the VS Code
extension, the desktop app and the web app): `mira-host`, `mira-switch`, VictoriaMetrics and Grafana.
They only help when you add nodes by hand. The topologies in `labs/` work without them.

Import (see [docs/gui/topoviewer.md](../../docs/gui/topoviewer.md)):

- **Any host (VS Code, desktop, web):** unlock the canvas, open the Palette, choose **Import templates** next to
  **Add**, and pick this file.
- **VS Code, by hand:** copy the objects in `templates` into the `containerlab.editor.customNodes` setting.

The file uses TopoViewer's own export format (`fileType: clab-node-templates`, `version: 2`).
