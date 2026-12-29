# The model that finds codes in email

`src/email/model.bin` (about 100 KB) is a small neural network. It runs on the processor,
in `src/email/model.rs`, and never sends anything anywhere.

- `generate.py` makes up emails for training. None of them is real.
- `real_text.py` collects texts with other numbers from the documentation on a Linux
  machine. One half goes into the training emails, the other half is for testing.
- `emails.rs` turns emails into what the model sees, with the code of the app itself.
- `train.py` trains the model. It says how to run everything.
- `held_out_*.txt` are test emails, also made up, but written by hand and never used for
  training. All four have been used to choose settings by
  now, so real emails can do worse. Write a new one for a fair test.

To compare the model with the points that the app used before:

    cargo build --release --example emails
    target/release/examples/emails check < training/held_out_3.txt

Always check `real_text.py test` too. The first model did well on short made up emails
and still saw a code in 1 of 9 real texts, because it had never seen long ones.
