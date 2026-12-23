# hardware/board-v2

The second board, written as a KiCad project by these scripts.

- `build.py` - writes the KiCad project and checks it
- `circuit.py` - the board: every part, its value, footprint, LCSC code and nets
- `library.py` - symbols from KiCad's own libraries, flattened
- `schematic.py` - writes a KiCad schematic from placed parts and their nets
- `sexp.py` - reads and writes KiCad's S-expressions
