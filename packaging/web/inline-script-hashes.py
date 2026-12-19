"""Fill the CSP hash sources using the packaged HTML's inline scripts."""

import base64
import hashlib
from html.parser import HTMLParser
from pathlib import Path
import sys


class InlineScripts(HTMLParser):
    def __init__(self):
        super().__init__()
        self.inline = False
        self.hashes = []

    def handle_starttag(self, tag, attrs):
        if tag == "script":
            self.inline = "src" not in dict(attrs)

    def handle_endtag(self, tag):
        if tag == "script":
            self.inline = False

    def handle_data(self, data):
        if self.inline:
            digest = hashlib.sha256(data.encode("utf-8")).digest()
            self.hashes.append(f"'sha256-{base64.b64encode(digest).decode('ascii')}'")


if __name__ == "__main__":
    site = Path(sys.argv[1])
    scripts = InlineScripts()
    scripts.feed((site / "index.html").read_text(encoding="utf-8"))
    scripts.close()
    sources = "".join(f" {source}" for source in dict.fromkeys(scripts.hashes))
    for name in ("_headers", ".htaccess"):
        config = site / name
        template = config.read_text(encoding="utf-8")
        config.write_text(template.replace(" __LANTERN_INLINE_SCRIPT_HASHES__", sources), encoding="utf-8")
