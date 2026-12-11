---
name: ui
description: Build and verify DataStudio's native GPUI layouts, controls, themes, and toast notifications. Use for workbench design, color, motion, keyboard focus, and pointer interaction.
---

# DataStudio desktop UI

Use the system UI font for interface text. Reserve bundled JetBrains Mono for query contents, database table text, schema identifiers and SQL, and relationship table text. Keep Lucide icons and the shared appearance tokens. Read the relevant contract in [connection editor](../../docs/connection-editor.md) or [desktop workbench](../../docs/desktop-workbench.md).

- Keep one window header. Put the global controls in the native title-bar area, leave the window title text hidden, and keep the database panel button icon-only with a name and tooltip.
- Give a selection fill to the actual draft engine, section, or workbench tab. In the tree, keep pointer hover neutral and show separate cues for selection and keyboard focus. Treat Show Explorer, other show/hide commands, and disclosures as actions. Expose their open state to assistive technology and leave their resting surface neutral.
- Keep tree glyphs in aligned icon slots and indent children consistently. Use a colored icon for each object role. Use database marks from approved sources and keep their attribution in the app bundle.
- Double-click an Explorer folder to toggle it and an openable leaf to show its tab. Open actions from right-click, the three-dot button, or Shift–F10. Use the same native menu row height, label style, and icon size for commands and submenus.
- Keep workbench tabs compact with a thin active outline. Use the same edge for keyboard focus. Show the connection name beside the query filename and keep the close control separate from the tab label.
- Start focus on an unpainted content container. Do the same after pointer-driven pane changes and when resizing hides the focused pane. Reserve focus outlines for keyboard navigation. After a keyboard action that removes a control, move focus to the next useful target. Verify the remaining shortcuts, and check that hover clears when the pointer leaves.
- Use the shared delayed tooltip for important commands that need a name or explanation. Leave visible labels and familiar icons such as Copy and Close without tips. Keep accessible names on every icon-only command. Test a quick pass over several controls, a sustained hover, and leaving a visible tooltip for another control. Each new hint must wait for its own hover.
- Show every in-app toast through the shared window toast layer. Anchor cards at the top right and keep each visible card in place when another appears or closes. Animate opacity only on entry and exit. Honor the system Reduce Motion setting. Use a severity label and icon, readable message text, and a visible, named dismiss button. Check automatic and manual dismissal and simultaneous toasts.
- Use saturated accents from the shared palette in both appearances. Use vivid red for error text, error icons, destructive controls, and active Stop. Use bright blue for interactions and information, purple for semantic accents, green for success and Run, and amber for warnings. Use pure white for main text in Dark and for text on solid accent buttons. Keep Dark surfaces charcoal and use dark text on white Light surfaces. Match the text and control contrast checks in the theme tests.
- Give the connection form a common inset for profile fields, section tabs, content, and footer. Align labels to their controls. Keep the engine selector available when the rail is hidden. Put the test outcome on one line when space allows and keep the action buttons in the same place when the message changes.
- Let the grid header meet the toolbar divider. Put any keyboard focus outline inside the viewport without changing its bounds. A selected cell supplies its own focus cue. Keep the cell bounds, font size, and content inset the same when its inline editor opens.
- Keep the sidebar and workspace edges rounded with compact outer padding and a narrow seam. Use the resize cursor to indicate the sidebar drag target. Clamp the sidebar to a usable range, truncate long tree names, and keep Reset width as the menu action. Resizing should follow the pointer without moving focus.
- Check the first frame before any input. Then exercise pointer hover, click, Tab, and shortcuts in the running GPUI build. Check full screen and the restored window for title-bar changes, plus the reported routes at normal and narrow sizes. Verify actual focus and underlying state, and inspect screenshots in both appearances.

Apply the project's fixture and database policy rules to all UI paths.
