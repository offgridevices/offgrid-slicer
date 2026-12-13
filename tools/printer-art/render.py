#!/usr/bin/env python3
"""Render the printer drawings (assets/printers/drawn/*.svg) to PNG.

Each SVG becomes `<name>@1x.png`, `@2x` and `@3x` beside it: 320, 640 and
960 pixels square (the largest place the app shows a printer picture is
320 points wide). A browser does the drawing, since it renders SVG well
and every machine has one: this starts a small local server, opens its
page in the default browser (or prints the address with --no-open), and
the page sends each PNG back to be saved. It stops once all are saved.

    python3 tools/printer-art/render.py [--no-open]

Standard library only.
"""

import base64
import http.server
import json
import pathlib
import sys
import threading
import urllib.parse
import webbrowser

DIR = pathlib.Path(__file__).resolve().parents[2] / "assets" / "printers" / "drawn"
BASE = 320
SCALES = (1, 2, 3)

PAGE = """<!doctype html><meta charset="utf-8"><title>Rendering printer drawings</title>
<body style="font:14px sans-serif;background:#222;color:#eee">
<p id="say">Rendering…</p><script>
const NAMES = %s, BASE = %d, SCALES = %s;
(async () => {
  for (const name of NAMES) {
    const svg = await (await fetch(name + ".svg")).text();
    const img = new Image();
    img.src = "data:image/svg+xml;base64," + btoa(unescape(encodeURIComponent(svg)));
    await img.decode();
    for (const k of SCALES) {
      const c = document.createElement("canvas");
      c.width = c.height = BASE * k;
      const g = c.getContext("2d");
      g.imageSmoothingQuality = "high";
      g.drawImage(img, 0, 0, c.width, c.height);
      await fetch("/save?name=" + name + "@" + k + "x.png",
                  {method: "POST", body: c.toDataURL("image/png")});
    }
    document.getElementById("say").textContent = "Rendered " + name;
  }
  await fetch("/done", {method: "POST", body: "-"});
  document.getElementById("say").textContent = "Done: you can close this tab.";
})();
</script>"""


def main():
    names = sorted(p.stem for p in DIR.glob("*.svg"))
    done = threading.Event()

    class Handler(http.server.SimpleHTTPRequestHandler):
        def __init__(self, *a, **k):
            super().__init__(*a, directory=str(DIR), **k)

        def log_message(self, *a):
            pass

        def do_GET(self):
            if self.path.startswith("/render"):
                body = (PAGE % (json.dumps(names), BASE, json.dumps(list(SCALES)))).encode()
                self.send_response(200)
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.end_headers()
                self.wfile.write(body)
            else:
                super().do_GET()

        def do_POST(self):
            url = urllib.parse.urlparse(self.path)
            body = self.rfile.read(int(self.headers["Content-Length"])).decode()
            if url.path == "/save":
                name = pathlib.Path(urllib.parse.parse_qs(url.query)["name"][0]).name
                stem = name.split("@")[0]
                if stem in names and name.endswith(".png"):
                    (DIR / name).write_bytes(base64.b64decode(body.split(",", 1)[1]))
                    print(f"saved {name}")
            elif url.path == "/done":
                done.set()
            self.send_response(200)
            self.end_headers()

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    url = f"http://127.0.0.1:{server.server_port}/render"
    threading.Thread(target=server.serve_forever, daemon=True).start()
    print(f"Open {url} in a browser to render {len(names)} drawings.", flush=True)
    if "--no-open" not in sys.argv:
        webbrowser.open(url)
    done.wait()
    server.shutdown()
    print("done")


if __name__ == "__main__":
    main()
