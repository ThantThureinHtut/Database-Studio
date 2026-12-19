# Soften DataStudio’s dark theme without losing detail

Use neutral charcoal across the SQL editor, Explorer and results grid. Replace bright white labels with light gray and keep ordinary SQL a shade softer. Give the title bar a small step up in brightness so it stays distinct without a blue tint. The proposed plain SQL keeps **10.61:1 contrast** against the editor and **7.22:1** when selected ([W3C calculation](https://www.w3.org/WAI/WCAG22/Techniques/general/G18)). The main detail to check is where a selection ends, since readable text can still sit on a highlight that is hard to see.

## Equal red, green and blue values remove the tint

The previous background, `#191A1D`, contained slightly more blue than red or green. The proposed **`#181818`** sets all three channels to 24. That makes the color neutral in sRGB. Use `#242424` for the title bar and keep larger surfaces at `#181818` so opening results changes little of the screen’s overall brightness. Save color for details such as SQL keywords, Run, Stop and errors ([W3C color notation](https://www.w3.org/TR/css-color-4/#hex-notation)).

## Softer text still leaves room for small details

Use **4.5:1** as a minimum for ordinary text. This is a useful accessibility benchmark for native software. It does not predict how comfortable a screen will feel ([W3C text contrast](https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html), [guidance for software](https://www.w3.org/TR/wcag2ict-22/)). The figures below use solid sRGB colors and the [W3C formula](https://www.w3.org/WAI/WCAG22/Techniques/general/G18), rounded for display.

| Proposed text | On charcoal `#181818` | On selection `#363636` |
| --- | ---: | ---: |
| Main labels `#D1D1D1` | 11.63:1 | 7.91:1 |
| Plain SQL `#C8C8C8` | 10.61:1 | 7.22:1 |
| Secondary labels `#ABABAB` | 7.73:1 | 5.26:1 |

Secondary labels have the smallest margin on selected rows. Keep them fully opaque. DataStudio lets readers choose [SQL colors separately from the app theme](../docs/desktop-workbench.md#compact-explorer-and-interaction-states), so also check comments, numbers and strings against the active line, selected text and search highlights.

## A small edge can make focus easier to find

The selection fill contrasts with the editor by just **1.47:1**. Keep that soft fill, then test a narrow neutral mark at the selection boundaries. For example, `#909090` gives **3.79:1** against the fill and **5.56:1** against the editor. This uses W3C’s **3:1** target for meaningful control indicators as a design guide. W3C does not prescribe a specific SQL selection color ([non-text contrast](https://www.w3.org/WAI/WCAG22/Understanding/non-text-contrast.html)).

Keep keyboard focus separate. Show a steady outline on the control that receives keyboard input, and keep the caret visible in the editor. A user should be able to select one comma, move focus to Run and still see exactly what will run. Use an icon or message alongside an error color ([visible focus](https://www.w3.org/WAI/WCAG22/Understanding/focus-visible.html), [use of color](https://www.w3.org/WAI/WCAG22/Understanding/use-of-color.html)).

## Room light and text size can change the choice

In a study of 160 readers, people caught more mistakes with dark letters on white, especially in small print. They also reported more glare with the white background ([Piepenbrock and colleagues](https://www.psychologie.hhu.de/fileadmin/redaktion/Oeffentliche_Medien/Fakultaeten/Mathematisch-Naturwissenschaftliche_Fakultaet/Psychologie/AAP/Publikationen/in_press/Piepenbrock_Mayr_Buchner_inpress_.pdf)). Keep Light and System available. If quotes or decimal points blur together, try larger type. If a window reflects in the display, place it to the side and aim lamps away from the screen. Adjust monitor brightness for the room ([OSHA](https://www.osha.gov/etools/computer-workstations/workstation-environment), [Mayo Clinic](https://www.mayoclinic.org/diseases-conditions/eyestrain/diagnosis-treatment/drc-20372403)).

Removing a blue cast addresses a **personal preference**. A small tablet study found no statistically significant difference in reported fatigue between light and dark modes after an hour. Research also points to factors such as blinking, viewing distance and glare. Neither source establishes that a particular gray prevents eye strain during long SQL sessions ([tablet study](https://www.mdpi.com/1660-4601/22/4/609), [TFOS review](https://pubmed.ncbi.nlm.nih.gov/37062428/)).

## Conclusion

Compare both palettes on the same display with the same font, scale and brightness. Use sample queries with a missing comma and a grid with nearly identical decimals. Repeat in daylight and in a dim room. Record mistakes and time separately from comfort ratings. If the new theme feels softer but readers lose track of selected text, strengthen the selection edge first. That preserves the change readers liked.
