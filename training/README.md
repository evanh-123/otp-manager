# The model that finds codes in email

`src/email/model.bin` (about 100 KB) is a small neural network. It runs on the processor,
in `src/email/model.rs`, and never sends anything anywhere.

- `generate.py` makes up emails for training. None of them is real.
- `emails.rs` turns emails into what the model sees, with the code of the app itself.
- `train.py` trains the model. It says how to run everything.
- `held_out_*.txt` are test emails, also made up, but written by hand and never used for
  training. Look at the results of 1 and 2 when changing something. Once you have looked
  at the single mistakes in one, it no longer shows how well unknown emails work, so write
  a new one for that.

To compare the model with the points that the app used before:

    cargo build --release --example emails
    target/release/examples/emails check < training/held_out_3.txt
