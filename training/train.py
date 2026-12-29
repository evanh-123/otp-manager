"""Trains the model for src/email/model.rs, from what the `emails` example prints:

    cargo build --release --example emails
    python3 training/real_text.py train > prose.jsonl
    python3 training/generate.py 260000 1 prose.jsonl | target/release/examples/emails > features.jsonl
    python3 training/train.py features.jsonl src/email/model.bin

Needs numpy and scipy. Takes a few minutes.
"""
import json, struct, sys
import numpy as np
from scipy.sparse import csr_matrix

WORDS, SIZE, PARTS, HIDDEN = 8192, 12, 5, 24
EPOCHS, BATCH, RATE = 7, 256, 0.004
R = np.random.default_rng(1)

rows, labels = [], []
for line in open(sys.argv[1]):
    for label, parts in json.loads(line):
        rows.append(parts); labels.append(label)
labels = np.array(labels, np.float32)
print(len(labels), "numbers,", int(labels.sum()), "of them codes")

def matrix(part):
    lengths = np.array([len(row[part]) for row in rows])
    return csr_matrix((np.ones(lengths.sum(), np.float32), np.concatenate([row[part] for row in rows]).astype(np.int32), np.r_[0, np.cumsum(lengths)]), (len(rows), WORDS))
parts = [matrix(part) for part in range(PARTS)]
del rows

def shares(x, drop):
    """Leaves out some words at random, so that the model does not depend on single ones."""
    data = x.data.copy()
    if drop: data *= R.random(len(data), np.float32) > drop
    x = csr_matrix((data, x.indices, x.indptr), x.shape)
    count = np.maximum(np.asarray(x.sum(1)).ravel(), 1)
    x.data = x.data / np.repeat(np.sqrt(count), np.diff(x.indptr)).astype(np.float32)
    return x

w = {"words": R.normal(0, .1, (WORDS, SIZE)), "a": R.normal(0, .15, (HIDDEN, PARTS * SIZE)), "a0": np.zeros(HIDDEN), "b": R.normal(0, .2, HIDDEN), "b0": np.zeros(1)}
w = {k: v.astype(np.float32) for k, v in w.items()}
m = {k: np.zeros_like(v) for k, v in w.items()}; v2 = {k: np.zeros_like(v) for k, v in w.items()}
step, total = 0, EPOCHS * (len(labels) // BATCH + 1)

def run(xs, w):
    x = np.hstack([x @ w["words"] for x in xs])
    h = np.maximum(x @ w["a"].T + w["a0"], 0)
    return x, h, h @ w["b"] + w["b0"][0]

for epoch in range(EPOCHS):
    order, loss = R.permutation(len(labels)), 0
    for at in range(0, len(order), BATCH):
        batch = order[at:at + BATCH]
        xs = [shares(x[batch], .15 if i < 4 else .2) for i, x in enumerate(parts)]
        x, h, z = run(xs, w)
        p = 1 / (1 + np.exp(-z)); y = labels[batch] * .98 + .01
        loss -= float(np.sum(y * np.log(p + 1e-7) + (1 - y) * np.log(1 - p + 1e-7)))
        dz = (p - y) / len(batch)
        dh = np.outer(dz, w["b"]) * (h > 0)
        dx = dh @ w["a"]
        g = {"words": sum(xs[i].T @ dx[:, i * SIZE:(i + 1) * SIZE] for i in range(PARTS)) + 2e-6 * w["words"], "a": dh.T @ x + 1e-5 * w["a"], "a0": dh.sum(0), "b": h.T @ dz, "b0": np.array([dz.sum()])}
        step += 1; rate = RATE * (1 - step / (total + 1))
        for k in w:
            m[k] += .1 * (g[k] - m[k]); v2[k] += .001 * (g[k] ** 2 - v2[k])
            w[k] -= rate * (m[k] / (1 - .9 ** step)) / (np.sqrt(v2[k] / (1 - .999 ** step)) + 1e-8)
    print(f"round {epoch + 1}: loss {loss / len(order):.4f}", flush=True)

scale = float(np.abs(w["words"]).max() / 127)
small = np.round(w["words"] / scale).clip(-127, 127).astype(np.int8)
with open(sys.argv[2], "wb") as f:
    f.write(struct.pack("<f", scale)); f.write(small.tobytes())
    f.write(np.hstack([w["a"], w["a0"][:, None]]).astype("<f4").tobytes()); f.write(np.r_[w["b"], w["b0"]].astype("<f4").tobytes())
