# Camera calibration

How the constants in `crates/printhub/src/camera_view.rs` (module `cc2`) were measured. Redo it
if the chamber camera moves, is replaced, or sits elsewhere on another printer.

Needs Python with `numpy`, `scipy` and `opencv-python-headless`, e.g. in a scratch venv:
`uv venv && uv pip install numpy scipy opencv-python-headless`. Run everything in one folder.

1. `python pegs.py camera-calibration-pegs.stl` writes the calibration print: nine 10 mm square
   pegs 90 mm apart, heights `10 + 12 * row + 4 * col` (row 0 at the front, column 0 on the
   left), so each peg can be told apart in the picture.
2. Print it through PrintHub in a light filament, no supports, auto-orient off. The fit assumes
   OrcaSlicer centred it on the bed (peg centres at 38, 128 and 218 mm).
3. With the light on, save two camera frames:
   - `layer-193.jpg` while only the tallest peg is still printing, noting the layer the card
     shows (193 last time, so the bed sat at Z 38.6 mm with 0.2 mm layers);
   - `Done.jpg` after the print, untouched (the end G-code leaves the bed at Z 80).
4. Read each peg's top-face centre off the frames, in pixels (an enlarged copy with a pixel grid
   helps), and enter them in `fit.py` (`l193`, `done`; change `Z193` if the layer differs).
5. `python fit.py` prints the error per point, the field of view and the camera's position, and
   saves `q.npy`. Last time: RMS 1.7 px, finished-frame Z fitted as 78.9 mm against 80.
6. `python overlay.py` draws the 256 mm bed outline and the pegs onto both frames. The bed edges
   are not used by the fit, so them landing on the plate's edges confirms the result.
7. Copy `R` (from `cv2.Rodrigues(q[0:3])`), `T` (`q[3:6]`), `F` (`q[6]`), `K1`, `K2` (`q[7]`,
   `q[8]`) into `camera_view.rs`, and update the peg pixels in its test
   `the_calibration_pegs_land_where_the_camera_saw_them`.
8. End to end: `python pegs_gcode.py pegs.gcode`, then draw it with `camera_view::views` at the
   layer of step 3 against `layer-193.jpg` (a throwaway test is enough) and check that every
   peg lands on its photo.
