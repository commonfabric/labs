"""Bundle static, pinned scene resources. Never embed signing material."""

import base64, hashlib, json
from pathlib import Path

E = Path(__file__).resolve().parent


def package(path):
    payload = Path(path).read_bytes()
    obj = json.loads(payload)
    obj["digest"] = hashlib.sha256(payload).hexdigest()
    return obj


def html(data):
    source = json.dumps(data, ensure_ascii=True, separators=(",", ":")).replace(
        "<", "\\u003c"
    )
    script = (
        '"use strict";\nconst DATA=' + source + ";\n"
        + (E / "client/gpu.js").read_text(encoding="utf-8")
        + "\n"
        + (E / "client/app.js").read_text(encoding="utf-8")
        + "\n"
    )
    digest = base64.b64encode(hashlib.sha256(script.encode()).digest()).decode("ascii")
    return (
        f"""<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="referrer" content="no-referrer">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'sha256-{digest}'; style-src 'unsafe-inline'; connect-src 'self'; base-uri 'none'; form-action 'none'">
<title>GPU surface</title><style id="design"></style></head>
<body><main id="root"></main><div id="failure" role="alert" hidden></div>
<noscript>This scene requires JavaScript and WebGL 2.</noscript>
<script>{script}</script></body></html>"""
    ).encode()
