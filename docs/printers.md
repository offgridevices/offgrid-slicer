# Adding a printer

Most printers can be added without changing any code.

## From the app

1. Open **Settings › Print settings… › Printer settings**.
2. Pick the built-in printer closest to yours and press **Save as…**, giving
   it your printer's name.
3. Change the screen size in pixels, the plate size and height in mm, the
   **Print file** your printer reads, and **Send over the network**.

To share it, press **Export…**; someone else adds it with **Import…**.

## As a file

A printer is a JSON file in
`~/Library/Application Support/OffGrid Slicer/printers`. Five values are
required; the rest take sensible defaults:

```json
{
  "name": "My Printer",
  "resolution_x": 11520,
  "resolution_y": 5120,
  "size_x_mm": 218.88,
  "size_y_mm": 122.88,
  "size_z_mm": 220,
  "file_format": "ctb",
  "network": "elegoo"
}
```

* `file_format`: the print file, by its format id (`goo`,
  `goo5`, `ctb`, `ctb3`, `pwmx`, `sl1`, `cxdlp`, …). Leave it out for GOO.
* `network`: how files reach the printer over the network.
  `by_file` (the default) sends GOO files by Elegoo's protocol and other
  files as set up in the 3D Printer tab › Other network printers;
  `elegoo` always uses Elegoo's protocol; `other` never does.
* `mirror_x`, `mirror_y`, `rotate_image`: for screens fitted mirrored or
  turned.
* `tilt_release`: the printer tilts its vat instead of lifting.

A file with a value missing or misspelt is refused, and the message names
the value to fix.
