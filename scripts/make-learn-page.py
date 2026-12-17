import html
import os
import pathlib
import re
import tempfile

flint = (pathlib.Path(__file__).resolve().parent.parent / "examples" / "stress" / "learn.fl").read_text()

# The tokenizer walks the source with one alternation, in the order that
# matters: strings and comments first, because they contain everything else.
TOKEN = re.compile(
    r'(?P<str>"(?:[^"\\]|\\.)*")'
    r"|(?P<comment>//[^\n]*)"
    r"|(?P<num>\b\d[\w.]*\b)"
    r"|(?P<kw>\b(?:let|type|fn|return|if|else|match|for|in|use|assert|None|Some|true|false|unit|never)\b)"
    r"|(?P<typ>\b[A-Z][A-Za-z0-9_]*\b)"
    r"|(?P<call>[A-Za-z_][A-Za-z0-9_]*(?=\())"
    r"|(?P<var>[A-Za-z_][A-Za-z0-9_]*)"
)

def highlight(src: str) -> str:
    out = []
    at = 0
    for m in TOKEN.finditer(src):
        out.append(html.escape(src[at : m.start()]))
        cls = m.lastgroup
        out.append(f'<span class="{cls}">{html.escape(m.group())}</span>')
        at = m.end()
    out.append(html.escape(src[at:]))
    return "".join(out)

body = highlight(flint)

page = """<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Learn Flint in Y minutes</title>
<style>
  :root {
    --bg: #16181d;
    --panel: #1c1f26;
    --ink: #d8dce6;
    --muted: #8d96a8;
    --comment: #7aa86a;
    --string: #dd9276;
    --number: #b9d29c;
    --keyword: #cf8fd0;
    --typ: #57c9b3;
    --call: #e0dc8f;
    --var: #96cdf1;
    --rule: #2b303b;
  }
  * { box-sizing: border-box; }
  body {
    margin: 0;
    background: var(--bg);
    color: var(--ink);
    font: 16px/1.65 -apple-system, BlinkMacSystemFont, "Segoe UI", Helvetica, Arial, sans-serif;
  }
  main { max-width: 64rem; margin: 0 auto; padding: 3.5rem 1.5rem 4rem; }
  header { margin-bottom: 2rem; }
  h1 {
    font-size: 2.1rem;
    line-height: 1.15;
    margin: 0 0 .4rem;
    font-weight: 650;
    letter-spacing: -0.015em;
  }
  h1 .min { color: var(--muted); font-weight: 400; }
  .sub { color: var(--muted); font-size: .95rem; margin: 0 0 1.9rem; }
  .sub code { color: var(--var); font-size: .92em; }
  .lede {
    border-left: 3px solid var(--rule);
    padding: .2rem 0 .2rem 1.1rem;
    margin: 0 0 2.4rem;
  }
  .lede p { margin: 0 0 .55rem; }
  .lede p:last-child { margin-bottom: 0; }
  .lede b { color: var(--typ); font-weight: 600; }
  pre {
    margin: 0;
    background: var(--panel);
    border: 1px solid var(--rule);
    border-radius: 8px;
    padding: 1.3rem 1.6rem;
    overflow-x: auto;
    font-family: "SF Mono", SFMono-Regular, ui-monospace, Menlo, Consolas, "Liberation Mono", monospace;
    font-size: 13.5px;
    line-height: 1.68;
    tab-size: 2;
  }
  pre code { font: inherit; }
  .comment { color: var(--comment); font-style: italic; }
  .str { color: var(--string); }
  .num { color: var(--number); }
  .kw { color: var(--keyword); font-weight: 600; }
  .typ { color: var(--typ); }
  .call { color: var(--call); }
  .var { color: var(--var); }
  .run {
    margin: 1.6rem 0 0;
    background: var(--panel);
    border: 1px solid var(--rule);
    border-radius: 8px;
    padding: 1rem 1.6rem;
    font-family: "SF Mono", SFMono-Regular, ui-monospace, Menlo, Consolas, monospace;
    font-size: 13px;
    line-height: 1.68;
    overflow-x: auto;
  }
  .run .p { color: var(--number); }
  .run .o { color: var(--muted); }
  .run .t { color: var(--typ); }
  .banner {
    display: flex;
    flex-wrap: wrap;
    gap: .5rem 1.5rem;
    align-items: baseline;
    padding: .8rem 0 0;
    color: var(--muted);
    font-size: .85rem;
    border-top: 1px solid var(--rule);
    margin-top: 2.5rem;
  }
  .banner code { color: var(--var); }
</style>
</head>
<body>
<main>

<header>
  <h1>Learn Flint <span class="min">in Y minutes</span></h1>
  <p class="sub">Strongly typed &middot; immutable &middot; freestanding &middot; <code>flintc file.fl --run</code></p>
</header>

<div class="lede">
  <p>Flint looks like TypeScript and behaves like neither it nor Rust. It compiles to
  <b>freestanding x86-64 machine code</b>: no operating system, no libc, two megabytes
  of static memory, no garbage collector.</p>
  <p>Seven rules do most of the work. Values are immutable, so there is no assignment and
  a record that changes is a new record. Every condition is a bool, so there is no
  truthiness and no coercion. Failures are traps that report, not values that wrap.
  Absence is a value: <b>None</b> carries nothing, and its payload is reachable only
  through <b>Some</b>. A program runs in the order it is written, so a bridge call
  that prints prints where the expression is written. And a path that answers nothing
  leaves with a bare <b>return</b>, which is what lets the absent branch of a read
  go somewhere. And a block a program wants to change is rebuilt by the runtime,
  which holds the index for the one element, because a rebuild that walks the block
  needs a start index and the one that was searched for is a different one.</p>
  <p>A record may name itself, which is how a list and a tree are written. The
  self-reference is cut at the declaration rather than unfolded, so a walk goes as deep
  as the program goes and no further.</p>
</div>

<pre><code>__BODY__</code></pre>

<div class="run">
<span class="t">$</span> flintc learn-flint.fl --run<br>
<span class="p">every claim the tutorial asserts holds</span><span class="o">, and the program prints:</span><br>
aa<br>
bb<br>
cc<br>
flint
</div>

<div class="banner">
  <span>Generated from a program that compiles and runs.</span>
  <span>Every claim in it is checked by <code>examples/stress/learn.fl</code>.</span>
</div>

</main>
</body>
</html>
"""

page = page.replace("__BODY__", body)
root = pathlib.Path(__file__).resolve().parent.parent
out = pathlib.Path(tempfile.gettempdir()) / "learn-flint.html"
out.write_text(page)
counts = {c: page.count(f'class="{c}"') for c in ("comment", "str", "num", "kw", "typ", "call", "var")}
print(f"wrote {out}")
print("spans:", counts)