"""Sanity-check the generated page: stepper bounds and the numeric parse/format pair.

    python tools/check-ui.py

Two failure modes are worth catching without a browser:

* a `.num` box whose `data-lo` / `data-hi` is not a plain number 鈥?`parseFloat`
  turns it into NaN, the clamp turns NaN, and the box renders "+NaN" the first
  time a 鈭?/ + button or a blur touches it;
* a value string carrying the typographic minus ("鈭?0") being parsed as +20,
  which silently flips the sign of the next step.

The page's own functions are lifted out of `crates/jlc-gui/ui/index.html` and run
under node against the bounds found in that same file, so this checks the
shipped code and the shipped markup, not a copy of either.
"""
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PAGE = os.path.join(ROOT, "crates", "jlc-gui", "ui", "index.html")

# Bound values are worth showing verbatim, including the typographic minus that
# causes the bug being checked for; a GBK console must not turn that into a crash.
if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(errors="backslashreplace")

# value strings to push through each box (typographic minus included on purpose)
VALUES = {
    "num-co": ["-20", "\u221220", "", "abc", "+NaN", "20"],
    "num-tctl": ["99", "60", "500"],
    "num-gpu-oc": ["+200", "250"],
    "num-lock-lo": ["0", "\u22125"],
}
# id + value -> what fmtNum must render when re-showing the parsed value
RENDER = {
    ("num-co", "-20"): "\u221220",
    ("num-co", "\u221220"): "\u221220",
    ("num-co", ""): "0",
    ("num-co", "abc"): "0",
    ("num-co", "+NaN"): "0",
    ("num-co", "20"): "0",            # clamp: the box tops out at 0
    ("num-tctl", "99"): "99",
    ("num-tctl", "500"): "100",       # clamped by data-hi
    ("num-gpu-oc", "+200"): "+200",
}
PARSE = {
    ("num-co", "-20"): -20,
    ("num-co", "\u221220"): -20,
    ("num-co", ""): 0,
    ("num-co", "abc"): 0,
    ("num-co", "+NaN"): 0,
    ("num-co", "20"): 20,
    ("num-tctl", "99"): 99,
    ("num-gpu-oc", "+200"): 200,
    ("num-lock-lo", "\u22125"): -5,
}


def steppers(html):
    """Every `.num` box in the page: id -> (lo, hi, step) as written in the markup."""
    found = {}
    for chunk in re.split(r'(?=<div class="num)', html)[1:]:
        head, _, tail = chunk.partition('<input id="num-')
        if not _:
            continue
        ident = "num-" + re.match(r"([\w-]+)", tail).group(1)
        attrs = dict(re.findall(r'(data-[\w-]+)="([^"]*)"', head))
        found[ident] = (attrs.get("data-lo"), attrs.get("data-hi"), attrs.get("data-step"))
    return found


def funcs(html, page):
    out = []
    for name in ("parseNum", "bound", "fmtNum"):
        m = re.search(r"^function %s\(.*?^\}" % name, html, re.S | re.M)
        if not m:
            sys.exit(f"function {name}() not found in {page} 鈥?run tools/build-ui.py")
        out.append(m.group(0))
    return "\n".join(out)


def node():
    exe = shutil.which("node")
    if exe:
        return exe
    bundled = os.path.join(
        os.path.expanduser("~"), ".dsh", "dsh-runtimes", "dsh-primary-runtime",
        "dependencies", "node", "bin", "node.exe",
    )
    if os.path.exists(bundled):
        return bundled
    sys.exit("node not found (needed to run the page's own functions)")


def syntax_ok(html, node_exe):
    """Run `node --check` over the page's inline script; returns an error or ""."""
    src = "\n".join(re.findall(r"<script>(.*?)</script>", html, re.S))
    if not src.strip():
        return "page has no inline <script> block"
    path = None
    try:
        with tempfile.NamedTemporaryFile("w", suffix=".js", delete=False, encoding="utf-8") as f:
            f.write(src)
            path = f.name
        res = subprocess.run([node_exe, "--check", path], capture_output=True, text=True,
                             encoding="utf-8", errors="replace")
    finally:
        if path:
            os.unlink(path)
    return "" if res.returncode == 0 else (res.stderr.strip() or "node --check failed")


def main():
    page = sys.argv[1] if len(sys.argv) > 1 else PAGE
    html = open(page, encoding="utf-8").read()
    boxes = steppers(html)
    if not boxes:
        sys.exit("no steppers found 鈥?did tools/build-ui.py change the markup?")

    fails = []
    numeric = {}
    for ident, (lo, hi, step) in sorted(boxes.items()):
        print(f"  {ident:<14} lo={lo:<5} hi={hi:<5} step={step}")
        if re.fullmatch(r"-?\d+", lo or "") and re.fullmatch(r"-?\d+", hi or ""):
            numeric[ident] = (int(lo), int(hi))
        else:
            fails.append(f"{ident}: clamp attribute is not a plain number (lo={lo!r} hi={hi!r})")
        if not re.fullmatch(r"\d+", step or ""):
            fails.append(f"{ident}: step is not a plain number ({step!r})")
    missing = [i for i in VALUES if i not in boxes]
    if missing:
        fails.append(f"box(es) not in page: {missing}")

    cases = [[ident, value, *numeric[ident], "lock" in ident]
             for ident, values in VALUES.items() if ident in numeric for value in values]
    harness = funcs(html, page) + """
const cases = %s;
const out = cases.map(([id, value, lo, hi, isLock]) => {
  const box = { dataset: { lo, hi } };
  const el = { id, value, closest: (sel) => (sel === '.num.lock' ? (isLock ? box : null) : box) };
  const v = parseNum(el);
  return [id, value, v, fmtNum(el, v), fmtNum(el, v + 1), fmtNum(el, v - 1),
          fmtNum(el, -9999), fmtNum(el, 9999)];
});
console.log(JSON.stringify(out));
""" % json.dumps(cases)

    path = None
    try:
        with tempfile.NamedTemporaryFile("w", suffix=".js", delete=False, encoding="utf-8") as f:
            f.write(harness)
            path = f.name
        res = subprocess.run([node(), path], capture_output=True, text=True,
                             encoding="utf-8", errors="replace")
    finally:
        if path:
            os.unlink(path)
    if res.returncode != 0:
        sys.exit(res.stderr.strip() or "node failed")

    for ident, value, parsed, same, plus, minus, low, high in json.loads(res.stdout):
        for label, rendered in (("render", same), ("+1", plus), ("-1", minus),
                                ("clamp-low", low), ("clamp-high", high)):
            if "NaN" in rendered or "Infinity" in rendered:
                fails.append(f"{ident} = {value!r}: {label} rendered {rendered!r}")
        want = RENDER.get((ident, value))
        if want is not None and same != want:
            fails.append(f"{ident} = {value!r}: renders {same!r}, want {want!r}")
        want = PARSE.get((ident, value))
        if want is not None and parsed != want:
            fails.append(f"{ident} = {value!r}: parses as {parsed}, want {want}")

    if fails:
        print("\nFAIL")
        for f in fails:
            print("  " + f)
        sys.exit(1)

    # Last gate: the page's script must still parse. The markup is assembled by
    # string templates, so a stray brace in build-ui.py is a real possibility.
    syntax = syntax_ok(html, node())
    if syntax:
        sys.exit("FAIL\n  " + syntax)
    print(f"\nOK - {len(boxes)} steppers, {len(cases)} parse/format cases, "
          f"script parses, no NaN path")

if __name__ == "__main__":
    main()

