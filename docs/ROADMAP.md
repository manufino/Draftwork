# Draftwork — Development plan

Goal: a lightweight **2D** CAD written in Rust, with an interface, commands, aliases
and workflow as close as possible to AutoCAD, reading and writing **DXF** natively,
reading and writing **DWG** natively.

Legend: ✅ done · 🚧 partial · ⏳ planned

---

## Foundations ✅
Multi-crate Cargo workspace, local git repository, automated tests (more than 200),
documentation in `docs/`. The project is entirely in English; the user interface is
localized through `draftwork-i18n` (13 languages).

## Geometry (`draftwork-geom`) ✅
Vectors, transforms, arcs/bulges, curves, intersections, NURBS, triangulation with holes.

## Document model (`draftwork-core`) ✅
- Entities: LINE, CIRCLE, ARC, ELLIPSE, LWPOLYLINE/POLYLINE, POINT, TEXT, MTEXT, SPLINE,
  INSERT+ATTRIB, HATCH, SOLID, DIMENSION, XLINE/RAY, VIEWPORT.
- Layers, linetypes, lineweights, text styles, **dimension styles**, blocks, **layouts**.
- Transaction-based Undo/Redo, OSNAP, GUI-independent display list.
- Grid **spatial index** for fast queries, picking and snapping.
- **Text fonts**: SHX shape fonts (read from the AutoCAD installation, Fonts and
  Support folders, or from
  `%APPDATA%\Draftwork\fonts`) drawn as strokes on screen, PDF and printers, with
  extents (selection, zoom and plot extents) measured on their glyphs; TrueType
  fonts of the text styles on screen and on printers (PDF uses Helvetica).

## DXF (`draftwork-dxf`) ✅
- Reading ASCII/binary R12→R2018, code pages, mirrored OCS, complete HATCH,
  DIMSTYLE, LAYOUT/VIEWPORT/paper space, **MULTILEADER** (as a block), **WIPEOUT** (mask).
- R2000 writing validated with AutoCAD 2022 (dimensions and paper space included).
- Every layout is written (LAYOUT objects with sheet size, one paper space block each),
  validated with AutoCAD AUDIT.
- Leaders (MLEADER command) read and written as LEADER + MTEXT; MULTILEADER objects of
  newer files are imported as blocks.
- **Raster images (IMAGE)**: read and written with their IMAGEDEF objects (AutoCAD
  AUDIT finds no errors); the file is found as AutoCAD does (stored path, relative
  to the drawing, or by name in the drawing folder). Drawn on screen below the
  geometry (decoded in a background thread), in PDF and on printers, with clipping
  boundary and fade.

## DWG (`draftwork-dwg`) 🚧
- ✅ Native reader for AutoCAD 2004, 2007, 2010, 2013 and 2018 files (AC1018–AC1032),
  written from the Open Design Alliance specification: file containers (R2004 and
  R2007 with Reed-Solomon pages), both LZ77 variants, object map, classes, string
  streams and the objects of 2D drawings (lines, arcs, circles, polylines, splines,
  ellipses, texts, MTEXT, inserts with attributes, dimensions, hatches, leaders,
  viewports, layers, linetypes, text styles, blocks and layouts).
- ✅ Validated against AutoCAD's own DXF export of the same files: same entities and
  coordinates.
- ✅ Native reader for AutoCAD 2000 files (AC1015, section locators without a container).
- ✅ Native writer of AutoCAD 2000 files (AC1015), no external tools: header
  variables, classes, tables, blocks, layouts with their viewports, dictionaries and
  all the entities Draftwork creates. Validated with AutoCAD 2022 on the test drawings:
  every file opens, AUDIT finds no errors, and AutoCAD's DXF export has the same
  entities, coordinates, layers, styles and layouts.
- ✅ Native writer of AutoCAD 2004 files (AC1018): the compressed paged container
  (LZ77, masked pages, section and page maps) and the R2004 object encoding (true
  colours, owned object lists, class versions). Validated with AutoCAD 2022 on the
  test drawings like the 2000 writer, images and wipeouts included.
- ✅ Native writer of AutoCAD 2010, 2013 and 2018 files (AC1024, AC1027, AC1032) in
  the same container: object types as OT, handle stream size, texts in UTF-16 in a
  string stream (objects, header variables and classes), the 2007+ header variables
  and the new fields of the objects (lighting of viewports, MTEXT context data of
  2018, leaders without box size, layer materials...). Validated with AutoCAD 2022
  on the test drawings in every version: every file opens with no AUDIT errors.
- ✅ AutoCAD 2007 files through ODA File Converter, LibreDWG or AutoCAD Core Console,
  when installed (otherwise saved as AutoCAD 2004).
- ✅ Header variables (current layer, text and dimension style, linetype, LTSCALE,
  text size, fillet radius, point style, insertion units) and dimension style values.
- ✅ MULTILEADER (leaders, arrowheads, landing and text, drawn as an anonymous block)
  and ACAD_TABLE in the native reader, from AutoCAD 2000 to 2018 files.
- ✅ AutoCAD tables (DWG and DXF) become editable Draftwork tables when edited, rebuilt from
  their "*T" block: rows and columns from the grid lines, cells from the texts,
  merged title row, rotation and scale. Other merged cells and cell styles
  (colours, backgrounds, alignments) are not kept.
- ✅ Extended data (XDATA) read and written: dimension overrides (DSTYLE), annotative
  data and the Draftwork table data, so Draftwork tables stay editable through a DWG.
- 🚧 No silent loss: the objects of an opened file that Draftwork does not read or
  keep (e.g. 3D solids, groups of paper space objects, associations it cannot keep)
  are remembered, saving over that file asks first (Save As is proposed) and the
  command line lists what was not written. Objects that are converted are not
  reported yet (see point 0 of the next steps).
- ✅ MLINE (with its MLINESTYLE: lines, colours, linetypes, ends, joints, fill)
  and TOLERANCE (feature control frames with the GDT symbols of gdt.shx, sized
  by the dimension style as AutoCAD does) read, drawn and written in DXF and DWG
  2000 to 2018; files written are accepted by AutoCAD AUDIT.
- ✅ IMAGE (with its IMAGEDEF) and WIPEOUT in the native reader (2000 to 2018) and
  writer; the image handles follow the common entity handles, as in the ODA
  specification (wipeouts written before kept their layer only by chance).
- ✅ Preview image in written DWG files (the model space drawn on black: BMP up to
  2010, PNG from 2013), shown by AutoCAD and Windows Explorer.
- ⏳ Native writer of AutoCAD 2007 files (container of its own).

## Localization (`draftwork-i18n`) ✅
English source strings, translation tables for Italian, German, Spanish, French, Portuguese,
Polish, Russian, Chinese (simplified), Japanese, Korean, Turkish and Hindi; language from the
system or chosen in Options. Commands and options are accepted in English and Italian in every
language. The system fonts for Chinese, Japanese, Korean and Devanagari are loaded when found.
Right-to-left scripts (Arabic, Hebrew) are not supported yet: the interface has no mirrored
layout.

## Interface (`draftwork-app`) ✅
- Integrated title bar, application menu, quick access toolbar, ribbon with the
  Home/Insert/Annotate/View/Manage/Output tabs, split buttons, rich tooltips.
- **Drawing tabs** (several open files), **Model/Layout** tabs with paper space editing,
  MVIEW viewports with scale, new/rename/delete layouts and sheet size; **MSPACE / PSPACE**:
  the model is edited through a viewport (zoom and pan change the viewport's view).
- **Clipped viewports** (MVIEW Polygonal / Object, VPCLIP) and **layers frozen per
  viewport** (VPLAYER), shown on screen, plotted and kept in DXF and DWG (clipping
  boundary and frozen layers of AutoCAD's viewports are read and written).
- Command line with clickable options and completion, status bar with icons.
- Context menus (right click, Shift+right click for temporary snaps).
- Properties palette, Layer manager, Dimension style manager, Options (light/dark theme,
  background, interface elements, crosshairs, DWG, automatic save, language),
  **customizable shortcut keys and aliases**.
- Grips with stretching (dimensions too), OSNAP, ORTHO, POLAR, **OTRACK**, dynamic input.
- **Clipboard** Ctrl+C/X/V across drawings, **automatic save** with recovery.
- **GPU drawing** (wgpu): the geometry is uploaded once and every frame only changes
  the view, so panning, zooming, the cursor and moving windows cost the same whatever
  the size of the drawing (20,000 entities: 17.9 → 2.8 ms per frame; whole drawing
  selected: 17 → 3.5 ms). The display list is rebuilt in parallel and only after a
  4× zoom in, in a background thread while the previous geometry stays on screen,
  and so are the GPU base scene and its GPU buffers (zoom pause with 20,000 SHX
  texts: 75 → 12 ms);
  an edit updates only the changed entities (display list, spatial index, and a small
  GPU delta scene drawn over the base where they are hidden): an edit per frame on
  20,000 entities costs 5.5 ms instead of 38. Layout viewports, MSPACE and the plot
  preview use the same scenes.
- **Texts on the GPU**: glyphs rasterized once into a signed distance field atlas
  and drawn as quads, sharp and antialiased at any zoom and rotation, with the width
  factor of the text style. 20,000 texts: 1.8 ms per frame at any zoom (egui drawing:
  3 to 31 ms, pauses up to 124 ms).
- **SHX texts on the GPU**: the strokes of each glyph are uploaded once and every
  character only places them; 20,000 SHX texts (3.6 million segments): scene built in
  50 ms instead of 215 with the characters expanded into lines, 237 MB of memory
  instead of 280.
- Every mouse click is taken, also several in one frame and while the mouse moves
  (points are given on the button press, as in AutoCAD).

## Commands ✅
Draw: LINE, PLINE, CIRCLE, ARC, RECTANG (center, dimensions), POLYGON, ELLIPSE,
POINT, TEXT, MTEXT, XLINE, RAY, **SPLINE**, **DONUT**, **REVCLOUD**, **HATCH** (internal point with islands).

Annotation: **MLEADER** (leaders with text), **TABLE** (editable tables, saved as a block with
the table data so that AutoCAD shows them and Draftwork can edit them again).

Utilities: **QSELECT**, **SCALETEXT**, **CAL**, DIST, ID, LIST.

Modify: ERASE, MOVE, COPY, ROTATE, SCALE, MIRROR, OFFSET, TRIM and EXTEND
(quick and fence), FILLET and CHAMFER (polylines too), EXPLODE, BREAK, ARRAY
(rectangular, polar, path), STRETCH, JOIN, LENGTHEN, ALIGN, MATCHPROP.

Dimensions: **DIMLINEAR, DIMALIGNED, DIMRADIUS, DIMDIAMETER, DIMANGULAR, DIMCONTINUE,
DIMBASELINE**, DIMSTYLE. Dimension styles with the AutoCAD unit formats (scientific,
decimal, engineering, architectural, fractional), zero suppression, measurement
scale factor, rounding, prefix/suffix, angle formats (degrees, d/m/s, gradians,
radians), tolerances (symmetric, deviation, limits) and alternate units, kept in
DXF and DWG.

Blocks: **BLOCK, INSERT** (dialog with thumbnails), **WBLOCK**, PURGE; **block editor**
(BEDIT, BSAVE, BCLOSE); **attribute definitions** (ATTDEF) asked when inserting, edited
with ATTEDIT and kept in sync with ATTSYNC (also after saving a block).

Plotting: **PLOT** with an AutoCAD-style dialog — page setup (`<Previous plot>`),
PDF plotter or Windows printers (vector output through the driver, copies), ISO/ANSI/ARCH paper sizes, plot area (Display, Extents, Window<, Layout),
plot offset or centering, standard scales or fit to paper, scale lineweights, plot style
tables (monochrome, grayscale), plot stamp, portrait/landscape/upside-down, partial and
full-screen preview. **-PLOT** chooses the area on the command line. Layouts plot at 1:1
with their viewports.

---

## Next steps ⏳
Ordered by priority: first what protects the user's files, then what an AutoCAD user
looks for every day, what drawings from other offices need, output, files, interface
and automation.

0. **No data loss** 🚧
   1. ✅ Warning before overwriting a file with objects that change when saved: tables,
      arc length and jogged dimensions, dynamic blocks, 3D objects, multileaders with
      block labels, and what AutoCAD 2000 files cannot hold (true colors, gradients,
      text backgrounds); asked again only when something new would change. After a
      save with another name, the same list is printed on the command line. True
      colors of layers are written in DWG 2004 and later.
   2. ✅ Every sample drawing of AutoCAD 2022 (96) and the local ones read, written and
      audited; compared field by field with their originals, also through AutoCAD's
      own DXF: fixed hatch patterns, leaders, properties of attributes, elevations,
      text backgrounds, by-layer lineweights, linetype generation, orphan names of
      references. To be checked by hand: MSPACE with layers frozen in viewports,
      Windows printers, what was done last on screen.
   3. ✅ MULTILEADER and its styles kept as they are (also when moved, rotated and
      scaled), in DXF and DWG 2000 to 2018. Missing: those with block labels, editing
      their text and leaders, their own style when created (MLEADER makes a LEADER).
   4. 🚧 DWG 2004, 2010, 2013 and 2018 files saved in their own version (what saving
      does now): what Draftwork does not read comes back as it was, bit for bit (regions,
      3D solids, OLE objects, other programs' objects and data, annotative scales,
      fields, sheet and variable dictionaries, constraints, reactors), and so do the
      objects nobody touched (MTEXT columns, hatch associativity...). Draw order and
      invisible objects are read, shown and written. Checked with AutoCAD on files
      opened and saved, and then edited. AutoCAD 2000 files too: their unread
      entities (3D solids, regions, meshes, proxies...) and the untouched ones (tables,
      multileaders...) are linked again to the entities around them, the proxies get
      the new number of the class they stand for (as LibreDWG describes them), and
      the attributes of their inserts are read (they name only the first and the last).
      Checked with AutoCAD on 7 samples saved as AutoCAD 2000 and on the local ones.
      3D faces nobody touched come back as they were, with their Z, also inside
      blocks (checked with AutoCAD on two samples, AutoCAD 2000 and 2004).
      Missing: the same in AutoCAD 2007 files and when the version changes; inserts
      with attributes and images are written from what is read; when an object tied
      by constraints is erased in a block, all its constraints and dynamic parameters
      go (the file stays sound: checked with AutoCAD), not only those of that object.
   5. ✅ DXF files (R12 to 2018) saved in DXF: the entities Draftwork does not read (3D
      solids, regions, OLE objects, proxies...), the objects of other programs and of
      AutoCAD (dictionaries, records, styles, materials...), the extended data and the
      extension dictionaries of the objects that are read, and their classes and
      applications come back, with their handles renumbered; what hangs from an
      erased object goes with it. Checked with AutoCAD on DXF 2000, 2004, 2007, 2010,
      2013 and 2018, on the local drawings and on 12 AutoCAD samples. Missing: 3D
      solids and regions of DXF 2013 and later (their shape is a binary ACIS that an
      AutoCAD 2000 DXF cannot hold: needs a SAB to SAT converter); proxies of DXF 2004
      and later (another form); the dynamic parts of blocks; the objects of AutoCAD
      tables (the tables are converted). Draftwork DXF files were rejected by AutoCAD
      since 0.2.3 (the drawing limits had a Z): fixed. Still rejected, also before:
      the DXF of the AutoCAD samples "Architectural - Metric" (dimensions of dynamic
      blocks: invalid block name) and "Mechanical - Text and Tables".

1. **Everyday editing commands** 🚧: done AREA, MEASURE and DIVIDE (points, blocks),
   DRAWORDER (front, back, above, under), OVERKILL (duplicates, collinear lines, overlapping arcs),
   PEDIT (close, open, join, width, vertices, fit, spline, decurve, reverse; fitted and
   splined polylines keep their frame, also in DXF and DWG as AutoCAD does, and decurve
   brings it back), FIND
   (replace, without preview), SELECTSIMILAR, COPYBASE, PASTEORIG, BOUNDARY
   (polylines), HATCHEDIT (pattern, scale, angle, boundaries), SPLINEDIT (close, open,
   also closed splines of AutoCAD and those it rewrote, reverse, convert to polyline), RENAME, TEXTEDIT (in place, also with a double
   click; MTEXT formatting codes as text), SKETCH (polylines), GROUP, UNGROUP,
   GROUPEDIT, PICKSTYLE (groups of the objects of the model and of each layout, kept in DXF
   and DWG; copied whole through the clipboard, they come back as unnamed groups).
   Periodic splines as AutoCAD keeps them (one period of knots) are drawn as curves, no
   more as the polygon of their control points.
   Missing: REGION (an ACIS solid: needs a SAT reader and writer).
2. **Layer tools** ✅: LAYISO / LAYUNISO, LAYMRG, LAYDEL (also in blocks and layouts).
3. **External references** 🚧: done: kept (path, overlay) in DXF and DWG, loaded from
   their files (also nested), XATTACH (point, scale, rotation, overlay; relative path),
   XREF (list, reload, unload, path, type, bind, detach), relative paths updated when
   saving elsewhere; their contents are never written. IMAGEATTACH (PNG, JPEG, BMP,
   TIFF: corner, width, rotation; path relative to the drawing). Missing: the palette,
   clipping (XCLIP), the state of their layers in the saved file; PDFATTACH (underlays).
4. **Dimensions and annotations** 🚧: done DIMORDINATE, QDIM (continuous, baseline,
   ordinate), DIMEDIT, DIMTEDIT, DIMSPACE, DIMCENTER, CENTERMARK and CENTERLINE (as
   lines, not linked to the objects); all the definition points kept in DXF and DWG;
   dimensions drawn again when scaled, mirrored and stretched; associative dimensions
   (DIMASSOC, DIMDISASSOCIATE, DIMREASSOCIATE; ends, midpoints, centers, quadrants,
   insertion points, intersections, points on curves), kept in DXF and DWG. DIMARC
   (arcs and arc segments of polylines; whole, partial, with a leader), kept in DXF and
   DWG 2000 to 2018 with those of AutoCAD; DIMJOGGED (jogged radii, the jog at 45°
   as AutoCAD draws it), kept the same way; both tied to their arc or circle (also
   an arc segment of a polyline, old or new kind) and following it, in DXF and DWG as
   AutoCAD ties them; the arc symbol before, above
   the text or none (DIMARCSYM) and the jog angle (DIMJOGANG) of the styles, in the
   dimension style dialog and in DXF and DWG of every version. DIMBREAK (automatic,
   by object, manual, remove, many dimensions at once; the gaps follow the objects
   that cross the dimension; the break size of the styles), kept in DXF and DWG 2000
   to 2018 with those of AutoCAD. Angles between two lines (also straight segments of
   polylines, old or new kind) tied to the lines and following them as AutoCAD does,
   in DXF and DWG 2000 to 2018. Dimensions tied to objects inside blocks, also of
   nested inserts, following the inserts as AutoCAD does, in DXF and DWG 2000 to 2018.
   Dimensions of the layouts tied to objects of their layout, active or not, following
   them, in DXF and DWG 2000 to 2018 as AutoCAD writes them; points not where their
   dimension is are kept as AutoCAD keeps them. Intersections of objects inside
   blocks (with each other or with objects outside), following the inserts, in DXF
   and DWG 2000 to 2018 as AutoCAD writes them. Objects of a block edited in place
   (REFEDIT) or in the block editor: the dimensions tied to them follow them, and
   those of erased objects are no longer tied.
   Dimensions of the layouts tied to objects of the model through a viewport,
   following them and the viewport, in DXF and DWG 2000 to 2018 as AutoCAD writes
   them.
   Fields of the creation date (that of the file, as AutoCAD shows it), of the
   drawing properties (title, subject, author, keywords, comments, last saved by,
   hyperlink base, custom properties) and formulas
   (+ - * / and parentheses, with the fields inside them), as AutoCAD works them out;
   the properties and the creation date of the drawing (TDCREATE, before lost when
   saving) kept in DXF and DWG 2000 to 2018 as AutoCAD writes them; the new fields in
   the Field window.
   Oblique texts drawn slanted on screen and in PDF; multiline texts take the width
   and obliquing of their style, as AutoCAD; their texts in other fonts exploded with
   the MtXpl_ text styles AutoCAD makes.
   Stacked fractions of multiline texts (over a bar, diagonal, tolerance) and their
   formatting (heights, colors, fonts, widths, tracking, obliquing, underline,
   overline, strikethrough), laid out as AutoCAD lays them out, also when exploded;
   multiline texts wrapped in their width at the spaces, as AutoCAD wraps them.
   Fields of texts and multiline texts (dates and save date with their formats in
   the language of the system, file name, login, layout; area, length, radius,
   diameter, circumference, arc length and layer of objects) read from DXF, worked
   out again when the drawing is opened, saved and regenerated, and written as
   AutoCAD writes them (it works them out again); a text written anew loses them.
   The same for attribute definitions and attributes (an attribute inserted with the
   default value keeps its fields, one given a value has none). FIELD: the Field
   window (date and save date with their formats, file name, login, layout, area,
   length, radius, diameter, circumference, arc length and layer of an object picked,
   with the preview and the field expression) and a multiline text placed with it.
   Fields kept in DWG 2000 to 2018 (FIELD and FIELDLIST objects as AutoCAD writes
   them; read from 2007 too).
   A text moved by hand (DIMTMOVE: the dimension line with it, a leader, the text
   alone) as AutoCAD draws it. Horizontal text of the styles (DIMTIH, DIMTOH: horizontal, aligned, ISO) as AutoCAD
   places it, with the horizontal line of radii, diameters and texts outside.
   The fit options of the styles (DIMATFIT, DIMTIX, DIMSOXD, DIMTOFL): arrows and text
   outside the extension lines when they do not fit, radii and diameters with one
   arrow from outside or inside, as AutoCAD places them, in the style dialog and in
   DXF and DWG.
   Blocks of the drawing as arrowheads (user arrows), inserted as AutoCAD inserts them,
   chosen in the dimension style dialog, kept in DXF and DWG.
   The text next to or over an extension line (DIMJUST) in the styles and per dimension
   (DIMTEDIT left, right, center), placed as AutoCAD places it, in DXF and DWG.
   Every override of the style on a single dimension (DIMOVERRIDE: units, precision,
   suffix, scale factor, rounding, gaps, tolerances, text style...) read, used to
   draw it as AutoCAD does and kept in DXF and DWG; precision, suffix, scale factor
   and rounding in the Properties palette. The 20 arrowheads of AutoCAD (first,
   second, leader) and the colors of dimension lines, extension lines and text in the
   styles and their overrides, drawn as AutoCAD draws them; their blocks added to the
   file when saving, as AutoCAD does; kept in DXF and DWG 2000 to 2018. Stacked
   fractions of the measurements (DIMFRAC horizontal, diagonal, not stacked; their
   height DIMTFAC) drawn as AutoCAD draws them, in the dimension style dialog.
5. **Blocks**, in this order:
   1. ✅ Double click on a block, as AutoCAD: block editor, or attribute editor when it
      has attributes.
   2. ✅ A warning when a file has dynamic blocks, before it is overwritten.
   3. ✅ Blocks palette (BLOCKSPALETTE): blocks of the drawing, recent ones and libraries
      from other drawings, with drag and drop, edit, rename and count of the references.
   4. ✅ REFEDIT / REFCLOSE: a block edited in place, with the rest of the drawing in
      sight.
   5. ✅ Dynamic blocks, first phase: kept when a file is saved in its own version (AutoCAD
      resets and edits them as before; hidden visibility states stay hidden); the
      visibility state is chosen in the Properties palette and AutoCAD knows it.
      Missing: the same in layouts, AutoCAD 2000 and 2007 files and other versions;
      blocks whose objects were edited or changed in number by other parameters.
   6. 🚧 Dynamic blocks, second phase: linear, flip and rotation parameters changed in the
      Properties palette and with their grips on screen, as AutoCAD draws them (arrow,
      flip arrows, circle; a click on the triangle lists the visibility states), with a
      preview while dragging and the values of their lists (stretch, move, scale, flip
      and rotate actions), offered only when Draftwork draws the block exactly as AutoCAD
      left it. Missing: the other parameters (point, polar, XY, lookup, constraints) and actions
      (array, polar stretch), a rotation and a flip together; then creating them in the
      block editor.
   7. Multiline attributes, BATTMAN, WBLOCK to DWG; layers frozen in a viewport also
      inside blocks.
6. **AutoCAD tables** 🚧: drawn as AutoCAD draws them and still tables when the file is
   saved in its own version, also moved; the cell editor (double click) makes them
   Draftwork tables. Missing: merged cells and cell styles in the editor; rotated,
   scaled and edited ones written as ACAD_TABLE.
7. **Precision drawing** 🚧: done UNITS (lengths, angles, insertion units: coordinates
   and DIST, ID, LIST, AREA follow them) and LIMITS (with LIMCHECK), kept in DXF and DWG;
   UCS in the plane of the drawing (origin, X axis, Z rotation, object, previous,
   world), with its icon at the origin: typed coordinates, ORTHO, POLAR, snap, grid,
   crosshairs and coordinates follow it, kept in DXF and DWG. Missing: named UCSs,
   the UCS of the paper space, 3D UCSs (read as the world), angles measured from
   another direction (ANGBASE).
8. **Output**: raster output (PNG), named page setups, editable plot style tables
   (CTB/STB), PUBLISH of several layouts, TrueType fonts embedded in PDF; preview
   image of the active layout in written DWG files.
9. **Files**:
   1. RECOVER and AUDIT of damaged drawings, DWGPROPS, ETRANSMIT; native writer of
      AutoCAD 2007 files and native reader of R13/R14 files.
   2. DWG read straight into the model, without the DXF text in between (today only
      the vertices of the polylines skip it); profile first, to confirm that this is
      where the time goes. Opening times (2026-11-30, 8 threads, files in the cache;
      AutoCAD 2022 Core Console less its start, Draftwork reader and display list
      without window):

      | Drawing | Size | AutoCAD | Draftwork (of which reading) |
      |---|---|---|---|
      | 3,367 objects | 0.2 MB | about 0.15 s | 0.08 s (0.07) |
      | 5,767 objects | 0.5 MB | about 0.55 s | 0.18 s (0.17) |
      | 20,593 objects | 1.6 MB | about 1.1 s | 0.64 s (0.59) |
      | 6,769 dense objects | 114 MB | about 1.0 s | 1.7 s (1.5) |
      | 91,144 objects | 168 MB | about 2.4 s | 3.3 s (3.0) |

      Goal: not slower than AutoCAD on the last two. The comparison with the two
      windows open, and those of saving, zooming, selecting and memory, are to be made.
10. **Cross-platform (Windows, Linux, macOS)** 🚧: done: build and tests on Windows at
    every push (GitHub Actions), a Linux build on trial at every release. Missing:
    tests on Linux and builds on macOS; settings, shortcuts, crash log and automatic saves in each
    system's folders (today `%APPDATA%`, with `HOME` as a fallback); printing on
    Linux and macOS (today Windows printers only, PDF everywhere); system fonts
    found on every system (the PDF writer looks in the Windows folder); free SHX
    fonts shipped with Draftwork (txt, simplex, romans, isocp, gdt...) for drawings
    opened where AutoCAD is not installed; the external DWG converters looked for
    on Linux and macOS too; menus, shortcuts (Cmd on macOS), file dialogs and
    high-DPI screens checked on each system.
11. **Release** 🚧: done: a release with the portable package (zip) at every version
    tag, the icon of the executable. Missing: installers (MSI, AppImage / Flatpak / .deb, signed macOS .app),
    DWG and DXF file associations with the preview image, user
    guide and help (F1), right-to-left interface languages. Automatic updates and 13 interface
    languages are done.
12. **Interface**: tool palettes and DesignCenter (layers and styles from other drawings),
    selection cycling, quick properties on hover, saved workspaces, ribbon
    customization.
13. **Automation** 🚧: done: scripts (SCRIPT, -SCRIPT, DELAY; `_` for the English
    options) and -LAYER for them. Missing: RSCRIPT and RESUME, the command line
    versions of other dialogs (-INSERT, -HATCH options, -STYLE...), command macros
    in the ribbon, plugins / scripting (Lua or WASM).
14. **AutoCAD commands still missing** (beyond those named above): PASTESPEC (paste
    special: as text, as image) and PASTEASHYPERLINK with hyperlinks (HYPERLINK);
    MEASUREGEOM volume; tiled viewports of the model space (VPORTS) and
    named views (VIEW); the QuickCalc palette; data extraction (DATAEXTRACTION);
    COMPARE of two drawings.

## Architectural principles
1. **Clear separation**: geometry → model → formats → commands → UI.
2. **Formats behind an interface**: the application only sees `Document`.
3. **Commands as plugins**: `Command` trait + registry with names and aliases.
4. **Every change goes through a transaction**: Undo/Redo always guaranteed.
5. **English source, translated at display**: new languages need only a table file.
