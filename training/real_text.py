"""Collects text that nobody wrote for this, to train and test on emails without a code:

    python3 training/real_text.py train > prose.jsonl
    python3 training/real_text.py test > real_text.jsonl

It takes pieces with numbers from the documentation on a Linux machine: package docs and
the READMEs and changelogs of Rust crates. No package is in both parts.
"""
import glob, gzip, json, os, random, re, sys, zlib

R = random.Random(4)
part = {"train": 0, "test": 1}[sys.argv[1]]
home = os.path.expanduser("~/.cargo/registry/src/")
files = sorted(glob.glob(home + "*/*/*.md") + glob.glob("/usr/share/doc/**/*", recursive=True) + glob.glob("/usr/share/perl/**/*.pod", recursive=True))
R.shuffle(files)

def package(path):
    name = path[len(home):].split("/")[1] if path.startswith(home) else path.split("/")[4]
    return re.split(r"[-_\d]", name)[0]

found = []
for path in files:
    if zlib.crc32(package(path).encode()) % 2 != part or not os.path.isfile(path) or os.path.getsize(path) > 3e6: continue
    try: text = (gzip.open(path, "rt") if path.endswith(".gz") else open(path)).read()
    except (OSError, UnicodeDecodeError, EOFError): continue
    pieces = [piece for piece in re.split(r"\n\s*\n", text) if len(piece) > 40]
    for _ in range(min(6, len(pieces) // 8 + 1)):
        if len(pieces) < 4: break
        at = R.randrange(len(pieces) - 3)
        text = "\n\n".join(pieces[at:at + R.randint(2, 9)])[:6000]
        # Text about one time codes could have real examples of them.
        if re.search(r"\b\d{4,8}\b", text) and not re.search(r"one.time|\botp\b|verification code|passcode", text, re.I):
            found.append({"subject": re.sub(r"\W+", " ", pieces[at][:50]).strip(), "text": text, "code": ""})
R.shuffle(found)
for email in found[:6000]: print(json.dumps(email))
